//! Handing local files to the desktop: open with the default program, show in the file
//! manager. Under WSL the Windows side does both, since Linux there usually has neither a
//! program for a file type nor a file manager.

use std::path::Path;

/// Open `path` (file or folder) with the system's default program for it.
pub fn open_default(path: &Path) -> Result<(), String> {
    if in_wsl() {
        // Under WSL, Linux often has no program for a file type at all; Windows has.
        return open::that_detached(path).or_else(|e| open_with_windows(path).map_err(|_| e.to_string()));
    }
    open::that_detached(path).map_err(|e| e.to_string())
}

/// Show `path` in the file manager: its folder opens with the item selected where the file
/// manager supports that, otherwise the folder just opens. A folder path is opened itself
/// when `select` is false.
pub fn reveal(path: &Path, select: bool) -> Result<(), String> {
    if !select {
        return open_default(path);
    }
    if in_wsl() {
        let explorer = wslpath("-u", r"C:\Windows\explorer.exe".as_ref()).ok_or_else(|| "explorer.exe".to_string())?;
        let file = wslpath("-w", path.as_os_str()).ok_or_else(|| path.display().to_string())?;
        return spawn_quiet(std::process::Command::new(explorer).arg("/select,").arg(file));
    }
    if cfg!(windows) {
        return spawn_quiet(std::process::Command::new("explorer").arg("/select,").arg(path));
    }
    if cfg!(target_os = "macos") {
        return spawn_quiet(std::process::Command::new("open").arg("-R").arg(path));
    }
    // Linux: the freedesktop FileManager1 interface (Nautilus, Dolphin, Nemo, Caja, Thunar …),
    // asked from a thread because the answer may take a moment; without it, open the folder.
    let path = path.to_path_buf();
    std::thread::spawn(move || {
        if !show_items_dbus(&path)
            && let Some(dir) = path.parent()
        {
            let _ = open::that_detached(dir);
        }
    });
    Ok(())
}

fn show_items_dbus(path: &Path) -> bool {
    let Some(uri) = file_uri(path) else { return false };
    std::process::Command::new("dbus-send")
        .args([
            "--session",
            "--print-reply",
            "--reply-timeout=3000",
            "--dest=org.freedesktop.FileManager1",
            "/org/freedesktop/FileManager1",
            "org.freedesktop.FileManager1.ShowItems",
        ])
        .arg(format!("array:string:{uri}"))
        .arg("string:")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// `file://` URI of an absolute path, percent-encoded (also the comma, which separates array
/// items for `dbus-send`). `None` for relative or non-UTF-8 paths.
fn file_uri(path: &Path) -> Option<String> {
    let text = path.to_str()?;
    if !text.starts_with('/') {
        return None;
    }
    let mut uri = String::from("file://");
    for b in text.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => uri.push(b as char),
            _ => uri.push_str(&format!("%{b:02X}")),
        }
    }
    Some(uri)
}

pub(crate) fn spawn_quiet(cmd: &mut std::process::Command) -> Result<(), String> {
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Running inside WSL (Linux on Windows).
pub(crate) fn in_wsl() -> bool {
    cfg!(target_os = "linux") && std::env::var_os("WSL_DISTRO_NAME").is_some()
}

/// Convert a path between WSL and Windows (`-w`: to Windows, `-u`: to WSL).
pub(crate) fn wslpath(flag: &str, path: &std::ffi::OsStr) -> Option<String> {
    let out = std::process::Command::new("wslpath")
        .arg(flag)
        .arg(path)
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !text.is_empty()).then_some(text)
}

/// WSL: let Windows Explorer open the file with the Windows default program. Found through
/// `wslpath`, so it also works when Windows programs are not in `PATH`
/// (`appendWindowsPath = false` in `/etc/wsl.conf`). Explorer's exit code means nothing, so
/// starting it counts as success.
fn open_with_windows(path: &Path) -> Result<(), String> {
    if !in_wsl() {
        return Err(String::new());
    }
    let explorer = wslpath("-u", r"C:\Windows\explorer.exe".as_ref()).ok_or_else(String::new)?;
    let file = wslpath("-w", path.as_os_str()).ok_or_else(String::new)?;
    spawn_quiet(std::process::Command::new(explorer).arg(file))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_uris_are_percent_encoded() {
        assert_eq!(
            file_uri(Path::new("/home/a b/ä,x#1.txt")).as_deref(),
            Some("file:///home/a%20b/%C3%A4%2Cx%231.txt")
        );
        assert_eq!(file_uri(Path::new("relative/x")), None);
    }
}
