//! Маленький HTTP-сервер скинов (то же самое, что skinserver/server.py, но без Python и Docker).
//! Встроен в shadow-server.exe: запускается вместе с сервером Minecraft.
//!
//!   PUT    /skins/<ник>.png  — загрузить скин (заголовок X-Token — секрет игрока)
//!   GET    /skins/<ник>.png  — получить скин (его запрашивает мод CustomSkinLoader)
//!   DELETE /skins/<ник>.png  — убрать скин (нужен тот же X-Token)
//!   GET    /health           — «ok»
//!
//! Ник закрепляется за тем, кто первым загрузил под ним скин: сервер запоминает хеш его секрета.

use anyhow::Result;
use sha1::{Digest, Sha1};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Mutex;

const MAX_BODY: usize = 64 * 1024;
const MAX_HEAD: usize = 16 * 1024;

pub fn valid_nick(s: &str) -> bool {
    (3..=16).contains(&s.len()) && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// PNG 64×64 или 64×32
pub fn valid_png(b: &[u8]) -> bool {
    if b.len() < 33 || b[..8] != *b"\x89PNG\r\n\x1a\n" || b[12..16] != *b"IHDR" {
        return false;
    }
    let w = u32::from_be_bytes([b[16], b[17], b[18], b[19]]);
    let h = u32::from_be_bytes([b[20], b[21], b[22], b[23]]);
    w == 64 && (h == 32 || h == 64)
}

fn digest(token: &str) -> String {
    hex::encode(Sha1::digest(token.as_bytes()))
}

fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

pub struct Reply {
    pub code: u16,
    pub ctype: &'static str,
    pub body: Vec<u8>,
}

fn text(code: u16, s: &str) -> Reply {
    Reply { code, ctype: "text/plain; charset=utf-8", body: s.as_bytes().to_vec() }
}

pub struct Store {
    dir: PathBuf,
    lock: Mutex<()>,
}

impl Store {
    pub fn new(dir: PathBuf) -> Result<Store> {
        std::fs::create_dir_all(dir.join("skins"))?;
        Ok(Store { dir, lock: Mutex::new(()) })
    }

    fn owners(&self) -> HashMap<String, String> {
        std::fs::read(self.dir.join("owners.json")).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default()
    }

    /// Обработка одного запроса (без сети — удобно проверять тестами)
    pub async fn handle(&self, method: &str, path: &str, token: Option<&str>, body: &[u8]) -> Reply {
        let path = path.split('?').next().unwrap_or("");
        if path == "/health" {
            return text(200, "ok");
        }
        let nick = match path.strip_prefix("/skins/").and_then(|p| p.strip_suffix(".png")) {
            Some(n) if valid_nick(n) => n.to_ascii_lowercase(),
            _ => return text(404, "not found"),
        };
        let file = self.dir.join("skins").join(format!("{nick}.png"));
        match method {
            "GET" | "HEAD" => match tokio::fs::read(&file).await {
                Ok(b) => Reply { code: 200, ctype: "image/png", body: b },
                Err(_) => text(404, "no skin"),
            },
            "PUT" | "DELETE" => {
                let Some(t) = token.map(str::trim).filter(|t| (16..=128).contains(&t.len())) else {
                    return text(400, "bad request");
                };
                if method == "PUT" && !valid_png(body) {
                    return text(400, "need 64x64 or 64x32 png");
                }
                let _g = self.lock.lock().await;
                let mut owners = self.owners();
                let d = digest(t);
                if let Some(o) = owners.get(&nick) {
                    if !same(o, &d) {
                        return text(403, "nick is taken");
                    }
                }
                if method == "DELETE" {
                    return if tokio::fs::remove_file(&file).await.is_ok() { text(200, "deleted") } else { text(404, "no skin") };
                }
                owners.insert(nick, d);
                let tmp = file.with_extension("tmp");
                if tokio::fs::write(&tmp, body).await.is_err() || tokio::fs::rename(&tmp, &file).await.is_err() {
                    return text(500, "write error");
                }
                if let Ok(j) = serde_json::to_vec(&owners) {
                    let _ = tokio::fs::write(self.dir.join("owners.json"), j).await;
                }
                text(200, "saved")
            }
            _ => text(405, "method not allowed"),
        }
    }
}

async fn read_request(s: &mut TcpStream) -> Option<(String, String, Option<String>, Vec<u8>)> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let head_end = loop {
        if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break p;
        }
        if buf.len() > MAX_HEAD {
            return None;
        }
        let n = s.read(&mut tmp).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
    let mut lines = head.lines();
    let mut first = lines.next()?.split_whitespace();
    let (method, path) = (first.next()?.to_string(), first.next()?.to_string());
    let (mut len, mut token) = (0usize, None);
    for l in lines {
        if let Some((k, v)) = l.split_once(':') {
            match k.trim().to_ascii_lowercase().as_str() {
                "content-length" => len = v.trim().parse().ok()?,
                "x-token" => token = Some(v.trim().to_string()),
                _ => {}
            }
        }
    }
    if len > MAX_BODY {
        return Some((method, "/too-big".into(), None, vec![]));
    }
    let mut body = buf[head_end + 4..].to_vec();
    while body.len() < len {
        let n = s.read(&mut tmp).await.ok()?;
        if n == 0 {
            return None;
        }
        body.extend_from_slice(&tmp[..n]);
    }
    body.truncate(len);
    Some((method, path, token, body))
}

