//! Автоматическая установка Java 17 (Eclipse Temurin) рядом с лаунчером.

use crate::{net, report, Reporter};
use anyhow::{anyhow, bail, Context, Result};
use std::path::{Path, PathBuf};

const JAVA_URL: &str =
    "https://api.adoptium.net/v3/binary/latest/17/ga/windows/x64/jre/hotspot/normal/eclipse";

pub fn java_exe(app: &Path) -> PathBuf {
    app.join("runtime").join("java17").join("bin").join("java.exe")
}

pub async fn ensure_java(c: &reqwest::Client, app: &Path, rep: &Reporter) -> Result<PathBuf> {
    let exe = java_exe(app);
    if exe.exists() {
        return Ok(exe);
    }
    let runtime = app.join("runtime");
    tokio::fs::create_dir_all(&runtime).await?;
    let zip_path = runtime.join("java17.zip");
    report(rep, "java", "Скачиваю Java 17 (около 50 МБ)…", 0, 0);
    net::download(c, JAVA_URL, &zip_path, None).await?;

    report(rep, "java", "Распаковываю Java…", 0, 0);
    let tmp = runtime.join("java17-tmp");
    let _ = tokio::fs::remove_dir_all(&tmp).await;
    let (z, t) = (zip_path.clone(), tmp.clone());
    tokio::task::spawn_blocking(move || extract_zip(&z, &t))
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
    let target = runtime.join("java17");
    let _ = tokio::fs::remove_dir_all(&target).await;
    tokio::fs::rename(&top, &target).await?;
    let _ = tokio::fs::remove_dir_all(&tmp).await;
    let _ = tokio::fs::remove_file(&zip_path).await;
    if !exe.exists() {
        bail!("после распаковки не найден java.exe");
    }
    Ok(exe)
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
