//! Локальные скины. В игре их показывает мод CustomSkinLoader:
//!  • свой скин лежит в `CustomSkinLoader/LocalSkin/skins/<ник>.png` — игрок видит его у себя;
//!  • скины друзей мод берёт по нику с GitHub (`skins/<ник>.png` в репозитории сборки),
//!    поэтому все, у кого стоит лаунчер, видят скины друг друга без лицензии;
//!  • если задан сервер скинов (skin_server), лаунчер сам загружает туда скин игрока,
//!    а мод берёт скины друзей оттуда — вручную ничего отправлять не нужно.

use crate::{app_dir, game_dir, Settings};
use anyhow::{bail, Context, Result};
use base64::Engine;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SkinInfo {
    pub id: String,
    pub name: String,
}

pub fn skins_dir() -> PathBuf {
    app_dir().join("skins")
}

/// Сюда кладётся копия выбранного скина под именем <ник>.png — её можно отправить владельцу сборки
pub fn share_dir() -> PathBuf {
    skins_dir().join("share")
}

fn index_path() -> PathBuf {
    skins_dir().join("index.json")
}

pub fn list() -> Vec<SkinInfo> {
    std::fs::read(index_path()).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default()
}

fn save_index(v: &[SkinInfo]) -> Result<()> {
    std::fs::create_dir_all(skins_dir())?;
    std::fs::write(index_path(), serde_json::to_vec_pretty(v)?)?;
    Ok(())
}

/// Проверяет, что это PNG 64×64 или 64×32 (формат скинов Minecraft)
pub fn validate_png(b: &[u8]) -> Result<()> {
    if b.len() < 33 || b.len() > 2_000_000 {
        bail!("Файл слишком маленький или слишком большой для скина.");
    }
    if &b[..8] != b"\x89PNG\r\n\x1a\n" || &b[12..16] != b"IHDR" {
        bail!("Это не PNG-картинка.");
    }
    let w = u32::from_be_bytes([b[16], b[17], b[18], b[19]]);
    let h = u32::from_be_bytes([b[20], b[21], b[22], b[23]]);
    if w != 64 || (h != 64 && h != 32) {
        bail!("Скин должен быть размером 64×64 (или старый формат 64×32), а у файла {w}×{h}.");
    }
    Ok(())
}

fn safe_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 40 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

pub fn add(name: &str, png: &[u8]) -> Result<SkinInfo> {
    validate_png(png)?;
    let mut v = list();
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    let id = format!("s{stamp:x}");
    let name: String = name.trim().chars().take(24).collect();
    let name = if name.is_empty() { format!("Скин {}", v.len() + 1) } else { name };
    std::fs::create_dir_all(skins_dir())?;
    std::fs::write(skins_dir().join(format!("{id}.png")), png)?;
    let info = SkinInfo { id, name };
    v.push(info.clone());
    save_index(&v)?;
    Ok(info)
}

pub fn delete(id: &str) -> Result<()> {
    if !safe_id(id) {
        bail!("Неверный id скина");
    }
    let mut v = list();
    v.retain(|s| s.id != id);
    save_index(&v)?;
    let _ = std::fs::remove_file(skins_dir().join(format!("{id}.png")));
    Ok(())
}

pub fn read_b64(id: &str) -> Result<String> {
    if !safe_id(id) {
        bail!("Неверный id скина");
    }
    let d = std::fs::read(skins_dir().join(format!("{id}.png"))).context("скин не найден")?;
    Ok(base64::engine::general_purpose::STANDARD.encode(d))
}

pub fn add_b64(name: &str, b64: &str) -> Result<SkinInfo> {
    let data = base64::engine::general_purpose::STANDARD.decode(b64.trim()).context("не удалось прочитать файл")?;
    add(name, &data)
}

/// Конфиг CustomSkinLoader: сначала локальный скин, затем скины друзей с GitHub, затем Mojang
fn csl_config(friends_base: &str) -> serde_json::Value {
    let mut list = vec![serde_json::json!({
        "name": "LocalSkin", "type": "Legacy", "checkPNG": false,
        "skin": "LocalSkin/skins/{USERNAME}.png", "model": "auto",
        "cape": "LocalSkin/capes/{USERNAME}.png", "elytra": "LocalSkin/elytras/{USERNAME}.png"
    })];
    if friends_base.starts_with("https://") {
        list.push(serde_json::json!({
            "name": "FriendsSkins", "type": "Legacy", "checkPNG": true,
            "skin": format!("{}/{{USERNAME}}.png", friends_base.trim_end_matches('/')), "model": "auto"
        }));
    }
    list.push(serde_json::json!({"name": "Mojang", "type": "MojangAPI"}));
    serde_json::json!({
        "enable": true,
        "loadlist": list,
        "enableDynamicSkull": true,
        "enableTransparentSkin": true,
        "forceLoadAllTextures": false,
        "enableCape": true,
        "cacheExpiry": 30,
        "forceUpdateSkull": false,
        "enableLocalProfileCache": false,
        "enableCacheAutoClean": false,
        "ignoreHttpsCertificate": false
    })
}

