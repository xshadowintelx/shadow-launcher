//! Единый вход для поиска и подбора модов: Modrinth («mr:») и CurseForge («cf:»).

use crate::modrinth::{self, ModDetails, ModHit, Resolved};
use crate::curseforge;
use anyhow::{bail, Result};

pub async fn search(source: &str, query: &str, mc: &str, loader: &str, offset: u32) -> Result<Vec<ModHit>> {
    match source {
        "modrinth" => modrinth::search(query, mc, loader, offset).await,
        "curseforge" => curseforge::search(query, mc, loader, offset).await,
        _ => bail!("Неизвестный источник"),
    }
}

/// ids с приставками «mr:» / «cf:». Зависимости подбираются внутри своего источника.
pub async fn resolve(ids: &[String], mc: &str, loader: &str) -> Result<Resolved> {
    let (mut mr, mut cf) = (Vec::new(), Vec::new());
    for i in ids {
        if let Some(x) = i.strip_prefix("mr:") {
            mr.push(x.to_string());
        } else if let Some(x) = i.strip_prefix("cf:") {
            cf.push(x.to_string());
        }
    }
    let mut out = Resolved::default();
    let mut seen_files = std::collections::HashSet::new();
    let mut parts = Vec::new();
    if !mr.is_empty() {
        parts.push(modrinth::resolve(&mr, mc, loader).await?);
    }
    if !cf.is_empty() {
        parts.push(curseforge::resolve(&cf, mc, loader).await?);
    }
    for p in parts {
        out.missing.extend(p.missing);
        for m in p.mods {
            if seen_files.insert(m.entry.file.clone()) {
                out.mods.push(m);
            }
        }
    }
    Ok(out)
}

/// Описание и скриншоты мода по id с приставкой «mr:» / «cf:»
pub async fn details(id: &str) -> Result<ModDetails> {
    if let Some(x) = id.strip_prefix("mr:") {
        modrinth::details(x).await
    } else if let Some(x) = id.strip_prefix("cf:") {
        curseforge::details(x).await
    } else {
        bail!("Неизвестный источник")
    }
}
