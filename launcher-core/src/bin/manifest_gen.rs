//! Генератор manifest.json: берёт pack/pack.json и pack/mods.json,
//! ищет каждый мод на Modrinth, записывает ссылки и контрольные суммы
//! и сам добавляет все обязательные зависимости (required) этих модов.
//! Запуск: cargo run --release --bin manifest_gen -- pack manifest.json

use launcher_core::manifest::{Manifest, ModEntry};
use serde::Deserialize;
use std::collections::{HashSet, VecDeque};
use std::time::Duration;

#[derive(Deserialize)]
struct ModWish {
    /// Название для поиска на Modrinth
    title: String,
    /// Точное имя файла (если пусто — берётся самая новая версия)
    #[serde(default)]
    file: Option<String>,
    /// Если автопоиск ошибся — впишите slug мода с modrinth.com
    #[serde(default)]
    slug: Option<String>,
    /// Прямая ссылка (для модов не с Modrinth); тогда нужен и sha1
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    sha1: Option<String>,
    /// true — если мода нет под эту версию, это не ошибка (просто пропустить)
    #[serde(default)]
    optional: bool,
}

#[derive(Deserialize)]
struct SearchResp {
    hits: Vec<Hit>,
}
#[derive(Deserialize)]
struct Hit {
    project_id: String,
    title: String,
}
#[derive(Deserialize, Clone)]
struct Dep {
    project_id: Option<String>,
    version_id: Option<String>,
    dependency_type: String,
}
#[derive(Deserialize, Clone)]
struct Version {
    project_id: String,
    #[serde(default)]
    version_type: String,
    #[serde(default)]
    loaders: Vec<String>,
    #[serde(default)]
    game_versions: Vec<String>,
    files: Vec<VFile>,
    #[serde(default)]
    dependencies: Vec<Dep>,
}
#[derive(Deserialize, Clone)]
struct VFile {
    #[serde(default)]
    primary: bool,
    filename: String,
    url: String,
    size: u64,
    hashes: Hashes,
}
#[derive(Deserialize, Clone)]
struct Hashes {
    sha1: String,
}
#[derive(Deserialize)]
struct Project {
    title: String,
}

const API: &str = "https://api.modrinth.com/v2";

async fn pause() {
    tokio::time::sleep(Duration::from_millis(250)).await;
}

/// Все подходящие версии проекта: сначала релизы, потом beta, потом alpha (внутри — от новых к старым)
async fn versions(c: &reqwest::Client, id_or_slug: &str, mc: &str, loader: &str) -> anyhow::Result<Vec<Version>> {
    pause().await;
    let url = format!(
        "{API}/project/{id_or_slug}/version?game_versions=%5B%22{mc}%22%5D&loaders=%5B%22{loader}%22%5D"
    );
    let mut vs: Vec<Version> = c.get(url).send().await?.error_for_status()?.json().await?;
    let rank = |t: &str| match t { "release" => 0, "beta" => 1, _ => 2 };
    vs.sort_by_key(|v| rank(&v.version_type)); // сортировка стабильная: порядок «новые сверху» сохраняется
    Ok(vs)
}

/// Основной .jar версии (не sources/javadoc)
fn main_jar(v: &Version) -> Option<VFile> {
    let jars = || v.files.iter().filter(|f| f.filename.ends_with(".jar") && !f.filename.ends_with("-sources.jar") && !f.filename.ends_with("-javadoc.jar"));
    jars().find(|f| f.primary).or_else(|| jars().next()).cloned()
}

async fn version_by_id(c: &reqwest::Client, id: &str) -> anyhow::Result<Version> {
    pause().await;
    Ok(c.get(format!("{API}/version/{id}")).send().await?.error_for_status()?.json().await?)
}

async fn project_title(c: &reqwest::Client, id: &str) -> String {
    pause().await;
    let r = async { anyhow::Ok(c.get(format!("{API}/project/{id}")).send().await?.error_for_status()?.json::<Project>().await?) }.await;
    r.map(|p| p.title).unwrap_or_else(|_| id.to_string())
}

