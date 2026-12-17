//! Поиск модов на Modrinth, автоматический подбор зависимостей и сохранение своих сборок.

use crate::{app_dir, manifest::ModEntry, net};
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;

const API: &str = "https://api.modrinth.com/v2";

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ModHit {
    pub project_id: String,
    pub slug: String,
    pub title: String,
    pub description: String,
    pub downloads: u64,
    pub icon_url: Option<String>,
    pub author: String,
}

/// Подробности о моде для окна с описанием
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct ModDetails {
    pub title: String,
    pub summary: String,
    /// Текст описания (Modrinth — markdown, CurseForge — уже очищенный текст)
    pub body: String,
    pub images: Vec<String>,
    pub downloads: u64,
    pub categories: Vec<String>,
}

#[derive(Deserialize)]
struct SearchResp {
    hits: Vec<ModHit>,
}

pub fn loader_ok(l: &str) -> bool {
    matches!(l, "forge" | "fabric" | "neoforge" | "quilt")
}

fn mc_ok(v: &str) -> bool {
    !v.is_empty() && v.len() <= 16 && v.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
}

/// Пустой запрос — самые скачиваемые моды (то, что показываем сразу), иначе поиск по названию.
pub async fn search(query: &str, mc: &str, loader: &str, offset: u32) -> Result<Vec<ModHit>> {
    if !mc_ok(mc) || !loader_ok(loader) {
        bail!("Неверная версия или загрузчик");
    }
    let facets = format!("[[\"versions:{mc}\"],[\"categories:{loader}\"],[\"project_type:mod\"]]");
    let index = if query.trim().is_empty() { "downloads" } else { "relevance" };
    let r: SearchResp = net::client()
        .get(format!("{API}/search"))
        .query(&[
            ("query", query.trim()),
            ("facets", facets.as_str()),
            ("index", index),
            ("limit", "30"),
            ("offset", &offset.to_string()),
        ])
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    // id получает приставку источника: так лаунчер отличает моды Modrinth от CurseForge
    Ok(r.hits.into_iter().map(|mut h| { h.project_id = format!("mr:{}", h.project_id); h }).collect())
}

#[derive(Deserialize)]
struct FullProject {
    #[serde(default)]
    title: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    downloads: u64,
    #[serde(default)]
    categories: Vec<String>,
    #[serde(default)]
    gallery: Vec<GalleryImg>,
}
#[derive(Deserialize)]
struct GalleryImg {
    url: String,
    #[serde(default)]
    featured: bool,
}

/// Описание и скриншоты мода (raw id без приставки)
pub async fn details(id: &str) -> Result<ModDetails> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        bail!("Неверный id мода");
    }
    let p: FullProject = net::client().get(format!("{API}/project/{id}")).send().await?.error_for_status()?.json().await?;
    let mut g = p.gallery;
    g.sort_by_key(|x| !x.featured);
    Ok(ModDetails {
        title: p.title,
        summary: p.description,
        body: p.body,
        images: g.into_iter().map(|x| x.url).filter(|u| u.starts_with("https://")).take(8).collect(),
        downloads: p.downloads,
        categories: p.categories,
    })
}

#[derive(Deserialize, Clone)]
struct Dep {
    project_id: Option<String>,
    version_id: Option<String>,
    dependency_type: String,
}
#[derive(Deserialize, Clone)]
struct VFile {
    filename: String,
    url: String,
    size: u64,
    #[serde(default)]
    primary: bool,
    hashes: Hashes,
}
#[derive(Deserialize, Clone)]
struct Hashes {
    sha1: String,
}
#[derive(Deserialize, Clone)]
struct Version {
    project_id: String,
    files: Vec<VFile>,
    #[serde(default)]
    dependencies: Vec<Dep>,
}
#[derive(Deserialize)]
struct Project {
    title: String,
}

#[derive(Serialize, Clone, Debug)]
pub struct ResolvedMod {
    pub project_id: String,
    pub title: String,
    pub entry: ModEntry,
    /// true — добавлен автоматически как зависимость
    pub dep: bool,
    /// какой выбранный мод его потребовал (project_id)
    pub needed_by: Option<String>,
}

#[derive(Serialize, Debug, Default)]
pub struct Resolved {
    pub mods: Vec<ResolvedMod>,
    /// моды, для которых нет файла под эту версию и загрузчик
    pub missing: Vec<String>,
}

fn best_file(v: &Version) -> Option<&VFile> {
    v.files
        .iter()
        .find(|f| f.primary && f.filename.ends_with(".jar"))
        .or_else(|| v.files.iter().find(|f| f.filename.ends_with(".jar")))
}

