//! Сборка команды запуска игры (Forge 1.20.1) и старт процесса.

use crate::vanilla::{self, Arg, ArgValue, VersionJson};
use anyhow::{anyhow, Context, Result};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub struct LaunchOptions<'a> {
    pub java: &'a Path,
    pub root: &'a Path,
    /// Папка конкретной сборки (mods, saves, config). У основной сборки совпадает с root.
    pub game_dir: &'a Path,
    pub nickname: &'a str,
    pub ram_mb: u32,
    pub mc: &'a str,
    pub forge_id: &'a str,
}

/// UUID «офлайн-игрока» — так же считает сам Minecraft для серверов без лицензии.
pub fn offline_uuid(name: &str) -> String {
    let mut h = md5::compute(format!("OfflinePlayer:{name}").as_bytes()).0;
    h[6] = (h[6] & 0x0f) | 0x30;
    h[8] = (h[8] & 0x3f) | 0x80;
    let s = hex::encode(h);
    format!("{}-{}-{}-{}-{}", &s[0..8], &s[8..12], &s[12..16], &s[16..20], &s[20..32])
}

pub fn substitute(s: &str, vars: &HashMap<&str, String>) -> String {
    let mut out = s.to_string();
    for (k, v) in vars {
        out = out.replace(&format!("${{{k}}}"), v);
    }
    out
}

fn expand(args: &[Arg], vars: &HashMap<&str, String>) -> Vec<String> {
    let mut out = Vec::new();
    for a in args {
        match a {
            Arg::Plain(s) => out.push(substitute(s, vars)),
            Arg::Ruled { rules, value } => {
                if !vanilla::rules_allow(rules) {
                    continue;
                }
                match value {
                    ArgValue::One(s) => out.push(substitute(s, vars)),
                    ArgValue::Many(v) => out.extend(v.iter().map(|s| substitute(s, vars))),
                }
            }
        }
    }
    out
}

pub fn build_args(opt: &LaunchOptions, merged: &VersionJson, jar: &Path) -> Result<Vec<String>> {
    let lib_dir = opt.root.join("libraries");
    let mut cp: Vec<String> = Vec::new();
    for l in &merged.libraries {
        if !vanilla::rules_allow(&l.rules) {
            continue;
        }
        let p = lib_dir.join(vanilla::lib_path(l));
        if p.exists() {
            cp.push(p.display().to_string());
        }
    }
    cp.push(jar.display().to_string());

    let natives = opt.game_dir.join("natives");
    std::fs::create_dir_all(&natives)?;
    let assets_id = merged
        .asset_index
        .as_ref()
        .map(|a| a.id.clone())
        .or_else(|| merged.assets.clone())
        .ok_or_else(|| anyhow!("не найден индекс ресурсов"))?;

    let mut vars: HashMap<&str, String> = HashMap::new();
    vars.insert("auth_player_name", opt.nickname.to_string());
    vars.insert("version_name", opt.forge_id.to_string());
    vars.insert("game_directory", opt.game_dir.display().to_string());
    vars.insert("assets_root", opt.root.join("assets").display().to_string());
    vars.insert("assets_index_name", assets_id);
    vars.insert("auth_uuid", offline_uuid(opt.nickname));
    vars.insert("auth_access_token", "0".into());
    vars.insert("clientid", "0".into());
    vars.insert("auth_xuid", "0".into());
    vars.insert("user_type", "legacy".into());
    vars.insert("version_type", "release".into());
    vars.insert("library_directory", lib_dir.display().to_string());
    vars.insert("classpath_separator", ";".into());
    vars.insert("natives_directory", natives.display().to_string());
    vars.insert("launcher_name", "ShadowLauncher".into());
    vars.insert("launcher_version", "0.1".into());
    vars.insert("classpath", cp.join(";"));

    let mut args = vec![format!("-Xmx{}M", opt.ram_mb), "-Xms512M".to_string()];
    args.extend(expand(&merged.arguments.jvm, &vars));
    args.push(
        merged
            .main_class
            .clone()
            .ok_or_else(|| anyhow!("не найден mainClass"))?,
    );
    args.extend(expand(&merged.arguments.game, &vars));
    Ok(args)
}

/// Подготовить всё и запустить игру. Лог игры — logs/launcher-game.log.
pub fn start(opt: &LaunchOptions) -> Result<std::process::Child> {
    let vanilla_json = vanilla::read_version_json(opt.root, opt.mc)?;
    let forge_json = vanilla::read_version_json(opt.root, opt.forge_id)?;
    let merged = vanilla::merge(vanilla_json, forge_json);

    // Forge ожидает jar с именем версии (он есть в -DignoreList). Копируем ванильный.
    let jar: PathBuf = opt
        .root
        .join("versions")
        .join(opt.forge_id)
        .join(format!("{}.jar", opt.forge_id));
    if !jar.exists() {
        std::fs::copy(vanilla::client_jar(opt.root, opt.mc), &jar)
            .context("не удалось подготовить jar игры")?;
    }

    let args = build_args(opt, &merged, &jar)?;
    let logs = opt.game_dir.join("logs");
    std::fs::create_dir_all(&logs)?;
    let log = std::fs::File::create(logs.join("launcher-game.log"))?;
    let log2 = log.try_clone()?;

    let mut cmd = std::process::Command::new(opt.java);
    cmd.args(&args)
        .current_dir(opt.game_dir)
        .stdout(log)
        .stderr(log2);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd.spawn().context("не удалось запустить Java")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_uuid_matches_java() {
        // UUID.nameUUIDFromBytes("OfflinePlayer:Notch") в Java
        assert_eq!(offline_uuid("Notch"), "b50ad385-829d-3141-a216-7e7d7539ba7f");
    }

    #[test]
    fn placeholders() {
        let mut v = HashMap::new();
        v.insert("a", "X".to_string());
        assert_eq!(substitute("-D${a}=${a}", &v), "-DX=X");
    }
}
