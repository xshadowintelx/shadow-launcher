//! Shadow Server — менеджер сервера Minecraft для сборки Shadow Launcher.
//!
//! Сам игровой сервер — это обычный Java-сервер NeoForge/Forge (по manifest.json; моды работают только на нём).
//! Эта программа делает всё вокруг него: читает тот же manifest.json, что и лаунчер, ставит Java,
//! загрузчик и серверные моды, при желании ставит вход по паролю (/register и /login; по умолчанию выключен), запускает сервер,
//! перезапускает при падении, делает резервные копии мира и подсказывает адрес для друзей
//! (сервер стоит дома на машине со статическим IP, порт открывается на роутере).

use anyhow::{bail, Context, Result};
use launcher_core::manifest::{Manifest, ModEntry};
use launcher_core::{java, net, Progress, Reporter};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::Mutex;

const MODRINTH: &str = "https://api.modrinth.com/v2";

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
struct Config {
    /// Тот же адрес, что в launcher-config.json лаунчера
    manifest_url: String,
    /// Нужно самому поставить true: этим вы принимаете лицензию Minecraft (https://aka.ms/MinecraftEULA)
    accept_eula: bool,
    ram_mb: u32,
    port: u16,
    motd: String,
    max_players: u32,
    view_distance: u32,
    simulation_distance: u32,
    /// slug мода входа по паролю на Modrinth (например "serverofflineauth": команды /register и /login).
    /// Пусто (по умолчанию) — вход без пароля, ранее установленный мод входа будет удалён с сервера
    auth_mod: String,
    /// Части имён файлов модов, которые не нужно ставить на сервер
    exclude: Vec<String>,
    /// Резервные копии мира: false (по умолчанию) — выключены совсем, true — включены
    backups: bool,
    backup_minutes: u64,
    backups_keep: usize,
    /// Статический внешний IP (или домен), по которому друзья заходят. Пусто — определю сам
    public_host: String,
    /// Порт встроенного сервера скинов (0 — не запускать)
    skin_port: u16,
    /// Windows: открыть порт в брандмауэре (нужен запуск от администратора). Linux: только подсказка про ufw
    open_firewall: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            manifest_url: String::new(),
            accept_eula: false,
            ram_mb: 6144,
            port: 25565,
            motd: "Shadow Server".into(),
            max_players: 10,
            view_distance: 8,
            simulation_distance: 6,
            auth_mod: String::new(),
            exclude: vec![],
            backups: false,
            backup_minutes: 60,
            backups_keep: 12,
            public_host: String::new(),
            skin_port: 8080,
            open_firewall: true,
        }
    }
}

fn say(msg: &str) {
    println!("[shadow-server] {msg}");
}

fn reporter() -> Reporter {
    Arc::new(|p: Progress| {
        if p.total == 0 {
            say(&p.message)
        } else if p.done == p.total || p.done % 20 == 0 {
            say(&format!("{} {}/{}", p.message, p.done, p.total))
        }
    })
}

// ---------- чистые функции (проверяются тестами) ----------

