//! ffmpeg for Lighter copies: the app downloads a static Windows build into
//! its own data folder, so it works without an ffmpeg on PATH. The tools are
//! looked up there first; a copy on PATH is still accepted when none was
//! installed here.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

const BUILD_URL: &str = "https://www.gyan.dev/ffmpeg/builds/ffmpeg-release-essentials.zip";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn dir() -> PathBuf {
    crate::state::dir().join("ffmpeg")
}

fn exe_in(base: &Path, name: &str) -> PathBuf {
    base.join(format!("{name}.exe"))
}

fn have_tools(base: &Path) -> bool {
    ["ffmpeg", "ffprobe"]
        .iter()
        .all(|n| exe_in(base, n).metadata().map(|m| m.len() > 0).unwrap_or(false))
}

/// The program to run for `ffmpeg` or `ffprobe`: the copy installed for
/// RustyWallpaper when present, otherwise the name on PATH.
pub fn tool(name: &str) -> OsString {
    let local = exe_in(&dir(), name);
    if local.is_file() {
        local.into_os_string()
    } else {
        name.into()
    }
}

/// Both tools can be run: installed for this app, or found on PATH.
pub fn available() -> bool {
    if have_tools(&dir()) {
        return true;
    }
    on_path("ffmpeg") && on_path("ffprobe")
}

fn on_path(name: &str) -> bool {
    let file = format!("{name}.exe");
    std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).any(|dir| dir.join(&file).is_file()))
        .unwrap_or(false)
}

/// Download ffmpeg and ffprobe into the app's data folder. Returns the tools'
/// directory. Blocking: call from the background executor.
pub fn install() -> Result<PathBuf, String> {
    install_to(&crate::state::dir())
}

/// Testable body of `install`, rooted at `base` (the data dir in production).
pub fn install_to(base: &Path) -> Result<PathBuf, String> {
    let sys = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
        .join("System32");
    let curl = sys.join("curl.exe");
    let tar = sys.join("tar.exe");
    if !curl.is_file() {
        return Err("curl.exe was not found in Windows".into());
    }
    if !tar.is_file() {
        return Err("tar.exe was not found in Windows".into());
    }
    let work = base.join("ffmpeg-download");
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).map_err(|e| format!("cannot create the download folder ({e})"))?;
    let result = (|| -> Result<PathBuf, String> {
        let zip = work.join("ffmpeg.zip");
        let mut dl = command(&curl);
        dl.args([
            "-L",
            "--fail",
            "--silent",
            "--show-error",
            "--retry",
            "2",
            "--max-time",
            "900",
            "-o",
        ])
        .arg(&zip)
        .arg(BUILD_URL);
        let out = dl.output().map_err(|e| format!("cannot start curl ({e})"))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(if err.is_empty() {
                format!("download failed (exit {})", out.status.code().unwrap_or(-1))
            } else {
                format!("download failed ({})", tail_line(&err))
            });
        }
        let mut list = command(&tar);
        list.arg("-tf").arg(&zip);
        let listed = list
            .output()
            .map_err(|e| format!("cannot read the archive ({e})"))?;
        if !listed.status.success() {
            return Err("the downloaded archive could not be read".into());
        }
        let names = String::from_utf8_lossy(&listed.stdout);
        let members: Vec<&str> = names
            .lines()
            .map(str::trim)
            .filter(|line| {
                line.ends_with("/bin/ffmpeg.exe")
                    || line.ends_with("/bin/ffprobe.exe")
                    || *line == "ffmpeg.exe"
                    || *line == "ffprobe.exe"
            })
            .collect();
        let have = |tool: &str| members.iter().any(|m| m.ends_with(&format!("{tool}.exe")));
        if !have("ffmpeg") || !have("ffprobe") {
            return Err("the archive did not contain ffmpeg and ffprobe".into());
        }
        let extract = work.join("unpacked");
        std::fs::create_dir_all(&extract)
            .map_err(|e| format!("cannot create the unpack folder ({e})"))?;
        let mut unpack = command(&tar);
        unpack.arg("-xf").arg(&zip).arg("-C").arg(&extract);
        for m in &members {
            unpack.arg(m);
        }
        let unpacked = unpack
            .output()
            .map_err(|e| format!("cannot unpack the archive ({e})"))?;
        if !unpacked.status.success() {
            return Err("the downloaded archive could not be unpacked".into());
        }
        let dir = base.join("ffmpeg");
        std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create the ffmpeg folder ({e})"))?;
        for name in ["ffmpeg", "ffprobe"] {
            let src = find_exe(&extract, name)
                .ok_or_else(|| format!("{name}.exe was not in the archive"))?;
            let dst = exe_in(&dir, name);
            std::fs::copy(&src, &dst)
                .map_err(|e| format!("cannot copy {name}.exe into place ({e})"))?;
        }
        for name in ["ffmpeg", "ffprobe"] {
            let mut check = command(&exe_in(&dir, name));
            check.arg("-version");
            let ok = check
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false);
            if !ok {
                let _ = std::fs::remove_file(exe_in(&dir, name));
                return Err(format!("{name}.exe did not run after it was installed"));
            }
        }
        Ok(dir)
    })();
    let _ = std::fs::remove_dir_all(&work);
    result
}

fn command(program: &Path) -> Command {
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Last non-empty line of a tool's error text, capped so a toast stays readable.
fn tail_line(text: &str) -> String {
    let line = text
        .lines()
        .rev()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("")
        .to_string();
    let mut out: String = line.chars().take(160).collect();
    if out.is_empty() {
        out.push_str("check the connection and try again");
    }
    out
}

/// Find `<somewhere>/ffmpeg.exe` (or ffprobe.exe) under an unpack folder.
fn find_exe(root: &Path, name: &str) -> Option<PathBuf> {
    let wanted = format!("{name}.exe");
    let mut dirs = vec![root.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                dirs.push(path);
            } else if path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case(&wanted))
            {
                return Some(path);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tail_line_keeps_the_last_error_and_caps_it() {
        assert_eq!(tail_line("a\nb\n\n"), "b");
        assert_eq!(tail_line(""), "check the connection and try again");
        assert!(tail_line(&"x".repeat(400)).chars().count() <= 160);
    }

    #[test]
    fn tool_prefers_the_installed_copy() {
        let base = std::env::temp_dir().join(format!("rw-ffmpeg-test-{}", std::process::id()));
        let dir = base.join("ffmpeg");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("ffmpeg.exe"), b"x").unwrap();
        assert!(!have_tools(&dir));
        std::fs::write(dir.join("ffprobe.exe"), b"x").unwrap();
        assert!(have_tools(&dir));
        let _ = std::fs::remove_dir_all(&base);
    }
}
