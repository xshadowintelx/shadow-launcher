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
    files: Vec<VFile>,
    #[serde(default)]
    dependencies: Vec<Dep>,
}
#[derive(Deserialize, Clone)]
struct VFile {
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

async fn versions(c: &reqwest::Client, id_or_slug: &str, mc: &str) -> anyhow::Result<Vec<Version>> {
    pause().await;
    let url = format!(
        "{API}/project/{id_or_slug}/version?game_versions=%5B%22{mc}%22%5D&loaders=%5B%22forge%22%5D"
    );
    Ok(c.get(url).send().await?.error_for_status()?.json().await?)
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
    for v in vs {
        for f in &v.files {
            let ok = match file {
                Some(name) => &f.filename == name,
                None => f.filename.ends_with(".jar"),
            };
            if ok {
                return Some((v.clone(), f.clone()));
            }
        }
    }
    // точного файла нет (мод обновили) — берём самый новый
    if file.is_some() {
        for v in vs {
            if let Some(f) = v.files.iter().find(|f| f.filename.ends_with(".jar")) {
                eprintln!("   ! файл {:?} не найден, взят новее: {}", file, f.filename);
                return Some((v.clone(), f.clone()));
            }
        }
    }
    None
}

async fn search(c: &reqwest::Client, query: &str, mc: &str) -> anyhow::Result<Vec<Hit>> {
    pause().await;
    let facets = format!("[[\"versions:{mc}\"],[\"categories:forge\"],[\"project_type:mod\"]]");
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

async fn resolve(c: &reqwest::Client, w: &ModWish, mc: &str) -> anyhow::Result<Option<(Version, VFile)>> {
    // 1) если указан slug — пробуем его; если не вышло, ищем по названию
    if let Some(slug) = &w.slug {
        match versions(c, slug, mc).await {
            Ok(vs) => {
                if let Some(r) = pick(&vs, &w.file) {
                    return Ok(Some(r));
                }
            }
            Err(e) => eprintln!("   ! slug «{slug}» не подошёл ({e}), ищу по названию"),
        }
    }
    // 2) поиск по названию
    for h in search(c, &w.title, mc).await? {
        if let Some(r) = pick(&versions(c, &h.project_id, mc).await?, &w.file) {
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
        .user_agent("ShadowLauncher-manifest/0.2 (github actions)")
        .build()?;

    let mut failed = Vec::new();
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
        match resolve(&c, w, &m.minecraft).await {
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
                return Ok(Some(v));
            }
            if let Some(pid) = &d.project_id {
                if have_projects.contains(pid) {
                    return Ok(None);
                }
                let vs = versions(&c, pid, &m.minecraft).await?;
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
                let Some(f) = v.files.iter().find(|f| f.filename.ends_with(".jar")).cloned() else { continue };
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
            Err(e) => eprintln!("   ! зависимость пропущена: {e:#} (возможно, она не для Forge 1.20.1)"),
        }
    }

    std::fs::write(out, serde_json::to_vec_pretty(&m)?)?;
    eprintln!("\nГотово: {} модов записано в {out} (из них зависимостей добавлено: {})", m.mods.len(), added.len());
    if !failed.is_empty() {
        eprintln!("Не найдены ({}): {}", failed.len(), failed.join(", "));
        eprintln!("Впишите для них \"slug\" в pack/mods.json и запустите снова.");
        std::process::exit(1);
    }
    Ok(())
}
