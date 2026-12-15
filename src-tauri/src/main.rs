#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use launcher_core as lc;
use launcher_core::manifest::Manifest;
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tauri::{AppHandle, Emitter, State};

const CONFIG: &str = include_str!("../launcher-config.json");

#[derive(serde::Deserialize)]
struct Config {
    manifest_url: String,
}

#[derive(Default)]
struct Busy(AtomicBool);

#[derive(Serialize)]
struct PackInfo {
    manifest: Manifest,
    installed: Option<String>,
    offline: bool,
}

fn manifest_url() -> String {
    serde_json::from_str::<Config>(CONFIG).map(|c| c.manifest_url).unwrap_or_default()
}

fn reporter(app: &AppHandle) -> lc::Reporter {
    let app = app.clone();
    Arc::new(move |p| {
        let _ = app.emit("progress", p);
    })
}

#[tauri::command]
fn get_settings() -> lc::Settings {
    lc::load_settings()
}

#[tauri::command]
async fn pack_info() -> Result<PackInfo, String> {
    let (manifest, offline) = lc::fetch_manifest(&manifest_url()).await.map_err(|e| format!("{e:#}"))?;
    Ok(PackInfo { manifest, installed: lc::installed_version(), offline })
}

async fn run_install(app: AppHandle, settings: lc::Settings, launch: bool) -> Result<(), String> {
    let rep = reporter(&app);
    let (manifest, _) = lc::fetch_manifest(&manifest_url()).await.map_err(|e| format!("{e:#}"))?;
    let inst = lc::install(&manifest, !launch, &rep).await.map_err(|e| format!("{e:#}"))?;
    if !launch {
        return Ok(());
    }
    lc::report(&rep, "launch", "Запускаю игру…", 0, 0);
    let mut child = lc::launch_game(&settings, &manifest, &inst).map_err(|e| format!("{e:#}"))?;
    std::thread::spawn(move || {
        let code = child.wait().ok().and_then(|s| s.code()).unwrap_or(-1);
        let _ = app.emit("game-exit", code);
    });
    Ok(())
}

#[tauri::command]
async fn play(app: AppHandle, busy: State<'_, Busy>, nickname: String, ram_mb: u32) -> Result<(), String> {
    if !lc::valid_nickname(&nickname) {
        return Err("Ник: 3–16 символов, только английские буквы, цифры и «_».".into());
    }
    if busy.0.swap(true, Ordering::SeqCst) {
        return Err("Уже выполняется.".into());
    }
    let settings = lc::Settings { nickname, ram_mb: ram_mb.clamp(2048, 32768) };
    let _ = lc::save_settings(&settings);
    let r = run_install(app, settings, true).await;
    busy.0.store(false, Ordering::SeqCst);
    r
}

#[tauri::command]
async fn repair(app: AppHandle, busy: State<'_, Busy>) -> Result<(), String> {
    if busy.0.swap(true, Ordering::SeqCst) {
        return Err("Уже выполняется.".into());
    }
    let r = run_install(app, lc::load_settings(), false).await;
    busy.0.store(false, Ordering::SeqCst);
    r
}

#[tauri::command]
fn open_game_folder() -> Result<(), String> {
    let dir = lc::game_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    std::process::Command::new("explorer").arg(dir).spawn().map(|_| ()).map_err(|e| e.to_string())
}

#[tauri::command]
fn open_url(url: String) -> Result<(), String> {
    if !url.starts_with("https://") {
        return Err("Разрешены только https-ссылки".into());
    }
    let mut cmd = std::process::Command::new("cmd");
    cmd.args(["/C", "start", "", &url]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd.spawn().map(|_| ()).map_err(|e| e.to_string())
}

fn main() {
    tauri::Builder::default()
        .manage(Busy::default())
        .invoke_handler(tauri::generate_handler![
            get_settings, pack_info, play, repair, open_game_folder, open_url
        ])
        .run(tauri::generate_context!())
        .expect("ошибка запуска лаунчера");
}
