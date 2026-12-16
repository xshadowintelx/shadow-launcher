//! Модели version.json из Mojang, правила, установка ванильного Minecraft.

use crate::net::{self, Item};
use crate::{Reporter, report};
use anyhow::{anyhow, Context, Result};
use serde::Deserialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const VERSION_MANIFEST: &str = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";

#[derive(Deserialize)]
struct VersionManifest {
    versions: Vec<VmEntry>,
}
#[derive(Deserialize)]
struct VmEntry {
    id: String,
    url: String,
    #[serde(rename = "type", default)]
    kind: String,
}

/// Список релизных версий Minecraft (новые сверху), от 1.17 и новее.
pub async fn release_versions() -> Result<Vec<String>> {
    let vm: VersionManifest = net::get_json(&net::client(), VERSION_MANIFEST).await?;
    Ok(vm
        .versions
        .into_iter()
        .filter(|v| v.kind == "release" && crate::loaders::mc_supported(&v.id))
        .map(|v| v.id)
        .collect())
}

#[derive(Deserialize, Clone, Debug, Default)]
pub struct VersionJson {
    pub id: String,
    #[serde(rename = "inheritsFrom")]
    pub inherits_from: Option<String>,
    #[serde(rename = "mainClass")]
    pub main_class: Option<String>,
    #[serde(default)]
    pub arguments: Arguments,
    #[serde(default)]
    pub libraries: Vec<Library>,
    #[serde(rename = "assetIndex")]
    pub asset_index: Option<AssetIndexRef>,
    pub assets: Option<String>,
    pub downloads: Option<VDownloads>,
    #[serde(rename = "javaVersion")]
    pub java_version: Option<JavaVer>,
}

#[derive(Deserialize, Clone, Debug)]
pub struct JavaVer {
    #[serde(rename = "majorVersion")]
    pub major_version: u32,
}

#[derive(Deserialize, Clone, Debug, Default)]
pub struct Arguments {
    #[serde(default)]
    pub game: Vec<Arg>,
    #[serde(default)]
    pub jvm: Vec<Arg>,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(untagged)]
pub enum Arg {
    Plain(String),
    Ruled {
        #[serde(default)]
        rules: Vec<Rule>,
        value: ArgValue,
    },
}

#[derive(Deserialize, Clone, Debug)]
#[serde(untagged)]
pub enum ArgValue {
    One(String),
    Many(Vec<String>),
}

#[derive(Deserialize, Clone, Debug)]
pub struct Rule {
    pub action: String,
    pub os: Option<OsRule>,
    pub features: Option<serde_json::Value>,
}

#[derive(Deserialize, Clone, Debug)]
pub struct OsRule {
    pub name: Option<String>,
    pub arch: Option<String>,
}

#[derive(Deserialize, Clone, Debug)]
pub struct Library {
    pub name: String,
    pub downloads: Option<LibDownloads>,
    #[serde(default)]
    pub rules: Vec<Rule>,
    /// Адрес maven-репозитория (так описаны библиотеки Fabric: без блока downloads)
    pub url: Option<String>,
    pub sha1: Option<String>,
    pub size: Option<u64>,
}

#[derive(Deserialize, Clone, Debug)]
pub struct LibDownloads {
    pub artifact: Option<Artifact>,
}

#[derive(Deserialize, Clone, Debug)]
pub struct Artifact {
    pub path: Option<String>,
    #[serde(default)]
    pub url: String,
    pub sha1: Option<String>,
    pub size: Option<u64>,
}

#[derive(Deserialize, Clone, Debug)]
pub struct AssetIndexRef {
    pub id: String,
    pub url: String,
    pub sha1: Option<String>,
    pub size: Option<u64>,
}

#[derive(Deserialize, Clone, Debug)]
pub struct VDownloads {
    pub client: Option<Artifact>,
}

#[derive(Deserialize)]
struct AssetIndex {
    objects: HashMap<String, AssetObject>,
}
#[derive(Deserialize)]
struct AssetObject {
    hash: String,
    size: u64,
}

// ---------- правила (только Windows x64, без демо-режима и пр.) ----------

fn rule_matches(r: &Rule) -> bool {
    if r.features.is_some() {
        return false; // все «features» у нас выключены
    }
    if let Some(os) = &r.os {
        if let Some(n) = &os.name {
            if n != "windows" {
                return false;
            }
        }
        if let Some(a) = &os.arch {
            if a == "x86" || a == "arm64" {
                return false;
            }
        }
    }
    true
}