/// Перед запуском: пишет конфиг мода и кладёт выбранный скин под ник игрока
pub fn apply(s: &Settings, friends_base: &str) -> Result<()> {
    let root = game_dir().join("CustomSkinLoader");
    let local = root.join("LocalSkin").join("skins");
    std::fs::create_dir_all(&local)?;
    std::fs::write(root.join("CustomSkinLoader.json"), serde_json::to_vec_pretty(&csl_config(friends_base))?)?;

    let target = local.join(format!("{}.png", s.nickname));
    let share = share_dir().join(format!("{}.png", s.nickname));
    if safe_id(&s.skin) {
        let src = skins_dir().join(format!("{}.png", s.skin));
        if src.exists() {
            std::fs::copy(&src, &target)?;
            std::fs::create_dir_all(share_dir())?;
            std::fs::copy(&src, &share)?;
            return Ok(());
        }
    }
    // скин не выбран — убираем свой локальный файл, чтобы сработали скин с GitHub или Mojang
    let _ = std::fs::remove_file(&target);
    let _ = std::fs::remove_file(&share);
    Ok(())
}

/// Адрес для PUT/GET скина на сервере: https://хост/skins/<ник>.png
fn server_url(server: &str, nick: &str) -> Result<String> {
    let base = server.trim().trim_end_matches('/');
    if !base.starts_with("http") || nick.is_empty() || !nick.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        bail!("Неверный адрес сервера скинов или ник");
    }
    Ok(format!("{base}/skins/{nick}.png"))
}

/// База для CustomSkinLoader: «https://хост/skins/»
pub fn server_base(server: &str) -> String {
    let b = server.trim().trim_end_matches('/');
    if b.starts_with("http") { format!("{b}/skins/") } else { String::new() }
}

/// Загружает выбранный скин на сервер скинов. Без выбранного скина — удаляет с сервера.
pub async fn sync_server(s: &Settings, server: &str) -> Result<()> {
    if server.trim().is_empty() {
        return Ok(());
    }
    let url = server_url(server, &s.nickname)?;
    let c = crate::net::client();
    let resp = if safe_id(&s.skin) && skins_dir().join(format!("{}.png", s.skin)).exists() {
        let png = std::fs::read(skins_dir().join(format!("{}.png", s.skin)))?;
        validate_png(&png)?;
        c.put(&url).header("X-Token", &s.skin_token).header("Content-Type", "image/png").body(png).send().await
    } else {
        c.delete(&url).header("X-Token", &s.skin_token).send().await
    }
    .context("сервер скинов не отвечает")?;
    let st = resp.status();
    if st == reqwest::StatusCode::FORBIDDEN {
        bail!("Ник «{}» уже занят на сервере скинов другим игроком", s.nickname);
    }
    if !st.is_success() && st != reqwest::StatusCode::NOT_FOUND {
        bail!("Сервер скинов вернул ошибку {st}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        b.extend_from_slice(&w.to_be_bytes());
        b.extend_from_slice(&h.to_be_bytes());
        b.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
        b
    }
    #[test]
    fn validates_size() {
        assert!(validate_png(&png(64, 64)).is_ok());
        assert!(validate_png(&png(64, 32)).is_ok());
        assert!(validate_png(&png(128, 128)).is_err());
        assert!(validate_png(b"not a png at all, definitely not a png file!!").is_err());
    }
    #[test]
    fn config_has_friends() {
        let c = csl_config("https://x.y/skins/");
        assert_eq!(c["loadlist"].as_array().unwrap().len(), 3);
        assert_eq!(csl_config("")["loadlist"].as_array().unwrap().len(), 2);
    }
    #[test]
    fn server_urls() {
        assert_eq!(server_url("https://s.example/", "Steve_1").unwrap(), "https://s.example/skins/Steve_1.png");
        assert!(server_url("https://s.example", "../x").is_err());
        assert_eq!(server_base("https://s.example/"), "https://s.example/skins/");
        assert_eq!(server_base(""), "");
    }
    #[test]
    fn token_is_random() {
        let (a, b) = (crate::new_token(), crate::new_token());
        assert_eq!(a.len(), 32);
        assert_ne!(a, b);
    }
    #[test]
    fn ids() {
        assert!(safe_id("s1a2b"));
        assert!(!safe_id("../x"));
    }
}