/// Выбирает файл: точное имя (если задано) или самый новый .jar
fn pick(vs: &[Version], file: &Option<String>) -> Option<(Version, VFile)> {
    if let Some(name) = file {
        for v in vs {
            if let Some(f) = v.files.iter().find(|f| &f.filename == name) {
                return Some((v.clone(), f.clone()));
            }
        }
        // точного файла нет (мод обновили) — берём самый новый
        for v in vs {
            if let Some(f) = main_jar(v) {
                eprintln!("   ! файл {:?} не найден, взят новее: {}", file, f.filename);
                return Some((v.clone(), f));
            }
        }
        return None;
    }
    for v in vs {
        if let Some(f) = main_jar(v) {
            if v.version_type != "release" {
                eprintln!("   ! только предварительная версия ({}): {}", v.version_type, f.filename);
            }
            return Some((v.clone(), f));
        }
    }
    None
}

async fn search(c: &reqwest::Client, query: &str, mc: &str, loader: &str) -> anyhow::Result<Vec<Hit>> {
    pause().await;
    let facets = format!("[[\"versions:{mc}\"],[\"categories:{loader}\"],[\"project_type:mod\"]]");
    let r: SearchResp = c
        .get(format!("{API}/search"))
        .query(&[("query", query), ("facets", facets.as_str()), ("limit", "6")])
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    Ok(r.hits)
}