pub fn rules_allow(rules: &[Rule]) -> bool {
    if rules.is_empty() {
        return true;
    }
    let mut allowed = false;
    for r in rules {
        if rule_matches(r) {
            allowed = r.action == "allow";
        }
    }
    allowed
}

pub fn lib_path(lib: &Library) -> String {
    if let Some(a) = lib.downloads.as_ref().and_then(|d| d.artifact.as_ref()) {
        if let Some(p) = &a.path {
            return p.clone();
        }
    }
    // maven-имя group:artifact:version[:classifier] -> путь
    let parts: Vec<&str> = lib.name.split(':').collect();
    if parts.len() < 3 {
        return lib.name.clone();
    }
    let (g, a, v) = (parts[0].replace('.', "/"), parts[1], parts[2]);
    let cls = parts.get(3).map(|c| format!("-{c}")).unwrap_or_default();
    format!("{g}/{a}/{v}/{a}-{v}{cls}.jar")
}

/// Ключ для замены библиотек: group:artifact[:classifier] (без версии)
fn lib_key(name: &str) -> String {
    let p: Vec<&str> = name.split(':').collect();
    match p.len() {
        0..=2 => name.to_string(),
        3 => format!("{}:{}", p[0], p[1]),
        _ => format!("{}:{}:{}", p[0], p[1], p[3]),
    }
}

/// Склеить родительский (ванильный) и дочерний (Forge) version.json.
pub fn merge(parent: VersionJson, child: VersionJson) -> VersionJson {
    let mut libs: Vec<Library> = Vec::new();
    let mut idx: HashMap<String, usize> = HashMap::new();
    for l in parent.libraries.into_iter().chain(child.libraries.into_iter()) {
        let k = lib_key(&l.name);
        if let Some(&i) = idx.get(&k) {
            libs[i] = l; // версия Forge заменяет ванильную
        } else {
            idx.insert(k, libs.len());
            libs.push(l);
        }
    }
    let mut game = parent.arguments.game;
    game.extend(child.arguments.game);
    let mut jvm = parent.arguments.jvm;
    jvm.extend(child.arguments.jvm);
    VersionJson {
        id: child.id,
        inherits_from: child.inherits_from,
        main_class: child.main_class.or(parent.main_class),
        arguments: Arguments { game, jvm },
        libraries: libs,
        asset_index: child.asset_index.or(parent.asset_index),
        assets: child.assets.or(parent.assets),
        downloads: child.downloads.or(parent.downloads),
        java_version: child.java_version.or(parent.java_version),
    }
}

pub fn read_version_json(root: &Path, id: &str) -> Result<VersionJson> {
    let p = root.join("versions").join(id).join(format!("{id}.json"));
    let data = std::fs::read(&p).with_context(|| format!("нет файла {}", p.display()))?;
    serde_json::from_slice(&data).with_context(|| format!("повреждён {}", p.display()))
}

// ---------- установка ----------

pub fn client_jar(root: &Path, mc: &str) -> PathBuf {
    root.join("versions").join(mc).join(format!("{mc}.jar"))
}

/// Скачать клиент, библиотеки и ресурсы ванильного Minecraft.
pub async fn install_vanilla(
    c: &reqwest::Client,
    root: &Path,
    mc: &str,
    strict: bool,
    rep: &Reporter,
) -> Result<VersionJson> {
    let json_path = root.join("versions").join(mc).join(format!("{mc}.json"));
    if !json_path.exists() {
        report(rep, "minecraft", "Получаю список версий Minecraft…", 0, 0);
        let vm: VersionManifest = net::get_json(c, VERSION_MANIFEST).await?;
        let e = vm
            .versions
            .iter()
            .find(|v| v.id == mc)
            .ok_or_else(|| anyhow!("версия Minecraft {mc} не найдена у Mojang"))?;
        net::download(c, &e.url, &json_path, None).await?;
    }
    let vj = read_version_json(root, mc)?;

    // клиентский jar
    let client = vj
        .downloads
        .as_ref()
        .and_then(|d| d.client.clone())
        .ok_or_else(|| anyhow!("в version.json нет ссылки на client.jar"))?;
    report(rep, "minecraft", "Скачиваю клиент Minecraft…", 0, 0);
    let jar = client_jar(root, mc);
    if !net::file_ok(&jar, client.sha1.as_deref(), client.size, strict).await {
        net::download(c, &client.url, &jar, client.sha1.as_deref()).await?;
    }

    install_libraries(c, root, &vj, strict, rep).await?;
    install_assets(c, root, &vj, strict, rep).await?;
    Ok(vj)
}

