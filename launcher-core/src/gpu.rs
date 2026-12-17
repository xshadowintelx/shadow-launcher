//! Предпочтение дискретной видеокарты для Java (Windows 10 1803+).
//! Это тот же переключатель, что в «Параметры → Система → Дисплей → Графика».

use std::path::Path;

#[allow(unused_variables)]
pub fn set_preference(java_exe: &Path, high_performance: bool) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const KEY: &str = r"HKCU\Software\Microsoft\DirectX\UserGpuPreferences";
        let Some(dir) = java_exe.parent() else { return };
        for name in ["java.exe", "javaw.exe"] {
            let path = dir.join(name).display().to_string();
            let mut cmd = std::process::Command::new("reg");
            if high_performance {
                cmd.args(["add", KEY, "/v", &path, "/t", "REG_SZ", "/d", "GpuPreference=2;", "/f"]);
            } else {
                cmd.args(["delete", KEY, "/v", &path, "/f"]);
            }
            cmd.creation_flags(0x0800_0000);
            let _ = cmd.output();
        }
    }
}