async fn connection(mut s: TcpStream, store: Arc<Store>) {
    let Ok(Some((method, path, token, body))) = tokio::time::timeout(Duration::from_secs(10), read_request(&mut s)).await else {
        return;
    };
    let r = if path == "/too-big" { text(413, "too big") } else { store.handle(&method, &path, token.as_deref(), &body).await };
    let reason = match r.code {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Payload Too Large",
        _ => "Error",
    };
    let head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: public, max-age=60\r\nConnection: close\r\n\r\n",
        r.code, reason, r.ctype, r.body.len()
    );
    let _ = s.write_all(head.as_bytes()).await;
    if method != "HEAD" {
        let _ = s.write_all(&r.body).await;
    }
    let _ = s.shutdown().await;
}

pub async fn serve_listener(l: TcpListener, store: Arc<Store>) {
    loop {
        if let Ok((s, _)) = l.accept().await {
            let st = store.clone();
            tokio::spawn(connection(s, st));
        }
    }
}

pub async fn serve(port: u16, dir: PathBuf) -> Result<()> {
    let store = Arc::new(Store::new(dir)?);
    let l = TcpListener::bind(("0.0.0.0", port)).await?;
    serve_listener(l, store).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut v = b"\x89PNG\r\n\x1a\n".to_vec();
        v.extend_from_slice(&13u32.to_be_bytes());
        v.extend_from_slice(b"IHDR");
        v.extend_from_slice(&w.to_be_bytes());
        v.extend_from_slice(&h.to_be_bytes());
        v.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
        v
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("skinsrv-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[tokio::test]
    async fn ownership_flow() {
        let s = Store::new(tmp("own")).unwrap();
        let (a, b) = ("a".repeat(32), "b".repeat(32));
        assert_eq!(s.handle("PUT", "/skins/Steve_1.png", Some(&a), &png(64, 64)).await.code, 200);
        assert_eq!(s.handle("GET", "/skins/steve_1.png", None, &[]).await.code, 200);
        assert_eq!(s.handle("PUT", "/skins/Steve_1.png", Some(&b), &png(64, 64)).await.code, 403);
        assert_eq!(s.handle("PUT", "/skins/Steve_1.png", Some(&a), &png(10, 10)).await.code, 400);
        assert_eq!(s.handle("PUT", "/skins/Steve_1.png", Some("short"), &png(64, 64)).await.code, 400);
        assert_eq!(s.handle("DELETE", "/skins/Steve_1.png", Some(&b), &[]).await.code, 403);
        assert_eq!(s.handle("DELETE", "/skins/Steve_1.png", Some(&a), &[]).await.code, 200);
        assert_eq!(s.handle("GET", "/skins/Steve_1.png", None, &[]).await.code, 404);
        assert_eq!(s.handle("GET", "/skins/../x.png", None, &[]).await.code, 404);
        assert_eq!(s.handle("GET", "/health", None, &[]).await.code, 200);
    }

    #[tokio::test]
    async fn over_tcp() {
        let store = Arc::new(Store::new(tmp("tcp")).unwrap());
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        tokio::spawn(serve_listener(l, store));
        let body = png(64, 32);
        let req = format!("PUT /skins/Alex_9.png HTTP/1.1\r\nHost: x\r\nX-Token: {}\r\nContent-Length: {}\r\n\r\n", "t".repeat(32), body.len());
        let mut c = TcpStream::connect(addr).await.unwrap();
        c.write_all(req.as_bytes()).await.unwrap();
        c.write_all(&body).await.unwrap();
        let mut out = String::new();
        c.read_to_string(&mut out).await.unwrap();
        assert!(out.starts_with("HTTP/1.1 200"), "{out}");
        let mut c = TcpStream::connect(addr).await.unwrap();
        c.write_all(b"GET /skins/alex_9.png HTTP/1.1\r\nHost: x\r\n\r\n").await.unwrap();
        let mut out = Vec::new();
        c.read_to_end(&mut out).await.unwrap();
        assert!(out.starts_with(b"HTTP/1.1 200"));
        assert!(out.ends_with(&body));
    }
}
