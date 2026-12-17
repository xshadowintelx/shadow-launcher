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
    /// Адрес сервера скинов (необязательно). Пусто — скины друзей берутся из папки skins/ на GitHub.
    #[serde(default)]
    skin_server: String,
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

fn skin_server() -> String {
    serde_json::from_str::<Config>(CONFIG).map(|c| c.skin_server).unwrap_or_default()
}

/// Откуда мод берёт скины друзей: свой сервер, а если его нет — папка skins/ на GitHub
fn skins_base() -> String {
    let b = lc::skins::server_base(&skin_server());
    if b.is_empty() { friends_skins_url() } else { b }
}

/// Адрес папки skins/ рядом с manifest.json в репозитории — оттуда мод берёт скины друзей
fn friends_skins_url() -> String {
    let u = manifest_url();
    match u.rfind('/') {
        Some(i) if u.starts_with("https://") => format!("{}/skins/", &u[..i]),
        _ => String::new(),
    }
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
    lc::report(&rep, "launch", "Готовлю скин…", 0, 0);
    if let Err(e) = lc::skins::apply(&settings, &skins_base()) {
        eprintln!("скин не применён: {e:#}");
    }
    if let Err(e) = lc::skins::sync_server(&lc::load_settings_with_token(), &skin_server()).await {
        eprintln!("скин не загружен на сервер: {e:#}");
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
fn save_settings(settings: lc::Settings) -> Result<(), String> {
    let mut s = settings;
    s.ram_mb = s.ram_mb.clamp(2048, 32768);
    if s.theme != "winter" {
        s.theme = "sakura".into();
    }
    if s.palette.is_empty() || s.palette.len() > 20 || !s.palette.chars().all(|c| c.is_ascii_alphanumeric()) {
        s.palette = "sakura".into();
    }
    let disk = lc::load_settings_with_token();
    s.skin_token = disk.skin_token; // секрет живёт только в файле настроек
    if !lc::valid_nickname(&s.nickname) {
        s.nickname = disk.nickname; // пустой или неверный ник не должен затирать сохранённый
    }
    lc::save_settings(&s).map_err(|e| format!("{e:#}"))
}

#[tauri::command]
async fn mods_search(source: String, query: String, mc: String, loader: String, offset: u32) -> Result<Vec<lc::modrinth::ModHit>, String> {
    lc::mods::search(&source, &query, &mc, &loader, offset).await.map_err(|e| format!("{e:#}"))
}

/// Подбирает файлы выбранных модов и все их обязательные зависимости
#[tauri::command]
async fn mods_resolve(ids: Vec<String>, mc: String, loader: String) -> Result<lc::modrinth::Resolved, String> {
    lc::mods::resolve(&ids, &mc, &loader).await.map_err(|e| format!("{e:#}"))
}

#[tauri::command]
fn cf_available() -> bool {
    lc::curseforge::available()
}

#[tauri::command]
async fn mod_details(id: String) -> Result<lc::modrinth::ModDetails, String> {
    lc::mods::details(&id).await.map_err(|e| format!("{e:#}"))
}

#[tauri::command]
async fn mc_versions() -> Result<Vec<String>, String> {
    lc::vanilla::release_versions().await.map_err(|e| format!("{e:#}"))
}

/// Установить (если нужно) и запустить свою сборку
#[tauri::command]
async fn pack_play(app: AppHandle, busy: State<'_, Busy>, name: String, nickname: String) -> Result<(), String> {
    if !lc::valid_nickname(&nickname) {
        return Err("Ник: 3–16 символов, только английские буквы, цифры и «_».".into());
    }
    let Some(pack) = lc::modrinth::pack_list().into_iter().find(|p| p.name == name) else {
        return Err("Сборка не найдена".into());
    };
    if busy.0.swap(true, Ordering::SeqCst) {
        return Err("Уже выполняется.".into());
    }
    let r = run_custom(app, pack, nickname).await;
    busy.0.store(false, Ordering::SeqCst);
    r
}

async fn run_custom(app: AppHandle, pack: lc::modrinth::CustomPack, nickname: String) -> Result<(), String> {
    let rep = reporter(&app);
    let mut settings = lc::load_settings();
    settings.nickname = nickname;
    let _ = lc::save_settings(&settings);
    let inst = lc::install_custom(&pack, false, &rep).await.map_err(|e| format!("{e:#}"))?;
    lc::report(&rep, "launch", "Запускаю игру…", 0, 0);
    let mut child = lc::launch_custom(&settings, &pack, &inst).map_err(|e| format!("{e:#}"))?;
    std::thread::spawn(move || {
        let code = child.wait().ok().and_then(|s| s.code()).unwrap_or(-1);
        let _ = app.emit("game-exit", code);
    });
    Ok(())
}

#[tauri::command]
fn open_pack_folder(name: String) -> Result<(), String> {
    let dir = lc::instance_dir(&name);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    std::process::Command::new("explorer").arg(dir).spawn().map(|_| ()).map_err(|e| e.to_string())
}

#[tauri::command]
fn pack_save(pack: lc::modrinth::CustomPack) -> Result<(), String> {
    lc::modrinth::pack_save(&pack).map_err(|e| format!("{e:#}"))
}

#[tauri::command]
fn pack_list() -> Vec<lc::modrinth::CustomPack> {
    lc::modrinth::pack_list()
}

#[tauri::command]
fn pack_delete(name: String) -> Result<(), String> {
    lc::modrinth::pack_delete(&name).map_err(|e| format!("{e:#}"))
}

#[tauri::command]
fn skin_list() -> Vec<lc::skins::SkinInfo> {
    lc::skins::list()
}

#[tauri::command]
fn skin_get(id: String) -> Result<String, String> {
    lc::skins::read_b64(&id).map_err(|e| format!("{e:#}"))
}

#[tauri::command]
fn skin_add(name: String, data: String) -> Result<lc::skins::SkinInfo, String> {
    lc::skins::add_b64(&name, &data).map_err(|e| format!("{e:#}"))
}

#[tauri::command]
fn skin_delete(id: String) -> Result<(), String> {
    lc::skins::delete(&id).map_err(|e| format!("{e:#}"))?;
    let mut s = lc::load_settings();
    if s.skin == id {
        s.skin.clear();
        let _ = lc::save_settings(&s);
    }
    Ok(())
}

/// Есть ли свой сервер скинов (тогда ничего отправлять вручную не нужно)
#[tauri::command]
fn skin_server_on() -> bool {
    !lc::skins::server_base(&skin_server()).is_empty()
}

/// Выбрать скин (пустой id — снять). Сразу кладём его в папку игры под текущий ник.
#[tauri::command]
async fn skin_select(id: String) -> Result<String, String> {
    let mut s = lc::load_settings_with_token();
    s.skin = id;
    lc::save_settings(&s).map_err(|e| format!("{e:#}"))?;
    lc::skins::apply(&s, &skins_base()).map_err(|e| format!("{e:#}"))?;
    if skin_server().trim().is_empty() {
        return Ok(String::new());
    }
    // загрузка на сервер: если не вышла, скин всё равно работает у самого игрока
    match lc::skins::sync_server(&s, &skin_server()).await {
        Ok(()) => Ok("server".into()),
        Err(e) => Ok(format!("{e:#}")),
    }
}

#[tauri::command]
fn open_share_folder() -> Result<(), String> {
    let dir = lc::skins::share_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    std::process::Command::new("explorer").arg(dir).spawn().map(|_| ()).map_err(|e| e.to_string())
}

#[tauri::command]
async fn play(app: AppHandle, busy: State<'_, Busy>, nickname: String) -> Result<(), String> {
    if !lc::valid_nickname(&nickname) {
        return Err("Ник: 3–16 символов, только английские буквы, цифры и «_».".into());
    }
    if busy.0.swap(true, Ordering::SeqCst) {
        return Err("Уже выполняется.".into());
    }
    let mut settings = lc::load_settings();
    settings.nickname = nickname;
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
            get_settings, save_settings, pack_info, play, repair, open_game_folder, open_url,
            mods_search, mod_details, mods_resolve, cf_available, mc_versions, pack_play, open_pack_folder, pack_save, pack_list, pack_delete,
            skin_list, skin_get, skin_add, skin_delete, skin_select, skin_server_on, open_share_folder
        ])
        .run(tauri::generate_context!())
        .expect("ошибка запуска лаунчера");
}
