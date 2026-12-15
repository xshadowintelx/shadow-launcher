//! Установка Forge через официальный установщик (--installClient).

use crate::{net, report, Reporter};
use anyhow::{bail, Result};
use std::path::Path;

pub fn forge_id(mc: &str, forge: &str) -> String {
    format!("{mc}-forge-{forge}")
}

pub async fn ensure_forge(
    c: &reqwest::Client,
    java: &Path,
    root: &Path,
    mc: &str,
    forge: &str,
    rep: &Reporter,
) -> Result<String> {
    let id = forge_id(mc, forge);
    let json = root.join("versions").join(&id).join(format!("{id}.json"));
    if json.exists() {
        return Ok(id);
    }
    let ver = format!("{mc}-{forge}");
    let url = format!(
        "https://maven.minecraftforge.net/net/minecraftforge/forge/{ver}/forge-{ver}-installer.jar"
    );
    let installer = root.join("installers").join(format!("forge-{ver}-installer.jar"));
    report(rep, "forge", "Скачиваю установщик Forge…", 0, 0);
    net::download(c, &url, &installer, None).await?;

    // установщик требует, чтобы этот файл существовал
    let profiles = root.join("launcher_profiles.json");
    if !profiles.exists() {
        tokio::fs::write(&profiles, br#"{"profiles":{},"version":3}"#).await?;
    }

    report(rep, "forge", "Устанавливаю Forge (1–3 минуты, не закрывайте окно)…", 0, 0);
    let mut cmd = tokio::process::Command::new(java);
    cmd.arg("-jar").arg(&installer).arg("--installClient").arg(root).current_dir(root);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // без чёрного окна консоли
    let out = cmd.output().await?;

    let logs = root.join("logs");
    tokio::fs::create_dir_all(&logs).await?;
    let mut log = out.stdout.clone();
    log.extend_from_slice(&out.stderr);
    tokio::fs::write(logs.join("forge-installer.log"), &log).await?;

    if !json.exists() {
        bail!("Forge не установился. Подробности в файле logs/forge-installer.log в папке игры");
    }
    Ok(id)
}
