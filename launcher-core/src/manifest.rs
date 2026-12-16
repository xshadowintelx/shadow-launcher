//! Манифест сборки: один JSON-файл, по которому лаунчер ставит и обновляет игру.

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Manifest {
    pub name: String,
    pub version: String,
    pub minecraft: String,
    pub forge: String,
    #[serde(default)]
    pub java: u32,
    #[serde(default)]
    pub default_ram_mb: Option<u32>,
    #[serde(default)]
    pub news: Vec<NewsItem>,
    /// Шуточные фразы для друзей (показываются в лаунчере)
    #[serde(default)]
    pub phrases: Vec<String>,
    #[serde(default)]
    pub links: Links,
    #[serde(default)]
    pub mods: Vec<ModEntry>,
    /// Дополнительные файлы (конфиги и т.п.), необязательно.
    #[serde(default)]
    pub files: Vec<ExtraFile>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct NewsItem {
    #[serde(default)]
    pub date: String,
    pub title: String,
    #[serde(default)]
    pub text: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Links {
    #[serde(default)]
    pub telegram: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ModEntry {
    pub name: String,
    pub file: String,
    pub url: String,
    pub sha1: String,
    #[serde(default)]
    pub size: Option<u64>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ExtraFile {
    /// Путь внутри папки игры, например "config/cold_sweat/main.toml"
    pub path: String,
    pub url: String,
    pub sha1: String,
    /// false = не перезаписывать, если игрок уже менял файл
    #[serde(default = "yes")]
    pub overwrite: bool,
}

fn yes() -> bool {
    true
}
