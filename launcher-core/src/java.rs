//! Автоматическая установка нужной Java (Eclipse Temurin) рядом с лаунчером.

use crate::{net, report, Reporter};
use anyhow::{anyhow, bail, Context, Result};
use std::path::{Path, PathBuf};

/// Какую Java брать для версии Minecraft (16 уже не выпускается — берём 17)
pub fn java_major(requested: Option<u32>) -> u32 {
    match requested {
        Some(m) if m <= 8 => 8,
        Some(m) if m <= 17 => 17,
        Some(m) => m,
        None => 17,
    }
}

pub fn java_exe(app: &Path, major: u32) -> PathBuf {
    let bin = app.join("runtime").join(format!("java{major}")).join("bin");
    if cfg!(windows) {
        bin.join("java.exe")
    } else {
        bin.join("java")
    }
}

pub async fn ensure_java(c: &reqwest::Client, app: &Path, major: u32, rep: &Reporter) -> Result<PathBuf> {
    let exe = java_exe(app, major);
    let os = if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "mac"
    } else {
        "linux"
    };
    let arch = match std::env::consts::ARCH {
        "aarch64" => "aarch64",
        _ => "x64",
    };
    let java_url = format!(
        "https://api.adoptium.net/v3/binary/latest/{major}/ga/{os}/{arch}/jre/hotspot/normal/eclipse"
    );
    if exe.exists() {
        return Ok(exe);
    }
    let runtime = app.join("runtime");
    tokio::fs::create_dir_all(&runtime).await?;
    let zip_path = runtime.join(if cfg!(windows) { format!("java{major}.zip") } else { format!("java{major}.tar.gz") });
    report(rep, "java", &format!("Скачиваю Java {major} (около 50 МБ)…"), 0, 0);
    net::download(c, &java_url, &zip_path, None).await?;

    report(rep, "java", "Распаковываю Java…", 0, 0);
    let tmp = runtime.join(format!("java{major}-tmp"));
    let _ = tokio::fs::remove_dir_all(&tmp).await;
    let (z, t) = (zip_path.clone(), tmp.clone());
    tokio::task::spawn_blocking(move || extract_java_archive(&z, &t))
        .await
        .map_err(|e| anyhow!("{e}"))??;

    // внутри архива одна папка вида jdk-17.0.x+y-jre
    let mut top = None;
    let mut rd = tokio::fs::read_dir(&tmp).await?;
    while let Some(e) = rd.next_entry().await? {
        if e.file_type().await?.is_dir() {
            top = Some(e.path());
            break;
        }
    }
    let top = top.ok_or_else(|| anyhow!("архив Java пустой"))?;
    let target = runtime.join(format!("java{major}"));
    let _ = tokio::fs::remove_dir_all(&target).await;
    tokio::fs::rename(&top, &target).await?;
    let _ = tokio::fs::remove_dir_all(&tmp).await;
    let _ = tokio::fs::remove_file(&zip_path).await;
    if !exe.exists() {
        bail!("после распаковки не найден файл Java ({})", exe.display());
    }
    Ok(exe)
}

/// На Windows Java приходит в zip, на Linux/macOS — в tar.gz (распаковываем системным tar, он сохраняет права на запуск)
fn extract_java_archive(archive: &Path, dest: &Path) -> Result<()> {
    if cfg!(windows) {
        return extract_zip(archive, dest);
    }
    std::fs::create_dir_all(dest)?;
    let st = std::process::Command::new("tar")
        .arg("-xzf")
        .arg(archive)
        .arg("-C")
        .arg(dest)
        .status()
        .context("не найдена команда tar (поставьте: sudo apt install tar)")?;
    if !st.success() {
        bail!("tar не смог распаковать Java");
    }
    Ok(())
}

pub fn extract_zip(zip_path: &Path, dest: &Path) -> Result<()> {
    let f = std::fs::File::open(zip_path)?;
    let mut ar = zip::ZipArchive::new(f).context("архив повреждён")?;
    for i in 0..ar.len() {
        let mut e = ar.by_index(i)?;
        let Some(rel) = e.enclosed_name() else { continue };
        let out = dest.join(rel);
        if e.is_dir() {
            std::fs::create_dir_all(&out)?;
        } else {
            if let Some(p) = out.parent() {
                std::fs::create_dir_all(p)?;
            }
            let mut w = std::fs::File::create(&out)?;
            std::io::copy(&mut e, &mut w)?;
        }
    }
    Ok(())
}
