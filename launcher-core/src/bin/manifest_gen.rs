//! Генератор manifest.json: берёт pack/pack.json и pack/mods.json,
//! ищет каждый мод на Modrinth и записывает ссылки и контрольные суммы.
//! Запуск: cargo run --release --bin manifest_gen -- pack manifest.json

use launcher_core::manifest::{Manifest, ModEntry};
use serde::Deserialize;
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
#[derive(Deserialize)]
struct Version {
    files: Vec<VFile>,
}
#[derive(Deserialize)]
struct VFile {
    filename: String,
    url: String,
    size: u64,
    hashes: Hashes,
}
#[derive(Deserialize)]
struct Hashes {
    sha1: String,
}

const API: &str = "https://api.modrinth.com/v2";

async fn versions(c: &reqwest::Client, id_or_slug: &str, mc: &str) -> anyhow::Result<Vec<Version>> {
    tokio::time::sleep(Duration::from_millis(250)).await;
    let url = format!(
        "{API}/project/{id_or_slug}/version?game_versions=%5B%22{mc}%22%5D&loaders=%5B%22forge%22%5D"
    );
    Ok(c.get(url).send().await?.error_for_status()?.json().await?)
}

fn pick(vs: &[Version], file: &Option<String>) -> Option<VFile> {
    for v in vs {
        for f in &v.files {
            match file {
                Some(name) if &f.filename == name => return Some(clone(f)),
                None => {
                    if f.filename.ends_with(".jar") {
                        return Some(clone(f));
                    }
                }
                _ => {}
            }
        }
    }
    None
}

fn clone(f: &VFile) -> VFile {
    VFile {
        filename: f.filename.clone(),
        url: f.url.clone(),
        size: f.size,
        hashes: Hashes { sha1: f.hashes.sha1.clone() },
    }
}

async fn resolve(c: &reqwest::Client, w: &ModWish, mc: &str) -> anyhow::Result<Option<VFile>> {
    if let Some(slug) = &w.slug {
        return Ok(pick(&versions(c, slug, mc).await?, &w.file));
    }
    tokio::time::sleep(Duration::from_millis(250)).await;
    let facets = format!("[[\"versions:{mc}\"],[\"categories:forge\"],[\"project_type:mod\"]]");
    let r: SearchResp = c
        .get(format!("{API}/search"))
        .query(&[("query", w.title.as_str()), ("facets", facets.as_str()), ("limit", "6")])
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    for h in &r.hits {
        if let Some(f) = pick(&versions(c, &h.project_id, mc).await?, &w.file) {
            eprintln!("   найдено в проекте «{}»", h.title);
            return Ok(Some(f));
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
        .user_agent("WinterLauncher-manifest/0.1 (github actions)")
        .build()?;

    let mut failed = Vec::new();
    m.mods.clear();
    for (i, w) in wishes.iter().enumerate() {
        eprintln!("[{}/{}] {}", i + 1, wishes.len(), w.title);
        if let (Some(url), Some(sha1), Some(file)) = (&w.url, &w.sha1, &w.file) {
            m.mods.push(ModEntry { name: w.title.clone(), file: file.clone(), url: url.clone(), sha1: sha1.clone(), size: None });
            continue;
        }
        match resolve(&c, w, &m.minecraft).await {
            Ok(Some(f)) => m.mods.push(ModEntry {
                name: w.title.clone(),
                file: f.filename,
                url: f.url,
                sha1: f.hashes.sha1,
                size: Some(f.size),
            }),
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
    std::fs::write(out, serde_json::to_vec_pretty(&m)?)?;
    eprintln!("\nГотово: {} модов записано в {out}", m.mods.len());
    if !failed.is_empty() {
        eprintln!("Не найдены ({}): {}", failed.len(), failed.join(", "));
        eprintln!("Впишите для них \"slug\" в pack/mods.json и запустите снова.");
        std::process::exit(1);
    }
    Ok(())
}
