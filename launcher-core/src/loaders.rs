//! Установка загрузчиков модов для любой версии Minecraft: Forge, NeoForge, Fabric.

use crate::{forge, net, report, vanilla, Reporter};
use anyhow::{anyhow, bail, Result};
use std::collections::HashMap;
use std::path::Path;

/// Поддерживаем Minecraft 1.17 и новее (там библиотеки LWJGL устроены одинаково).
pub fn mc_supported(mc: &str) -> bool {
    let mut it = mc.split('.');
    it.next() == Some("1") && it.next().and_then(|m| m.parse::<u32>().ok()).map_or(false, |m| m >= 17)
}

/// "1.21.1" -> "21.1.", "1.21" -> "21.0.", "1.20.4" -> "20.4." (так начинаются версии NeoForge)
pub fn neoforge_prefix(mc: &str) -> Option<String> {
    let p: Vec<&str> = mc.split('.').collect();
    if p.len() < 2 || p[0] != "1" {
        return None;
    }
    let minor: u32 = p[1].parse().ok()?;
    let patch: u32 = p.get(2).and_then(|x| x.parse().ok()).unwrap_or(0);
    // для 1.20.1 NeoForge выпускался под другим названием — не поддерживаем
    if minor < 20 || (minor == 20 && patch < 2) {
        return None;
    }
    Some(format!("{minor}.{patch}."))
}

/// Достаёт все <version>…</version> из maven-metadata.xml
pub fn parse_maven_versions(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(i) = rest.find("<version>") {
        rest = &rest[i + 9..];
        if let Some(j) = rest.find("</version>") {
            out.push(rest[..j].trim().to_string());
            rest = &rest[j..];
        } else {
            break;
        }
    }
    out
}

pub fn pick_neoforge(versions: &[String], prefix: &str) -> Option<String> {
    let all: Vec<&String> = versions.iter().filter(|v| v.starts_with(prefix)).collect();
    all.iter()
        .rev()
        .find(|v| !v.contains("beta") && !v.contains("alpha"))
        .or_else(|| all.last())
        .map(|v| (*v).clone())
}

async fn get_text(c: &reqwest::Client, url: &str) -> Result<String> {
    Ok(c.get(url).send().await?.error_for_status()?.text().await?)
}

/// Какая Java нужна для версии Minecraft (1.20.5 и новее — Java 21, остальные — 17)
pub fn java_for_mc(mc: &str) -> u32 {
    let p: Vec<&str> = mc.split('.').collect();
    let minor: u32 = p.get(1).and_then(|x| x.parse().ok()).unwrap_or(0);
    let patch: u32 = p.get(2).and_then(|x| x.parse().ok()).unwrap_or(0);
    if minor >= 21 || (minor == 20 && patch >= 5) { 21 } else { 17 }
}

/// Находит версию Forge/NeoForge для Minecraft: рекомендованную (Forge) или последнюю стабильную (NeoForge).
pub async fn resolve_version(c: &reqwest::Client, mc: &str, loader: &str) -> Result<String> {
    match loader {
        "forge" => {
            let promos: serde_json::Value =
                net::get_json(c, "https://files.minecraftforge.net/net/minecraftforge/forge/promotions_slim.json").await?;
            let p = promos.get("promos").and_then(|p| p.as_object());
            Ok(p
                .and_then(|p| p.get(&format!("{mc}-recommended")).or_else(|| p.get(&format!("{mc}-latest"))))
                .and_then(|v| v.as_str())
                .ok_or_else(|| anyhow!("Для Minecraft {mc} нет Forge"))?
                .to_string())
        }
        "neoforge" => {
            let prefix = neoforge_prefix(mc).ok_or_else(|| anyhow!("NeoForge поддерживается для Minecraft 1.20.2 и новее"))?;
            let xml = get_text(c, "https://maven.neoforged.net/releases/net/neoforged/neoforge/maven-metadata.xml").await?;
            pick_neoforge(&parse_maven_versions(&xml), &prefix).ok_or_else(|| anyhow!("Для Minecraft {mc} нет NeoForge"))
        }
        _ => bail!("Версию загрузчика {loader} подбирать не нужно"),
    }
}

