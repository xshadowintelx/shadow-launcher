//! Поиск и подбор модов на CurseForge (нужен API-ключ с console.curseforge.com).
//! Ключ берётся: 1) вшит при сборке из секрета GitHub CURSEFORGE_API_KEY, 2) переменная окружения,
//! 3) файл %APPDATA%\ShadowLauncher\curseforge.key.

use crate::manifest::ModEntry;
use crate::modrinth::{ModHit, Resolved, ResolvedMod};
use crate::{app_dir, net};
use anyhow::{bail, Result};
use serde::Deserialize;
use std::collections::{HashSet, VecDeque};

const API: &str = "https://api.curseforge.com/v1";
const GAME_MINECRAFT: u32 = 432;
const CLASS_MODS: u32 = 6;

pub fn api_key() -> Option<String> {
    let embedded = option_env!("CURSEFORGE_API_KEY").unwrap_or("").trim().to_string();
    if !embedded.is_empty() {
        return Some(embedded);
    }
    if let Ok(k) = std::env::var("CURSEFORGE_API_KEY") {
        if !k.trim().is_empty() {
            return Some(k.trim().to_string());
        }
    }
    std::fs::read_to_string(app_dir().join("curseforge.key")).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

pub fn available() -> bool {
    api_key().is_some()
}

fn loader_id(l: &str) -> Option<u32> {
    match l {
        "forge" => Some(1),
        "fabric" => Some(4),
        "quilt" => Some(5),
        "neoforge" => Some(6),
        _ => None,
    }
}

fn client(key: &str) -> Result<reqwest::Client> {
    let mut h = reqwest::header::HeaderMap::new();
    h.insert("x-api-key", reqwest::header::HeaderValue::from_str(key)?);
    h.insert(reqwest::header::ACCEPT, "application/json".parse()?);
    Ok(reqwest::Client::builder().user_agent("ShadowLauncher/0.3").default_headers(h).timeout(std::time::Duration::from_secs(30)).build()?)
}

#[derive(Deserialize)]
struct Data<T> {
    data: T,
}
#[derive(Deserialize)]
struct CfMod {
    id: u64,
    name: String,
    summary: Option<String>,
    #[serde(rename = "downloadCount", default)]
    download_count: f64,
    logo: Option<Logo>,
    #[serde(default)]
    authors: Vec<Author>,
    slug: Option<String>,
    #[serde(default)]
    screenshots: Vec<Shot>,
    #[serde(default)]
    categories: Vec<CfCat>,
    #[serde(rename = "allowModDistribution")]
    allow_distribution: Option<bool>,
}
#[derive(Deserialize)]
struct Logo {
    #[serde(rename = "thumbnailUrl")]
    thumbnail_url: Option<String>,
}
#[derive(Deserialize)]
struct Shot {
    url: String,
}
#[derive(Deserialize)]
struct CfCat {
    name: String,
}
#[derive(Deserialize)]
struct Author {
    name: String,
}
#[derive(Deserialize)]
struct CfFile {
    id: u64,
    #[serde(rename = "fileName")]
    file_name: String,
    #[serde(rename = "downloadUrl")]
    download_url: Option<String>,
    #[serde(default)]
    hashes: Vec<CfHash>,
    #[serde(rename = "fileLength", default)]
    file_length: u64,
    #[serde(default)]
    dependencies: Vec<CfDep>,
    #[serde(rename = "releaseType", default)]
    release_type: u32,
    #[serde(rename = "fileDate", default)]
    file_date: String,
}
#[derive(Deserialize)]
struct CfHash {
    value: String,
    algo: u32,
}
#[derive(Deserialize)]
struct CfDep {
    #[serde(rename = "modId")]
    mod_id: u64,
    #[serde(rename = "relationType")]
    relation_type: u32,
}

/// HTML описания CurseForge -> простой текст с абзацами
pub fn html_to_text(h: &str) -> String {
    let mut out = String::new();
    let mut tag = String::new();
    let mut in_tag = false;
    for c in h.chars() {
        if in_tag {
            if c == '>' {
                in_tag = false;
                let t = tag.trim_start_matches('/').split_whitespace().next().unwrap_or("").to_ascii_lowercase();
                if matches!(t.as_str(), "p" | "br" | "div" | "li" | "h1" | "h2" | "h3" | "h4" | "tr") {
                    out.push('\n');
                }
                tag.clear();
            } else {
                tag.push(c);
            }
        } else if c == '<' {
            in_tag = true;
        } else {
            out.push(c);
        }
    }
    let out = out.replace("&nbsp;", " ").replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'");
    let mut res = String::new();
    let mut blank = 0;
    for l in out.lines() {
        let l = l.trim();
        if l.is_empty() {
            blank += 1;
            if blank > 1 {
                continue;
            }
        } else {
            blank = 0;
        }
        res.push_str(l);
        res.push('\n');
    }
    res.trim().to_string()
}

pub async fn details(id: &str) -> Result<crate::modrinth::ModDetails> {
    let Some(key) = api_key() else { bail!("Нет ключа CurseForge") };
    let id: u64 = id.parse().map_err(|_| anyhow::anyhow!("Неверный id мода"))?;
    let c = client(&key)?;
    let m: Data<CfMod> = c.get(format!("{API}/mods/{id}")).send().await?.error_for_status()?.json().await?;
    let m = m.data;
    let body = match c.get(format!("{API}/mods/{id}/description")).send().await {
        Ok(r) => r.json::<Data<String>>().await.map(|d| html_to_text(&d.data)).unwrap_or_default(),
        Err(_) => String::new(),
    };
    Ok(crate::modrinth::ModDetails {
        title: m.name,
        summary: m.summary.unwrap_or_default(),
        body,
        images: m.screenshots.into_iter().map(|s| s.url).filter(|u| u.starts_with("https://")).take(8).collect(),
        downloads: m.download_count as u64,
        categories: m.categories.into_iter().map(|c| c.name).collect(),
    })
}

pub async fn search(query: &str, mc: &str, loader: &str, offset: u32) -> Result<Vec<ModHit>> {
    let Some(key) = api_key() else { bail!("Нет ключа CurseForge") };
    let Some(lid) = loader_id(loader) else { bail!("Неверный загрузчик") };
    let r: Data<Vec<CfMod>> = client(&key)?
        .get(format!("{API}/mods/search"))
        .query(&[
            ("gameId", GAME_MINECRAFT.to_string()),
            ("classId", CLASS_MODS.to_string()),
            ("gameVersion", mc.to_string()),
            ("modLoaderType", lid.to_string()),
            ("searchFilter", query.trim().to_string()),
            ("sortField", "2".into()), // популярность
            ("sortOrder", "desc".into()),
            ("pageSize", "30".into()),
            ("index", offset.to_string()),
        ])
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    Ok(r.data
        .into_iter()
        .map(|m| ModHit {
            project_id: format!("cf:{}", m.id),
            slug: m.slug.unwrap_or_default(),
            title: m.name,
            description: m.summary.unwrap_or_default(),
            downloads: m.download_count as u64,
            icon_url: m.logo.and_then(|l| l.thumbnail_url),
            author: m.authors.first().map(|a| a.name.clone()).unwrap_or_default(),
        })
        .collect())
}

/// Самый свежий релизный файл под версию и загрузчик
fn best<'a>(files: &'a [CfFile]) -> Option<&'a CfFile> {
    let mut v: Vec<&CfFile> = files.iter().filter(|f| f.file_name.ends_with(".jar")).collect();
    v.sort_by(|a, b| b.file_date.cmp(&a.file_date));
    v.iter().find(|f| f.release_type == 1).or_else(|| v.first()).copied()
}

