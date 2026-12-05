//! Finding Rainbow Six Siege: the Ubisoft Connect install record and every Steam library.
//! Read-only: registry values and Steam's `libraryfolders.vdf`.

use std::path::{Path, PathBuf};

const STEAM_DIR: &str = "Tom Clancy's Rainbow Six Siege";

#[derive(Clone, Debug, serde::Serialize)]
pub struct Install {
    pub source: &'static str, // "ubisoft", "steam" or "chosen"
    pub path: PathBuf,
}

/// A folder holds the game when it has its `.forge` archives.
pub fn is_game(p: &Path) -> bool {
    std::fs::read_dir(p)
        .map(|d| d.flatten().any(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("forge"))))
        .unwrap_or(false)
}

pub fn find() -> Vec<Install> {
    let mut out: Vec<Install> = Vec::new();
    let mut push = |source, p: PathBuf| {
        let key = p.to_string_lossy().to_lowercase().trim_end_matches(['\\', '/']).to_string();
        if is_game(&p) && !out.iter().any(|i| i.path.to_string_lossy().to_lowercase().trim_end_matches(['\\', '/']) == key) {
            out.push(Install { source, path: p });
        }
    };
    for p in ubisoft() {
        push("ubisoft", p);
    }
    for lib in steam_libraries() {
        push("steam", lib.join("steamapps").join("common").join(STEAM_DIR));
    }
    out
}

#[cfg(windows)]
fn ubisoft() -> Vec<PathBuf> {
    use winreg::RegKey;
    use winreg::enums::*;
    let mut out = Vec::new();
    for base in [r"SOFTWARE\WOW6432Node\Ubisoft\Launcher\Installs", r"SOFTWARE\Ubisoft\Launcher\Installs"] {
        let Ok(k) = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(base) else { continue };
        for id in k.enum_keys().flatten() {
            if let Ok(dir) = k.open_subkey(&id).and_then(|s| s.get_value::<String, _>("InstallDir")) {
                let p = PathBuf::from(dir.replace('/', "\\"));
                if p.to_string_lossy().to_lowercase().contains("rainbow six siege") {
                    out.push(p);
                }
            }
        }
    }
    for pf in ["ProgramFiles(x86)", "ProgramFiles"] {
        if let Ok(root) = std::env::var(pf) {
            for name in ["Tom Clancy's Rainbow Six Siege X", "Tom Clancy's Rainbow Six Siege"] {
                out.push(PathBuf::from(&root).join("Ubisoft").join("Ubisoft Game Launcher").join("games").join(name));
            }
        }
    }
    out
}

#[cfg(not(windows))]
fn ubisoft() -> Vec<PathBuf> {
    vec![]
}

fn steam_roots() -> Vec<PathBuf> {
    let mut found = Vec::new();
    #[cfg(windows)]
    {
        use winreg::RegKey;
        use winreg::enums::*;
        for (hive, key) in [(HKEY_CURRENT_USER, r"Software\Valve\Steam"), (HKEY_LOCAL_MACHINE, r"SOFTWARE\WOW6432Node\Valve\Steam")] {
            if let Ok(k) = RegKey::predef(hive).open_subkey(key) {
                for name in ["SteamPath", "InstallPath"] {
                    if let Ok(v) = k.get_value::<String, _>(name) {
                        found.push(PathBuf::from(v.replace('/', "\\")));
                    }
                }
            }
        }
        for pf in ["ProgramFiles(x86)", "ProgramFiles"] {
            if let Ok(root) = std::env::var(pf) {
                found.push(PathBuf::from(root).join("Steam"));
            }
        }
    }
    #[cfg(not(windows))]
    if let Some(home) = std::env::var_os("HOME") {
        let h = PathBuf::from(home);
        found.push(h.join(".steam/steam"));
        found.push(h.join(".local/share/Steam"));
        found.push(h.join("Library/Application Support/Steam"));
    }
    found.into_iter().filter(|r| r.join("steamapps").is_dir()).collect()
}

/// Every Steam library: each root and the `"path"` entries of its `libraryfolders.vdf`.
pub fn steam_libraries() -> Vec<PathBuf> {
    let mut libs: Vec<PathBuf> = Vec::new();
    let mut add = |p: PathBuf| {
        if p.join("steamapps").is_dir() && !libs.iter().any(|l| l.to_string_lossy().eq_ignore_ascii_case(&p.to_string_lossy())) {
            libs.push(p);
        }
    };
    for root in steam_roots() {
        add(root.clone());
        for vdf in [root.join("steamapps").join("libraryfolders.vdf"), root.join("config").join("libraryfolders.vdf")] {
            let Ok(text) = std::fs::read_to_string(&vdf) else { continue };
            for line in text.lines() {
                let t = line.trim();
                if let Some(rest) = t.strip_prefix("\"path\"") {
                    let v = rest.trim().trim_matches('"').replace("\\\\", "\\");
                    add(PathBuf::from(v));
                }
            }
        }
    }
    libs
}
