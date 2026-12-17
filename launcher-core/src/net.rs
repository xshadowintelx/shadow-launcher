//! Скачивание файлов и проверка контрольных сумм.

use anyhow::{bail, Context, Result};
use futures_util::StreamExt;
use serde::de::DeserializeOwned;
use sha1::{Digest, Sha1};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent("ShadowLauncher/0.1")
        .connect_timeout(Duration::from_secs(20))
        .timeout(Duration::from_secs(900))
        .build()
        .expect("не удалось создать HTTP-клиент")
}

pub fn sha1_hex(data: &[u8]) -> String {
    hex::encode(Sha1::digest(data))
}

pub async fn get_json<T: DeserializeOwned>(c: &reqwest::Client, url: &str) -> Result<T> {
    let resp = c
        .get(url)
        .send()
        .await
        .with_context(|| format!("нет ответа от {url}"))?
        .error_for_status()
        .with_context(|| format!("сервер вернул ошибку для {url}"))?;
    resp.json::<T>()
        .await
        .with_context(|| format!("не удалось прочитать JSON из {url}"))
}

/// Файл на месте и подходит? `strict` = всегда считать SHA-1.
pub async fn file_ok(path: &Path, sha1: Option<&str>, size: Option<u64>, strict: bool) -> bool {
    let Ok(meta) = tokio::fs::metadata(path).await else {
        return false;
    };
    if let Some(s) = size {
        if meta.len() != s {
            return false;
        }
    }
    if let Some(h) = sha1 {
        if strict || size.is_none() {
            return match tokio::fs::read(path).await {
                Ok(data) => sha1_hex(&data).eq_ignore_ascii_case(h),
                Err(_) => false,
            };
        }
    }
    true
}

async fn try_download(c: &reqwest::Client, url: &str, dest: &Path, sha1: Option<&str>) -> Result<()> {
    let bytes = c.get(url).send().await?.error_for_status()?.bytes().await?;
    if let Some(h) = sha1 {
        let got = sha1_hex(&bytes);
        if !got.eq_ignore_ascii_case(h) {
            bail!("контрольная сумма не совпала (ожидали {h}, получили {got})");
        }
    }
    let mut tmp = dest.as_os_str().to_owned();
    tmp.push(".part");
    let tmp = PathBuf::from(tmp);
    tokio::fs::write(&tmp, &bytes).await?;
    tokio::fs::rename(&tmp, dest).await?;
    Ok(())
}

/// Скачать файл (3 попытки). Если sha1 указан — проверяем.
pub async fn download(c: &reqwest::Client, url: &str, dest: &Path, sha1: Option<&str>) -> Result<()> {
    if let Some(p) = dest.parent() {
        tokio::fs::create_dir_all(p).await?;
    }
    let mut last = None;
    for attempt in 1..=3u64 {
        match try_download(c, url, dest, sha1).await {
            Ok(()) => return Ok(()),
            Err(e) => {
                last = Some(e);
                tokio::time::sleep(Duration::from_millis(600 * attempt)).await;
            }
        }
    }
    Err::<(), _>(last.unwrap()).with_context(|| format!("не удалось скачать {url}"))?;
    Ok(())
}

#[derive(Clone, Debug)]
pub struct Item {
    pub url: String,
    pub dest: PathBuf,
    pub sha1: Option<String>,
    pub size: Option<u64>,
}

/// Скачать много файлов параллельно; готовые пропускаются.
pub async fn download_many(
    c: &reqwest::Client,
    items: Vec<Item>,
    strict: bool,
    concurrency: usize,
    on_progress: impl Fn(u64, u64) + Sync,
) -> Result<()> {
    let total = items.len() as u64;
    let mut done = 0u64;
    on_progress(0, total);
    let mut stream = futures_util::stream::iter(items.into_iter().map(|it| {
        let c = c.clone();
        async move {
            if !file_ok(&it.dest, it.sha1.as_deref(), it.size, strict).await {
                download(&c, &it.url, &it.dest, it.sha1.as_deref()).await?;
            }
            Ok::<(), anyhow::Error>(())
        }
    }))
    .buffer_unordered(concurrency);
    while let Some(r) = stream.next().await {
        r?;
        done += 1;
        on_progress(done, total);
    }
    Ok(())
}