/// Ссылка на файл. У некоторых модов API не отдаёт её, хотя скачивание разрешено — тогда строим по шаблону CDN.
fn file_url(f: &CfFile) -> String {
    f.download_url.clone().unwrap_or_else(|| {
        format!("https://edge.forgecdn.net/files/{}/{}/{}", f.id / 1000, f.id % 1000, f.file_name)
    })
}

/// ids — числовые id CurseForge (без приставки).
pub async fn resolve(ids: &[String], mc: &str, loader: &str) -> Result<Resolved> {
    let Some(key) = api_key() else { bail!("Нет ключа CurseForge") };
    let Some(lid) = loader_id(loader) else { bail!("Неверный загрузчик") };
    let c = client(&key)?;
    let mut seen: HashSet<u64> = HashSet::new();
    let mut q: VecDeque<(u64, bool, Option<u64>)> = ids.iter().filter_map(|i| i.parse().ok()).map(|i| (i, false, None)).collect();
    let mut out = Resolved::default();
    while let Some((id, is_dep, by)) = q.pop_front() {
        if !seen.insert(id) {
            continue;
        }
        let info: Data<CfMod> = match net::get_json(&c, &format!("{API}/mods/{id}")).await {
            Ok(i) => i,
            Err(_) => {
                out.missing.push(format!("cf:{id}|{id}"));
                continue;
            }
        };
        let title = info.data.name.clone();
        if info.data.allow_distribution == Some(false) {
            out.missing.push(format!("cf:{id}|{title} — автор запретил скачивание сторонними программами"));
            continue;
        }
        let files: Result<Data<Vec<CfFile>>> =
            net::get_json(&c, &format!("{API}/mods/{id}/files?gameVersion={mc}&modLoaderType={lid}&pageSize=50")).await;
        let Some(f) = files.as_ref().ok().and_then(|f| best(&f.data)) else {
            out.missing.push(format!("cf:{id}|{title}"));
            continue;
        };
        for d in &f.dependencies {
            if d.relation_type == 3 {
                q.push_back((d.mod_id, true, Some(id)));
            }
        }
        out.mods.push(ResolvedMod {
            project_id: format!("cf:{id}"),
            title: title.clone(),
            entry: ModEntry {
                name: title,
                file: f.file_name.clone(),
                url: file_url(f),
                sha1: f.hashes.iter().find(|h| h.algo == 1).map(|h| h.value.clone()).unwrap_or_default(),
                size: if f.file_length > 0 { Some(f.file_length) } else { None },
            },
            dep: is_dep,
            needed_by: by.map(|b| format!("cf:{b}")),
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(id: u64, name: &str, rt: u32, date: &str, url: Option<&str>) -> CfFile {
        CfFile { id, file_name: name.into(), download_url: url.map(String::from), hashes: vec![], file_length: 1, dependencies: vec![], release_type: rt, file_date: date.into() }
    }

    #[test]
    fn picks_newest_release() {
        let v = vec![file(1, "a.jar", 1, "2024-01-01", None), file(2, "b.jar", 2, "2025-01-01", None), file(3, "c.jar", 1, "2024-06-01", None)];
        assert_eq!(best(&v).unwrap().file_name, "c.jar");
    }

    #[test]
    fn cdn_fallback() {
        assert_eq!(file_url(&file(4567890, "x.jar", 1, "", None)), "https://edge.forgecdn.net/files/4567/890/x.jar");
        assert_eq!(file_url(&file(1, "x.jar", 1, "", Some("https://z/x.jar"))), "https://z/x.jar");
    }
}

#[cfg(test)]
mod html_tests {
    #[test]
    fn strips_html() {
        let t = super::html_to_text("<h2>Title</h2><p>Hello &amp; <b>world</b></p><ul><li>a</li><li>b</li></ul><img src=x>");
        assert_eq!(t, "Title\n\nHello & world\n\na\n\nb");
    }
}