/// Берёт выбранные моды и сам добавляет все обязательные зависимости (и их зависимости).
/// ids — без приставки (чистые id Modrinth).
pub async fn resolve(ids: &[String], mc: &str, loader: &str) -> Result<Resolved> {
    if !mc_ok(mc) || !loader_ok(loader) {
        bail!("Неверная версия или загрузчик");
    }
    let c = net::client();
    let mut seen: HashSet<String> = HashSet::new();
    let mut q: VecDeque<(String, bool, Option<String>)> = ids.iter().map(|i| (i.clone(), false, None)).collect();
    let mut out = Resolved::default();
    while let Some((id, is_dep, by)) = q.pop_front() {
        if id.is_empty() || id.len() > 40 || !id.chars().all(|ch| ch.is_ascii_alphanumeric()) {
            continue;
        }
        if !seen.insert(id.clone()) {
            continue;
        }
        let url = format!("{API}/project/{id}/version?game_versions=%5B%22{mc}%22%5D&loaders=%5B%22{loader}%22%5D");
        let versions: Vec<Version> = match net::get_json(&c, &url).await {
            Ok(v) => v,
            Err(_) => {
                out.missing.push(format!("mr:{id}|{id}"));
                continue;
            }
        };
        let Some(v) = versions.iter().find(|v| best_file(v).is_some()) else {
            let t = project_title(&c, &id).await;
            out.missing.push(format!("mr:{id}|{t}"));
            continue;
        };
        let f = best_file(v).unwrap().clone();
        for d in &v.dependencies {
            if d.dependency_type != "required" {
                continue;
            }
            let pid = match (&d.project_id, &d.version_id) {
                (Some(p), _) => Some(p.clone()),
                (None, Some(vid)) => net::get_json::<Version>(&c, &format!("{API}/version/{vid}")).await.ok().map(|x| x.project_id),
                _ => None,
            };
            if let Some(p) = pid {
                q.push_back((p, true, Some(id.clone())));
            }
        }
        let title = project_title(&c, &id).await;
        out.mods.push(ResolvedMod {
            project_id: format!("mr:{id}"),
            title: title.clone(),
            entry: ModEntry { name: title, file: f.filename, url: f.url, sha1: f.hashes.sha1, size: Some(f.size) },
            dep: is_dep,
            needed_by: by.map(|b| format!("mr:{b}")),
        });
    }
    Ok(out)
}

async fn project_title(c: &reqwest::Client, id: &str) -> String {
    net::get_json::<Project>(c, &format!("{API}/project/{id}")).await.map(|p| p.title).unwrap_or_else(|_| id.to_string())
}

// ---------- свои сборки ----------

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct CustomPack {
    pub name: String,
    pub minecraft: String,
    pub loader: String,
    pub mods: Vec<ModEntry>,
}

pub fn packs_dir() -> PathBuf {
    app_dir().join("packs")
}

pub fn safe_name(n: &str) -> String {
    let s: String = n
        .trim()
        .chars()
        .map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' || c == '_' { c } else { '_' })
        .take(40)
        .collect();
    s.trim().to_string()
}

pub fn pack_save(p: &CustomPack) -> Result<()> {
    let n = safe_name(&p.name);
    if n.is_empty() {
        bail!("Введите название сборки");
    }
    if !mc_ok(&p.minecraft) || !loader_ok(&p.loader) {
        bail!("Неверная версия или загрузчик");
    }
    std::fs::create_dir_all(packs_dir())?;
    std::fs::write(packs_dir().join(format!("{n}.json")), serde_json::to_vec_pretty(p)?)?;
    Ok(())
}

pub fn pack_list() -> Vec<CustomPack> {
    let mut v: Vec<CustomPack> = std::fs::read_dir(packs_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| std::fs::read(e.path()).ok())
        .filter_map(|d| serde_json::from_slice(&d).ok())
        .collect();
    v.sort_by(|a, b| a.name.cmp(&b.name));
    v
}

pub fn pack_delete(name: &str) -> Result<()> {
    let n = safe_name(name);
    if n.is_empty() {
        bail!("Неверное имя");
    }
    let _ = std::fs::remove_file(packs_dir().join(format!("{n}.json")));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_and_loaders() {
        assert_eq!(safe_name("  Моя/сборка:1 "), "Моя_сборка_1");
        assert!(loader_ok("neoforge") && !loader_ok("../x"));
        assert!(mc_ok("1.20.1") && !mc_ok("1.20/../"));
    }
}
