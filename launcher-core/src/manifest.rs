//! Манифест сборки: один JSON-файл, по которому лаунчер ставит и обновляет игру.

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Manifest {
    pub name: String,
    pub version: String,
    pub minecraft: String,
    /// Загрузчик модов: "neoforge" (по умолчанию для новых сборок), "forge" или "fabric"
    #[serde(default = "default_loader")]
    pub loader: String,
    /// Точная версия загрузчика. Если пусто — берётся последняя стабильная для этой версии Minecraft.
    /// Манифест-генератор сам вписывает сюда версию, чтобы у всех игроков и на сервере она была одинаковой.
    #[serde(default)]
    pub loader_version: String,
    /// Устаревшее поле старых манифестов (версия Forge). Новые манифесты его не используют.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub forge: String,
    /// Части имён файлов, которые генератор не должен добавлять как зависимости (например "embeddium")
    #[serde(default, skip_serializing)]
    pub exclude: Vec<String>,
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

fn default_loader() -> String {
    "forge".into()
}

impl Manifest {
    /// Версия загрузчика, если она задана явно (учитывает старое поле `forge`)
    pub fn pinned_loader_version(&self) -> Option<String> {
        let v = if !self.loader_version.is_empty() { &self.loader_version } else if self.loader == "forge" { &self.forge } else { return None };
        (!v.is_empty()).then(|| v.clone())
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_manifest_neoforge() {
        let m: Manifest = serde_json::from_str(r#"{"name":"x","version":"2","minecraft":"1.21.1","loader":"neoforge","loader_version":"21.1.200"}"#).unwrap();
        assert_eq!(m.pinned_loader_version().as_deref(), Some("21.1.200"));
    }

    #[test]
    fn old_manifest_still_reads_as_forge() {
        let m: Manifest = serde_json::from_str(r#"{"name":"x","version":"1","minecraft":"1.20.1","forge":"47.4.28"}"#).unwrap();
        assert_eq!(m.loader, "forge");
        assert_eq!(m.pinned_loader_version().as_deref(), Some("47.4.28"));
    }

    #[test]
    fn neoforge_without_version_is_resolved_later() {
        let m: Manifest = serde_json::from_str(r#"{"name":"x","version":"2","minecraft":"1.21.1","loader":"neoforge"}"#).unwrap();
        assert_eq!(m.pinned_loader_version(), None);
    }
}
