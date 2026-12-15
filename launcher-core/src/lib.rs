//! Ядро лаунчера Winter: установка и запуск сборки без лицензии (по нику).

pub mod forge;
pub mod java;
pub mod launch;
pub mod manifest;
pub mod net;
pub mod vanilla;

use anyhow::{Context, Result};
use manifest::Manifest;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Serialize, Clone, Debug)]
pub struct Progress {
    pub stage: String,
    pub message: String,
    pub done: u64,
    pub total: u64,
}

pub type Reporter = Arc<dyn Fn(Progress) + Send + Sync>;

pub fn report(rep: &Reporter, stage: &str, message: &str, done: u64, total: u64) {
    rep(Progress { stage: stage.into(), message: message.into(), done, total });
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Settings {
    pub nickname: String,
    pub ram_mb: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { nickname: "Player".into(), ram_mb: 6144 }
    }
}

pub fn app_dir() -> PathBuf {
    dirs::data_dir().unwrap_or_else(|| PathBuf::from(".")).join("WinterLauncher")
}

/// Папка игры: тут mods, saves, libraries, assets и т.д.
pub fn game_dir() -> PathBuf {
    app_dir().join("minecraft")
}

pub fn load_settings() -> Settings {
    std::fs::read(app_dir().join("settings.json"))
        .ok()
        .and_then(|d| serde_json::from_slice(&d).ok())
        .unwrap_or_default()
}

pub fn save_settings(s: &Settings) -> Result<()> {
    std::fs::create_dir_all(app_dir())?;
    std::fs::write(app_dir().join("settings.json"), serde_json::to_vec_pretty(s)?)?;
    Ok(())
}

/// Ник: 3–16 символов, латиница, цифры и «_».
pub fn valid_nickname(n: &str) -> bool {
    (3..=16).contains(&n.len()) && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Скачать манифест; если нет сети — взять сохранённую копию.
/// Возвращает (манифест, взят_из_кэша).
pub async fn fetch_manifest(url: &str) -> Result<(Manifest, bool)> {
    let cache = app_dir().join("manifest-cache.json");
    match net::get_json::<Manifest>(&net::client(), url).await {
        Ok(m) => {
            let _ = std::fs::create_dir_all(app_dir());
            let _ = std::fs::write(&cache, serde_json::to_vec_pretty(&m)?);
            Ok((m, false))
        }
        Err(e) => {
            let data = std::fs::read(&cache)
                .map_err(|_| e.context("нет интернета, а сохранённой копии сборки ещё нет"))?;
            Ok((serde_json::from_slice(&data).context("кэш манифеста повреждён")?, true))
        }
    }
}

pub fn installed_version() -> Option<String> {
    let d = std::fs::read(game_dir().join(".winter-state.json")).ok()?;
    let v: serde_json::Value = serde_json::from_slice(&d).ok()?;
    v.get("version")?.as_str().map(String::from)
}

pub struct Installed {
    pub java: PathBuf,
    pub forge_id: String,
}

/// Установить/обновить всё нужное для запуска. `strict` = полная проверка (кнопка «Починить»).
pub async fn install(m: &Manifest, strict: bool, rep: &Reporter) -> Result<Installed> {
    let c = net::client();
    let app = app_dir();
    let root = game_dir();
    tokio::fs::create_dir_all(&root).await?;

    let java = java::ensure_java(&c, &app, rep).await?;
    let vj = vanilla::install_vanilla(&c, &root, &m.minecraft, strict, rep).await?;
    let _ = vj;
    let forge_id = forge::ensure_forge(&c, &java, &root, &m.minecraft, &m.forge, rep).await?;
    // библиотеки Forge, у которых есть ссылки (остальные ставит установщик)
    let fj = vanilla::read_version_json(&root, &forge_id)?;
    vanilla::install_libraries(&c, &root, &fj, strict, rep).await?;

    sync_mods(&c, &root, m, rep).await?;
    sync_files(&c, &root, m).await?;

    let state = serde_json::json!({ "version": m.version });
    tokio::fs::write(root.join(".winter-state.json"), serde_json::to_vec(&state)?).await?;
    Ok(Installed { java, forge_id })
}

async fn sync_mods(c: &reqwest::Client, root: &Path, m: &Manifest, rep: &Reporter) -> Result<()> {
    let dir = root.join("mods");
    tokio::fs::create_dir_all(&dir).await?;
    let items: Vec<net::Item> = m
        .mods
        .iter()
        .map(|e| net::Item {
            url: e.url.clone(),
            dest: dir.join(&e.file),
            sha1: Some(e.sha1.clone()),
            size: e.size,
        })
        .collect();
    net::download_many(c, items, true, 6, |d, t| {
        report(rep, "mods", "Скачиваю и проверяю моды…", d, t)
    })
    .await
    .context("ошибка при установке модов")?;

    // удаляем моды, которые раньше ставил лаунчер, а в новой версии их уже нет
    let state = root.join(".winter-managed-mods.json");
    let prev: Vec<String> = std::fs::read(&state)
        .ok()
        .and_then(|d| serde_json::from_slice(&d).ok())
        .unwrap_or_default();
    let now: Vec<String> = m.mods.iter().map(|e| e.file.clone()).collect();
    for f in prev.iter().filter(|f| !now.contains(f)) {
        let _ = std::fs::remove_file(dir.join(f));
    }
    std::fs::write(&state, serde_json::to_vec(&now)?)?;
    Ok(())
}

async fn sync_files(c: &reqwest::Client, root: &Path, m: &Manifest) -> Result<()> {
    for f in &m.files {
        // защита от выхода за пределы папки игры
        if f.path.contains("..") || f.path.starts_with('/') || f.path.contains(':') {
            continue;
        }
        let dest = root.join(&f.path);
        if dest.exists() && !f.overwrite {
            continue;
        }
        if !net::file_ok(&dest, Some(&f.sha1), None, true).await {
            net::download(c, &f.url, &dest, Some(&f.sha1)).await?;
        }
    }
    Ok(())
}

pub fn launch_game(s: &Settings, m: &Manifest, inst: &Installed) -> Result<std::process::Child> {
    let root = game_dir();
    launch::start(&launch::LaunchOptions {
        java: &inst.java,
        root: &root,
        nickname: &s.nickname,
        ram_mb: s.ram_mb,
        mc: &m.minecraft,
        forge_id: &inst.forge_id,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nicknames() {
        assert!(valid_nickname("Steve_01"));
        assert!(!valid_nickname("ab"));
        assert!(!valid_nickname("Привет"));
        assert!(!valid_nickname("a b c"));
    }
}

#[cfg(test)]
mod send_checks {
    // Только проверка компиляции: будущие async-функции должны быть Send (нужно для Tauri).
    use super::*;
    fn assert_send<T: Send>(_: T) {}
    #[allow(dead_code)]
    fn check(m: &Manifest, rep: &Reporter) {
        assert_send(install(m, false, rep));
        assert_send(fetch_manifest("x"));
    }
}