pub async fn install_libraries(
    c: &reqwest::Client,
    root: &Path,
    vj: &VersionJson,
    strict: bool,
    rep: &Reporter,
) -> Result<()> {
    let mut items = Vec::new();
    for l in &vj.libraries {
        if !rules_allow(&l.rules) {
            continue;
        }
        if let Some(a) = l.downloads.as_ref().and_then(|d| d.artifact.as_ref()) {
            if a.url.is_empty() {
                continue; // такие файлы создаёт установщик Forge
            }
            items.push(Item {
                url: a.url.clone(),
                dest: root.join("libraries").join(lib_path(l)),
                sha1: a.sha1.clone(),
                size: a.size,
            });
        } else if let Some(base) = &l.url {
            // библиотека Fabric: ссылка = адрес репозитория + путь из maven-имени
            let p = lib_path(l);
            items.push(Item {
                url: format!("{}/{}", base.trim_end_matches('/'), p),
                dest: root.join("libraries").join(&p),
                sha1: l.sha1.clone(),
                size: l.size,
            });
        }
    }
    net::download_many(c, items, strict, 8, |d, t| {
        report(rep, "libraries", "Скачиваю библиотеки…", d, t)
    })
    .await
}

async fn install_assets(
    c: &reqwest::Client,
    root: &Path,
    vj: &VersionJson,
    strict: bool,
    rep: &Reporter,
) -> Result<()> {
    let ai = vj
        .asset_index
        .as_ref()
        .ok_or_else(|| anyhow!("в version.json нет assetIndex"))?;
    let idx_path = root.join("assets").join("indexes").join(format!("{}.json", ai.id));
    if !net::file_ok(&idx_path, ai.sha1.as_deref(), ai.size, strict).await {
        net::download(c, &ai.url, &idx_path, ai.sha1.as_deref()).await?;
    }
    let idx: AssetIndex = serde_json::from_slice(&tokio::fs::read(&idx_path).await?)?;
    let mut seen = std::collections::HashSet::new();
    let mut items = Vec::new();
    for o in idx.objects.values() {
        if !seen.insert(o.hash.clone()) {
            continue;
        }
        let h2 = &o.hash[..2];
        items.push(Item {
            url: format!("https://resources.download.minecraft.net/{h2}/{}", o.hash),
            dest: root.join("assets").join("objects").join(h2).join(&o.hash),
            sha1: Some(o.hash.clone()),
            size: Some(o.size),
        });
    }
    net::download_many(c, items, strict, 24, |d, t| {
        report(rep, "assets", "Скачиваю звуки и текстуры…", d, t)
    })
    .await
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fabric_profile_libs_and_merge() {
        let parent: VersionJson = serde_json::from_str(
            r#"{"id":"1.21.1","mainClass":"net.minecraft.client.main.Main","javaVersion":{"majorVersion":21},
            "assetIndex":{"id":"17","url":"u"},"libraries":[{"name":"org.ow2.asm:asm:9.3","downloads":{"artifact":{"path":"org/ow2/asm/asm/9.3/asm-9.3.jar","url":"x","sha1":"a","size":1}}}]}"#,
        )
        .unwrap();
        let child: VersionJson = serde_json::from_str(
            r#"{"id":"fabric-loader-0.16.9-1.21.1","inheritsFrom":"1.21.1","mainClass":"net.fabricmc.loader.impl.launch.knot.KnotClient",
            "arguments":{"game":[],"jvm":["-DFabricMcEmu= net.minecraft.client.main.Main "]},
            "libraries":[{"name":"net.fabricmc:fabric-loader:0.16.9","url":"https://maven.fabricmc.net/"},
                         {"name":"org.ow2.asm:asm:9.7.1","url":"https://maven.fabricmc.net/"}]}"#,
        )
        .unwrap();
        let m = merge(parent, child);
        assert_eq!(m.main_class.as_deref(), Some("net.fabricmc.loader.impl.launch.knot.KnotClient"));
        assert_eq!(m.java_version.unwrap().major_version, 21);
        // более новая asm из Fabric заменила ванильную
        let asm: Vec<_> = m.libraries.iter().filter(|l| l.name.contains("asm")).collect();
        assert_eq!(asm.len(), 1);
        assert_eq!(asm[0].name, "org.ow2.asm:asm:9.7.1");
        let fl = m.libraries.iter().find(|l| l.name.contains("fabric-loader")).unwrap();
        assert_eq!(lib_path(fl), "net/fabricmc/fabric-loader/0.16.9/fabric-loader-0.16.9.jar");
    }
}
