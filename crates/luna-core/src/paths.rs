use std::path::{Path, PathBuf};

/// Resolves the Luna Python backend root directory.
/// Priority:
/// 1. `LUNA_BACKEND_DIR` environment variable
/// 2. Current working directory (or parent/sibling `Luna`) containing `luna/app.py`
/// 3. Ancestors of the running executable (e.g. `target/debug/luna-desktop.exe` -> repo root)
/// 4. `%USERPROFILE%\Luna` (Windows) or `~/Luna` (Unix)
pub fn resolve_backend_dir() -> Option<PathBuf> {
    if let Ok(env_dir) = std::env::var("LUNA_BACKEND_DIR") {
        let p = PathBuf::from(env_dir.trim());
        if is_luna_backend(&p) {
            return Some(p);
        }
    }

    if let Ok(cwd) = std::env::current_dir() {
        if is_luna_backend(&cwd) {
            return Some(cwd);
        }
        if let Some(parent) = cwd.parent() {
            if is_luna_backend(parent) {
                return Some(parent.to_path_buf());
            }
            let sibling = parent.join("Luna");
            if is_luna_backend(&sibling) {
                return Some(sibling);
            }
        }
    }

    if let Ok(exe) = std::env::current_exe() {
        let mut cursor = exe.parent();
        for _ in 0..5 {
            let Some(dir) = cursor else {
                break;
            };
            if is_luna_backend(dir) {
                return Some(dir.to_path_buf());
            }
            cursor = dir.parent();
        }
    }

    if let Some(home) = home_dir() {
        let candidate = home.join("Luna");
        if is_luna_backend(&candidate) {
            return Some(candidate);
        }
    }

    None
}

pub fn resolve_python_executable(backend_dir: &Path) -> PathBuf {
    #[cfg(windows)]
    let venv_rel = Path::new(".venv").join("Scripts").join("python.exe");
    #[cfg(not(windows))]
    let venv_rel = Path::new(".venv").join("bin").join("python");

    let local_venv = backend_dir.join(&venv_rel);
    if local_venv.is_file() {
        return local_venv;
    }

    if let Some(home) = home_dir() {
        let home_venv = home.join("Luna").join(&venv_rel);
        if home_venv.is_file() {
            return home_venv;
        }
    }

    #[cfg(windows)]
    {
        PathBuf::from("python.exe")
    }
    #[cfg(not(windows))]
    {
        PathBuf::from("python3")
    }
}

pub fn resolve_media_file_path(storage_root: &str, vault_url: &str) -> Option<PathBuf> {
    let trimmed = vault_url.trim();
    if trimmed.is_empty() {
        return None;
    }
    if Path::new(trimmed).is_file() {
        return Some(PathBuf::from(trimmed));
    }
    let rel = trimmed
        .strip_prefix("/media-vault/")
        .or_else(|| trimmed.strip_prefix("/output/"))?;
    let decoded = urlencoding_decode(rel);
    let candidate = Path::new(storage_root).join(&decoded);
    if candidate.is_file() {
        return Some(candidate);
    }
    if let Some(backend) = resolve_backend_dir() {
        let fallback = backend.join("output").join(&decoded);
        if fallback.is_file() {
            return Some(fallback);
        }
    }
    None
}

fn is_luna_backend(dir: &Path) -> bool {
    dir.join("luna").join("app.py").is_file()
}

fn home_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("USERPROFILE").map(PathBuf::from)
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("HOME").map(PathBuf::from)
    }
}

fn urlencoding_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}