/// Устанавливает загрузчик и возвращает id версии (папка в versions/), которую надо запускать.
/// `version` — точная версия Forge/NeoForge; None или пусто — подобрать последнюю стабильную.
pub async fn ensure_loader(
    c: &reqwest::Client,
    java: &Path,
    root: &Path,
    mc: &str,
    loader: &str,
    version: Option<&str>,
    rep: &Reporter,
) -> Result<String> {
    let pinned = version.filter(|v| !v.is_empty());
    match loader {
        "forge" => {
            report(rep, "forge", "Ищу подходящую версию Forge…", 0, 0);
            let v = match pinned {
                Some(v) => v.to_string(),
                None => resolve_version(c, mc, "forge").await?,
            };
            forge::ensure_forge(c, java, root, mc, &v, rep).await
        }
        "neoforge" => {
            report(rep, "forge", "Ищу подходящую версию NeoForge…", 0, 0);
            let v = match pinned {
                Some(v) => v.to_string(),
                None => resolve_version(c, mc, "neoforge").await?,
            };
            let url = format!("https://maven.neoforged.net/releases/net/neoforged/neoforge/{v}/neoforge-{v}-installer.jar");
            forge::run_installer(c, java, root, &url, &format!("neoforge-{v}-installer.jar"), &format!("neoforge-{v}"), "NeoForge", rep).await
        }
        "fabric" => {
            report(rep, "forge", "Ставлю Fabric…", 0, 0);
            let list: Vec<HashMap<String, serde_json::Value>> =
                net::get_json(c, &format!("https://meta.fabricmc.net/v2/versions/loader/{mc}")).await?;
            let lv = list
                .iter()
                .filter_map(|e| e.get("loader"))
                .find(|l| l.get("stable").and_then(|s| s.as_bool()).unwrap_or(false))
                .or_else(|| list.first().and_then(|e| e.get("loader")))
                .and_then(|l| l.get("version"))
                .and_then(|v| v.as_str())
                .ok_or_else(|| anyhow!("Для Minecraft {mc} нет Fabric"))?
                .to_string();
            let url = format!("https://meta.fabricmc.net/v2/versions/loader/{mc}/{lv}/profile/json");
            let text = get_text(c, &url).await?;
            let json: serde_json::Value = serde_json::from_str(&text)?;
            let id = json.get("id").and_then(|i| i.as_str()).ok_or_else(|| anyhow!("Fabric вернул странный ответ"))?.to_string();
            let dir = root.join("versions").join(&id);
            tokio::fs::create_dir_all(&dir).await?;
            tokio::fs::write(dir.join(format!("{id}.json")), text).await?;
            Ok(id)
        }
        _ => bail!("Неизвестный загрузчик: {loader}"),
    }
}

/// Нужная версия Java из описания Minecraft
pub fn needed_java(vj: &vanilla::VersionJson) -> u32 {
    crate::java::java_major(vj.java_version.as_ref().map(|j| j.major_version))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert!(mc_supported("1.21.1") && mc_supported("1.17.1") && !mc_supported("1.16.5") && !mc_supported("1.12.2"));
        assert_eq!(neoforge_prefix("1.21.1").as_deref(), Some("21.1."));
        assert_eq!(neoforge_prefix("1.21").as_deref(), Some("21.0."));
        assert_eq!(neoforge_prefix("1.20.4").as_deref(), Some("20.4."));
        assert_eq!(neoforge_prefix("1.20.1"), None);
    }

    #[test]
    fn java_versions() {
        assert_eq!(java_for_mc("1.20.1"), 17);
        assert_eq!(java_for_mc("1.20.4"), 17);
        assert_eq!(java_for_mc("1.20.5"), 21);
        assert_eq!(java_for_mc("1.21.1"), 21);
    }

    #[test]
    fn neoforge_pick() {
        let xml = "<versions><version>21.1.5</version><version>21.1.77</version><version>21.1.80-beta</version><version>21.10.1</version></versions>";
        let v = parse_maven_versions(xml);
        assert_eq!(v.len(), 4);
        assert_eq!(pick_neoforge(&v, "21.1.").as_deref(), Some("21.1.77")); // не beta и не 21.10
        assert_eq!(pick_neoforge(&v, "20.4."), None);
    }
}