async fn resolve(c: &reqwest::Client, w: &ModWish, mc: &str, loader: &str) -> anyhow::Result<Option<(Version, VFile)>> {
    // 1) если указан slug — пробуем его; если не вышло, ищем по названию
    if let Some(slug) = &w.slug {
        match versions(c, slug, mc, loader).await {
            Ok(vs) => {
                if let Some(r) = pick(&vs, &w.file) {
                    return Ok(Some(r));
                }
            }
            Err(e) => eprintln!("   ! slug «{slug}» не подошёл ({e}), ищу по названию"),
        }
    }
    // 2) поиск по названию
    for h in search(c, &w.title, mc, loader).await? {
        if let Some(r) = pick(&versions(c, &h.project_id, mc, loader).await?, &w.file) {
            eprintln!("   найдено в проекте «{}»", h.title);
            return Ok(Some(r));
        }
    }
    Ok(None)
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let pack = args.get(1).map(String::as_str).unwrap_or("pack");
    let out = args.get(2).map(String::as_str).unwrap_or("manifest.json");

    let mut m: Manifest = serde_json::from_slice(&std::fs::read(format!("{pack}/pack.json"))?)?;
    let wishes: Vec<ModWish> = serde_json::from_slice(&std::fs::read(format!("{pack}/mods.json"))?)?;
    let c = reqwest::Client::builder()
        .user_agent("ShadowLauncher-manifest/0.3 (github actions)")
        .build()?;
    let loader = m.loader.clone();
    eprintln!("Сборка: Minecraft {} · загрузчик {}", m.minecraft, loader);

    // фиксируем версию загрузчика в манифесте: у всех игроков и на сервере она будет одинаковой
    if m.loader_version.is_empty() && (loader == "neoforge" || (loader == "forge" && m.forge.is_empty())) {
        match launcher_core::loaders::resolve_version(&c, &m.minecraft, &loader).await {
            Ok(v) => {
                eprintln!("Версия {loader}: {v}");
                m.loader_version = v;
            }
            Err(e) => eprintln!("!!! Не удалось определить версию {loader}: {e:#} (лаунчер подберёт её сам)"),
        }
    } else if m.loader_version.is_empty() && !m.forge.is_empty() {
        m.loader_version = m.forge.clone();
    }
    m.forge.clear();

    let mut failed = Vec::new();
    let mut skipped: Vec<String> = Vec::new();
    let mut have_files: HashSet<String> = HashSet::new();
    let mut have_projects: HashSet<String> = HashSet::new();
    let mut queue: VecDeque<Dep> = VecDeque::new();
    m.mods.clear();

    // ---- проход 1: моды из списка ----
    for (i, w) in wishes.iter().enumerate() {
        eprintln!("[{}/{}] {}", i + 1, wishes.len(), w.title);
        if let (Some(url), Some(sha1), Some(file)) = (&w.url, &w.sha1, &w.file) {
            have_files.insert(file.clone());
            m.mods.push(ModEntry { name: w.title.clone(), file: file.clone(), url: url.clone(), sha1: sha1.clone(), size: None });
            continue;
        }
        match resolve(&c, w, &m.minecraft, &loader).await {
            Ok(Some((v, f))) => {
                have_projects.insert(v.project_id.clone());
                for d in &v.dependencies {
                    if d.dependency_type == "required" {
                        queue.push_back(d.clone());
                    }
                }
                if have_files.insert(f.filename.clone()) {
                    m.mods.push(ModEntry { name: w.title.clone(), file: f.filename, url: f.url, sha1: f.hashes.sha1, size: Some(f.size) });
                }
            }
            Ok(None) if w.optional => {
                eprintln!("   (пропущен, необязательный): {} не найден под {} {}", w.title, loader, m.minecraft);
                skipped.push(w.title.clone());
            }
            Ok(None) => {
                eprintln!("   !!! НЕ НАЙДЕН: {} ({:?})", w.title, w.file);
                failed.push(w.title.clone());
            }
            Err(e) => {
                eprintln!("   !!! ОШИБКА: {} — {e:#}", w.title);
                failed.push(w.title.clone());
            }
        }
    }

    // ---- проход 2: обязательные зависимости (и их зависимости) ----
    eprintln!("\nДобавляю обязательные зависимости...");
    let mut added = Vec::new();
    while let Some(d) = queue.pop_front() {
        // известен конкретный файл-версия зависимости — берём её, иначе самую новую подходящую
        let found: anyhow::Result<Option<Version>> = async {
            if let Some(vid) = &d.version_id {
                let v = version_by_id(&c, vid).await?;
                if have_projects.contains(&v.project_id) {
                    return Ok(None);
                }
                // конкретная версия зависимости может быть под другой загрузчик/Minecraft — тогда берём подходящую
                if v.loaders.iter().any(|l| l == &loader) && v.game_versions.iter().any(|g| g == &m.minecraft) {
                    return Ok(Some(v));
                }
                let vs = versions(&c, &v.project_id, &m.minecraft, &loader).await?;
                return Ok(vs.into_iter().next());
            }
            if let Some(pid) = &d.project_id {
                if have_projects.contains(pid) {
                    return Ok(None);
                }
                let vs = versions(&c, pid, &m.minecraft, &loader).await?;
                return Ok(vs.into_iter().next());
            }
            Ok(None)
        }
        .await;
        match found {
            Ok(Some(v)) => {
                if !have_projects.insert(v.project_id.clone()) {
                    continue;
                }
                let Some(f) = main_jar(&v) else { continue };
                if m.exclude.iter().any(|x| !x.is_empty() && f.filename.to_lowercase().contains(&x.to_lowercase())) {
                    eprintln!("   - зависимость пропущена по списку exclude: {}", f.filename);
                    continue;
                }
                for dd in &v.dependencies {
                    if dd.dependency_type == "required" {
                        queue.push_back(dd.clone());
                    }
                }
                if have_files.insert(f.filename.clone()) {
                    let name = project_title(&c, &v.project_id).await;
                    eprintln!("   + зависимость: {name} ({})", f.filename);
                    added.push(name.clone());
                    m.mods.push(ModEntry { name, file: f.filename, url: f.url, sha1: f.hashes.sha1, size: Some(f.size) });
                }
            }
            Ok(None) => {}
            Err(e) => eprintln!("   ! зависимость пропущена: {e:#} (возможно, её нет под {loader} {})", m.minecraft),
        }
    }

    // типичные поломки: Iris без Sodium, а также Sodium и Embeddium вместе
    let has = |t: &str| m.mods.iter().any(|x| x.file.to_lowercase().contains(t));
    if has("iris") && !has("sodium") {
        eprintln!("!!! ВНИМАНИЕ: в сборке есть Iris, но нет Sodium — игра не запустится. Добавьте в pack/mods.json {{\"title\": \"Sodium\", \"slug\": \"sodium\"}}.");
    }
    if has("sodium") && has("embeddium") {
        eprintln!("!!! ВНИМАНИЕ: Sodium и Embeddium вместе — они конфликтуют. Уберите Embeddium (pack.json → \"exclude\": [\"embeddium\"]).");
    }

    std::fs::write(out, serde_json::to_vec_pretty(&m)?)?;
    eprintln!("\nГотово: {} модов записано в {out} (из них зависимостей добавлено: {})", m.mods.len(), added.len());
    if !skipped.is_empty() {
        eprintln!("Пропущены необязательные ({}): {}", skipped.len(), skipped.join(", "));
    }
    if !failed.is_empty() {
        eprintln!("Не найдены ({}): {}", failed.len(), failed.join(", "));
        eprintln!("Впишите для них \"slug\" в pack/mods.json и запустите снова.");
        std::process::exit(1);
    }
    Ok(())
}