/// Подставляет значения в server.properties, остальные строки не трогает
fn merge_properties(existing: &str, kv: &[(&str, String)]) -> String {
    let mut done: HashSet<&str> = HashSet::new();
    let mut out = String::new();
    for line in existing.lines() {
        let key = line.split('=').next().unwrap_or("").trim();
        if let Some((k, v)) = kv.iter().find(|(k, _)| *k == key && !line.trim_start().starts_with('#')) {
            out.push_str(&format!("{k}={v}\n"));
            done.insert(k);
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    for (k, v) in kv {
        if !done.contains(k) {
            out.push_str(&format!("{k}={v}\n"));
        }
    }
    out
}

/// Id проектов, которые на сервере не нужны (на Modrinth помечены server_side = unsupported)
fn client_only_projects(projects: &Value) -> HashSet<String> {
    projects
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|p| p["server_side"].as_str() == Some("unsupported"))
                .filter_map(|p| p["id"].as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

fn jvm_args(ram_mb: u32) -> String {
    let xms = (ram_mb / 2).max(1024);
    format!(
        "-Xms{xms}M\n-Xmx{ram_mb}M\n-XX:+UseG1GC\n-XX:+ParallelRefProcEnabled\n-XX:MaxGCPauseMillis=200\n-XX:+DisableExplicitGC\n-XX:+UnlockExperimentalVMOptions\n-XX:G1NewSizePercent=30\n-XX:G1ReservePercent=20\n-Dfile.encoding=UTF-8\n"
    )
}

// ---------- установка ----------

async fn java_path(c: &reqwest::Client, base: &Path, mc: &str, rep: &Reporter) -> Result<PathBuf> {
    // Java скачивается сама и лежит рядом (runtime/javaNN): 21 для Minecraft 1.20.5+, иначе 17
    java::ensure_java(c, base, launcher_core::loaders::java_for_mc(mc), rep).await
}

fn loader_args_file(server: &Path, loader: &str, mc: &str, ver: &str) -> PathBuf {
    let name = if cfg!(windows) { "win_args.txt" } else { "unix_args.txt" };
    if loader == "neoforge" {
        server.join("libraries/net/neoforged/neoforge").join(ver).join(name)
    } else {
        server.join("libraries/net/minecraftforge/forge").join(format!("{mc}-{ver}")).join(name)
    }
}

/// Ставит сервер NeoForge или Forge (по manifest.json) и возвращает файл с аргументами запуска
async fn ensure_loader_server(c: &reqwest::Client, java: &Path, server: &Path, m: &Manifest) -> Result<PathBuf> {
    let loader = m.loader.as_str();
    if loader != "neoforge" && loader != "forge" {
        bail!("Серверу нужен NeoForge или Forge, а в manifest.json указан загрузчик «{loader}».");
    }
    let label = if loader == "neoforge" { "NeoForge" } else { "Forge" };
    let ver = match m.pinned_loader_version() {
        Some(v) => v,
        None => launcher_core::loaders::resolve_version(c, &m.minecraft, loader).await?,
    };
    let args = loader_args_file(server, loader, &m.minecraft, &ver);
    if args.exists() {
        return Ok(args);
    }
    let (url, installer_name) = if loader == "neoforge" {
        (
            format!("https://maven.neoforged.net/releases/net/neoforged/neoforge/{ver}/neoforge-{ver}-installer.jar"),
            format!("neoforge-{ver}-installer.jar"),
        )
    } else {
        let full = format!("{}-{ver}", m.minecraft);
        (
            format!("https://maven.minecraftforge.net/net/minecraftforge/forge/{full}/forge-{full}-installer.jar"),
            format!("forge-{full}-installer.jar"),
        )
    };
    let installer = server.join(&installer_name);
    say(&format!("Скачиваю установщик {label}…"));
    net::download(c, &url, &installer, None).await?;
    say(&format!("Устанавливаю сервер {label} (несколько минут, это нормально)…"));
    let st = Command::new(java).arg("-jar").arg(&installer_name).arg("--installServer").current_dir(server).status().await?;
    if !st.success() || !args.exists() {
        bail!("Установщик {label} завершился с ошибкой. Посмотрите текст выше (installer.jar.log в папке server).");
    }
    let _ = tokio::fs::remove_file(&installer).await;
    Ok(args)
}

/// Оставляет только те моды, которые нужны серверу
async fn server_mods(c: &reqwest::Client, mods: &[ModEntry], exclude: &[String]) -> Vec<ModEntry> {
    let mut keep: Vec<ModEntry> = mods
        .iter()
        .filter(|m| !exclude.iter().any(|x| !x.is_empty() && m.file.to_lowercase().contains(&x.to_lowercase())))
        .cloned()
        .collect();
    let client_only = match find_client_only(c, &keep).await {
        Ok(s) => s,
        Err(e) => {
            say(&format!("Не удалось спросить Modrinth, какие моды клиентские ({e:#}). Ставлю все; если сервер не запустится, добавьте лишние в \"exclude\"."));
            return keep;
        }
    };
    keep.retain(|m| !client_only.contains(&m.sha1.to_lowercase()));
    keep
}

/// Возвращает sha1 файлов, относящихся к клиентским модам
async fn find_client_only(c: &reqwest::Client, mods: &[ModEntry]) -> Result<HashSet<String>> {
    let hashes: Vec<String> = mods.iter().filter(|m| !m.sha1.is_empty()).map(|m| m.sha1.to_lowercase()).collect();
    let found: Value = c
        .post(format!("{MODRINTH}/version_files"))
        .json(&serde_json::json!({"hashes": hashes, "algorithm": "sha1"}))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let mut by_project: std::collections::HashMap<String, Vec<String>> = Default::default();
    if let Some(o) = found.as_object() {
        for (hash, ver) in o {
            if let Some(p) = ver["project_id"].as_str() {
                by_project.entry(p.to_string()).or_default().push(hash.clone());
            }
        }
    }
    let ids: Vec<String> = by_project.keys().cloned().collect();
    let mut client_only_projects_set = HashSet::new();
    for chunk in ids.chunks(80) {
        let r: Value = c
            .get(format!("{MODRINTH}/projects"))
            .query(&[("ids", serde_json::to_string(chunk)?)])
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        client_only_projects_set.extend(client_only_projects(&r));
    }
    let mut out = HashSet::new();
    for p in client_only_projects_set {
        if let Some(h) = by_project.get(&p) {
            out.extend(h.iter().cloned());
        }
    }
    Ok(out)
}

async fn sync_server_mods(c: &reqwest::Client, server: &Path, mods: &[ModEntry]) -> Result<()> {
    let dir = server.join("mods");
    tokio::fs::create_dir_all(&dir).await?;
    let items: Vec<net::Item> = mods
        .iter()
        .map(|e| net::Item { url: e.url.clone(), dest: dir.join(&e.file), sha1: (!e.sha1.is_empty()).then(|| e.sha1.clone()), size: e.size })
        .collect();
    net::download_many(c, items, true, 6, |d, t| {
        if d == t || d % 20 == 0 {
            say(&format!("Моды: {d}/{t}"))
        }
    })
    .await
    .context("ошибка при скачивании модов")?;
    let state = server.join(".managed-mods.json");
    let prev: Vec<String> = std::fs::read(&state).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default();
    let now: Vec<String> = mods.iter().map(|e| e.file.clone()).collect();
    for f in prev.iter().filter(|f| !now.contains(f)) {
        let _ = std::fs::remove_file(dir.join(f));
    }
    std::fs::write(&state, serde_json::to_vec(&now)?)?;
    Ok(())
}

/// Мод входа по паролю: ищем на Modrinth подходящую версию для Forge и этой версии Minecraft
async fn ensure_auth_mod(c: &reqwest::Client, server: &Path, slug: &str, mc: &str, loader: &str) -> Result<()> {
    if slug.is_empty() || !slug.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        bail!("Некорректный slug мода входа");
    }
    let v: Value = c
        .get(format!("{MODRINTH}/project/{slug}/version"))
        .query(&[("loaders", format!("[\"{loader}\"]")), ("game_versions", format!("[\"{mc}\"]"))])
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let ver = v.as_array().and_then(|a| a.first()).context("на Modrinth нет версии этого мода под ваш загрузчик и Minecraft")?;
    let files = ver["files"].as_array().context("у версии нет файлов")?;
    let f = files.iter().find(|f| f["primary"].as_bool() == Some(true)).or_else(|| files.first()).context("нет файла")?;
    let name = f["filename"].as_str().context("нет имени файла")?;
    let url = f["url"].as_str().context("нет ссылки")?;
    if name.contains('/') || name.contains('\\') || name.contains("..") {
        bail!("Подозрительное имя файла");
    }
    let dest = server.join("mods").join(name);
    if !dest.exists() {
        say(&format!("Ставлю мод входа по паролю: {name}"));
        net::download(c, url, &dest, f["hashes"]["sha1"].as_str()).await?;
    }
    // запоминаем имя файла, чтобы потом можно было убрать мод входа
    std::fs::write(server.join(".auth-mod-file"), name)?;
    Ok(())
}

/// Удаляет мод входа по паролю, который эта программа ставила раньше
fn remove_auth_mod(server: &Path) {
    let marker = server.join(".auth-mod-file");
    if let Ok(name) = std::fs::read_to_string(&marker) {
        let name = name.trim();
        if !name.is_empty() && !name.contains('/') && !name.contains('\\') && !name.contains("..") {
            let jar = server.join("mods").join(name);
            if jar.exists() && std::fs::remove_file(&jar).is_ok() {
                say(&format!("Мод входа по паролю удалён с сервера: {name}"));
            }
        }
        let _ = std::fs::remove_file(&marker);
    }
}

// ---------- запуск, копии, туннель ----------

fn zip_dir(src: &Path, dest: &Path) -> Result<()> {
    use std::io::Write;
    let f = std::fs::File::create(dest)?;
    let mut z = zip::ZipWriter::new(f);
    let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    fn walk(z: &mut zip::ZipWriter<std::fs::File>, root: &Path, dir: &Path, opts: zip::write::SimpleFileOptions) -> Result<()> {
        use std::io::Write;
        for e in std::fs::read_dir(dir)? {
            let e = e?;
            let p = e.path();
            let rel = p.strip_prefix(root)?.to_string_lossy().replace('\\', "/");
            if e.file_type()?.is_dir() {
                walk(z, root, &p, opts)?;
            } else if rel != "session.lock" && !rel.ends_with("/session.lock") {
                // файл может быть занят сервером — такой пропускаем, копия всё равно целая за счёт save-off
                if let Ok(data) = std::fs::read(&p) {
                    z.start_file(rel, opts)?;
                    z.write_all(&data)?;
                }
            }
        }
        Ok(())
    }
    walk(&mut z, src, src, opts)?;
    z.finish()?.flush()?;
    Ok(())
}

async fn make_backup(server: &Path, keep: usize) -> Result<()> {
    let world = server.join("world");
    if !world.exists() {
        return Ok(());
    }
    let dir = server.parent().unwrap_or(server).join("backups");
    tokio::fs::create_dir_all(&dir).await?;
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs();
    let dest = dir.join(format!("world-{secs}.zip"));
    let d2 = dest.clone();
    tokio::task::spawn_blocking(move || zip_dir(&world, &d2)).await??;
    let mut all: Vec<PathBuf> = std::fs::read_dir(&dir)?.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().map_or(false, |x| x == "zip")).collect();
    all.sort();
    while all.len() > keep.max(1) {
        let _ = std::fs::remove_file(all.remove(0));
    }
    say(&format!("Резервная копия мира: {}", dest.display()));
    Ok(())
}

type SharedStdin = Arc<Mutex<Option<ChildStdin>>>;

async fn send_line(si: &SharedStdin, line: &str) {
    if let Some(s) = si.lock().await.as_mut() {
        let _ = s.write_all(format!("{line}\n").as_bytes()).await;
        let _ = s.flush().await;
    }
}

fn spawn_server(java: &Path, server: &Path, args_file: &Path) -> Result<Child> {
    let rel = args_file.strip_prefix(server).unwrap_or(args_file);
    Ok(Command::new(java)
        .arg("@user_jvm_args.txt")
        .arg(format!("@{}", rel.to_string_lossy().replace('\\', "/")))
        .arg("nogui")
        .current_dir(server)
        .stdin(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .context("не удалось запустить Java")?)
}

/// Открывает порт в брандмауэре Windows и печатает адрес, по которому заходят друзья
async fn network_help(cfg: &Config) {
    if cfg!(windows) && cfg.open_firewall {
        let mut ports = vec![(cfg.port, "Shadow Minecraft Server")];
        if cfg.skin_port > 0 {
            ports.push((cfg.skin_port, "Shadow Skin Server"));
        }
        for (port, label) in ports {
            let ok = Command::new("netsh")
                .args(["advfirewall", "firewall", "add", "rule"])
                .arg(format!("name={label} {port}"))
                .args(["dir=in", "action=allow", "protocol=TCP"])
                .arg(format!("localport={port}"))
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .await
                .map(|s| s.success())
                .unwrap_or(false);
            if ok {
                say(&format!("Порт {port} открыт в брандмауэре Windows."));
            } else {
                say(&format!("Не удалось открыть порт {port} в брандмауэре (нужны права администратора). Запустите программу правой кнопкой → «От имени администратора» или откройте порт вручную (см. SERVER_RU.md)."));
            }
        }
    }
    if cfg!(target_os = "linux") && cfg.open_firewall {
        let ports = if cfg.skin_port > 0 { format!("{} и {}", cfg.port, cfg.skin_port) } else { cfg.port.to_string() };
        say(&format!("Linux: если включён брандмауэр, откройте TCP-порты {ports} (Ubuntu: sudo ufw allow {}/tcp).", cfg.port));
    }
    let host = if !cfg.public_host.is_empty() {
        Some(cfg.public_host.clone())
    } else {
        match net::client().get("https://api.ipify.org").timeout(Duration::from_secs(8)).send().await {
            Ok(r) => r.text().await.ok().map(|t| t.trim().to_string()).filter(|t| !t.is_empty() && t.len() < 64),
            Err(_) => None,
        }
    };
    match host {
        Some(h) => say(&format!("Друзья заходят по адресу: {h}:{}  (на роутере должен быть проброс TCP-порта {} на этот компьютер)", cfg.port, cfg.port)),
        None => say(&format!("Внешний IP определить не удалось. Впишите его в \"public_host\". Порт на роутере: TCP {}", cfg.port)),
    }
}

async fn setup(cfg: &Config, base: &Path) -> Result<(PathBuf, PathBuf)> {
    let c = net::client();
    let rep = reporter();
    let server = base.join("server");
    tokio::fs::create_dir_all(&server).await?;
    tokio::fs::write(server.join("server-icon.png"), include_bytes!("../../../server-example/server-icon.png")).await?;

    say("Читаю manifest.json…");
    let m: Manifest = net::get_json(&c, &cfg.manifest_url).await.context("не удалось скачать manifest.json — проверьте manifest_url")?;
    say(&format!("Сборка «{}» {} · Minecraft {} · {} {}", m.name, m.version, m.minecraft, m.loader, m.pinned_loader_version().unwrap_or_default()));

    let java = java_path(&c, base, &m.minecraft, &rep).await?;
    let args = ensure_loader_server(&c, &java, &server, &m).await?;

    let mods = server_mods(&c, &m.mods, &cfg.exclude).await;
    say(&format!("На сервер пойдёт {} модов из {} (остальные нужны только игрокам)", mods.len(), m.mods.len()));
    sync_server_mods(&c, &server, &mods).await?;
    if mods.iter().any(|x| x.file.to_lowercase().contains("voicechat")) {
        say("Голосовой чат: на роутере нужен проброс UDP-порта 24454 на этот компьютер (и разрешение в брандмауэре Windows), иначе голоса не будет.");
    }
    if cfg.auth_mod.is_empty() {
        remove_auth_mod(&server);
        say("Вход по паролю выключен: игроки заходят просто по нику (зайти под чужим ником сможет кто угодно).");
    } else {
        ensure_auth_mod(&c, &server, &cfg.auth_mod, &m.minecraft, &m.loader).await.context("не удалось поставить мод входа по паролю (сервер без него не запускаю: он был бы открыт для всех)")?;
    }

    tokio::fs::write(server.join("eula.txt"), "eula=true\n").await?;
    let props = server.join("server.properties");
    let old = std::fs::read_to_string(&props).unwrap_or_default();
    let new = merge_properties(
        &old,
        &[
            ("online-mode", "false".into()),
            ("server-port", cfg.port.to_string()),
            ("motd", cfg.motd.clone()),
            ("max-players", cfg.max_players.to_string()),
            ("view-distance", cfg.view_distance.to_string()),
            ("simulation-distance", cfg.simulation_distance.to_string()),
            ("enforce-secure-profile", "false".into()),
        ],
    );
    tokio::fs::write(&props, new).await?;
    Ok((java, args))
}

async fn run(cfg: Config, base: PathBuf) -> Result<()> {
    let (java, args) = setup(&cfg, &base).await?;
    let server = base.join("server");
    tokio::fs::write(server.join("user_jvm_args.txt"), jvm_args(cfg.ram_mb)).await?;

    network_help(&cfg).await;
    if cfg.skin_port > 0 {
        let (port, dir) = (cfg.skin_port, base.join("skins-data"));
        say(&format!("Сервер скинов: порт {port} (проверка: http://localhost:{port}/health). В launcher-config.json лаунчера: \"skin_server\": \"http://ВАШ_IP:{port}\""));
        tokio::spawn(async move {
            if let Err(e) = launcher_core::skinserver::serve(port, dir).await {
                say(&format!("Сервер скинов не запустился: {e}. Возможно, порт {port} занят — поменяйте skin_port."));
            }
        });
    }
    if cfg.backups {
        if let Err(e) = make_backup(&server, cfg.backups_keep).await {
            say(&format!("Копия перед запуском не сделана: {e:#}"));
        }
    }

    // всё, что вы печатаете в этом окне, уходит в консоль сервера (например: op ВашНик)
    let stdin: SharedStdin = Arc::new(Mutex::new(None));
    let st2 = stdin.clone();
    tokio::spawn(async move {
        let mut lines = BufReader::new(tokio::io::stdin()).lines();
        while let Ok(Some(l)) = lines.next_line().await {
            send_line(&st2, &l).await;
        }
    });
    if cfg.backups && cfg.backup_minutes > 0 {
        let (st3, srv, mins, keep) = (stdin.clone(), server.clone(), cfg.backup_minutes, cfg.backups_keep);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(mins * 60)).await;
                send_line(&st3, "save-off").await;
                send_line(&st3, "save-all flush").await;
                tokio::time::sleep(Duration::from_secs(10)).await;
                if let Err(e) = make_backup(&srv, keep).await {
                    say(&format!("Резервная копия не удалась: {e:#}"));
                }
                send_line(&st3, "save-on").await;
            }
        });
    }

    let mut crashes: Vec<std::time::Instant> = vec![];
    loop {
        say("Запускаю сервер. Остановить: команда stop или Ctrl+C.");
        let mut child = spawn_server(&java, &server, &args)?;
        *stdin.lock().await = child.stdin.take();
        let status = tokio::select! {
            s = child.wait() => s?,
            _ = tokio::signal::ctrl_c() => {
                say("Останавливаю сервер, сохраняю мир…");
                send_line(&stdin, "stop").await;
                let _ = tokio::time::timeout(Duration::from_secs(90), child.wait()).await;
                return Ok(());
            }
        };
        *stdin.lock().await = None;
        if status.success() {
            say("Сервер остановлен.");
            return Ok(());
        }
        crashes.retain(|t| t.elapsed() < Duration::from_secs(600));
        crashes.push(std::time::Instant::now());
        if crashes.len() >= 4 {
            bail!("Сервер упал 4 раза за 10 минут — дальше не перезапускаю. Смотрите server/logs/latest.log и пришлите его мне.");
        }
        say(&format!("Сервер завершился с ошибкой ({status}). Перезапуск через 10 секунд…"));
        tokio::time::sleep(Duration::from_secs(10)).await;
    }
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let cfg_path = PathBuf::from(args.get(1).cloned().unwrap_or_else(|| "shadow-server.json".into()));
    let base = cfg_path.parent().filter(|p| !p.as_os_str().is_empty()).map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from("."));
    // Абсолютный путь обязателен: Java и сервер запускаются из подпапки server, относительные пути там ломаются
    let base = if base.is_absolute() { base } else { std::env::current_dir().map(|d| d.join(&base)).unwrap_or(base) };
    let code = match real_main(&cfg_path, base).await {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("\n[shadow-server] ОШИБКА: {e:#}");
            1
        }
    };
    // чтобы окно не закрылось мгновенно и вы успели прочитать текст
    if cfg!(windows) {
        say("Нажмите Enter, чтобы закрыть окно…");
        let _ = BufReader::new(tokio::io::stdin()).lines().next_line().await;
    }
    std::process::exit(code);
}

async fn real_main(cfg_path: &Path, base: PathBuf) -> Result<()> {
    if !cfg_path.exists() {
        std::fs::write(cfg_path, serde_json::to_string_pretty(&Config::default())?)?;
        say(&format!("Создан файл настроек {}", cfg_path.display()));
        say("Откройте его в Блокноте, впишите manifest_url (как в лаунчере), поставьте accept_eula: true и запустите программу снова.");
        return Ok(());
    }
    let cfg: Config = serde_json::from_slice(&std::fs::read(cfg_path)?).context("файл shadow-server.json повреждён (проверьте запятые и кавычки)")?;
    if cfg.manifest_url.is_empty() || cfg.manifest_url.contains("ВАШ_ЛОГИН") {
        bail!("В shadow-server.json не указан manifest_url");
    }
    if !cfg.accept_eula {
        bail!("Чтобы запустить сервер, примите лицензию Minecraft https://aka.ms/MinecraftEULA и поставьте в shadow-server.json \"accept_eula\": true");
    }
    run(cfg, base).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn properties_merge() {
        let out = merge_properties("# comment\nonline-mode=true\nmotd=A\nlevel-name=world\n", &[("online-mode", "false".into()), ("max-players", "5".into())]);
        assert!(out.contains("online-mode=false\n"));
        assert!(!out.contains("online-mode=true"));
        assert!(out.contains("level-name=world\n"));
        assert!(out.contains("# comment\n"));
        assert!(out.ends_with("max-players=5\n"));
    }

    #[test]
    fn client_only_detect() {
        let v: Value = serde_json::json!([{"id":"a","server_side":"unsupported"},{"id":"b","server_side":"required"},{"id":"c","server_side":"optional"}]);
        let s = client_only_projects(&v);
        assert_eq!(s.len(), 1);
        assert!(s.contains("a"));
    }

    #[test]
    fn jvm() {
        assert!(jvm_args(6144).contains("-Xmx6144M"));
        assert!(jvm_args(6144).contains("-Xms3072M"));
    }

    #[test]
    fn zip_roundtrip() {
        let d = std::env::temp_dir().join(format!("ss-test-{}", std::process::id()));
        std::fs::create_dir_all(d.join("world/region")).unwrap();
        std::fs::write(d.join("world/level.dat"), b"x").unwrap();
        std::fs::write(d.join("world/region/r.0.0.mca"), b"yy").unwrap();
        zip_dir(&d.join("world"), &d.join("w.zip")).unwrap();
        let z = zip::ZipArchive::new(std::fs::File::open(d.join("w.zip")).unwrap()).unwrap();
        assert_eq!(z.len(), 2);
        let _ = std::fs::remove_dir_all(&d);
    }
}
