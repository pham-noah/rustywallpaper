//! What is playing right now: `%LOCALAPPDATA%\RustyWallpaper\state.json`.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

#[derive(Serialize, Deserialize, Default, Clone, Debug)]
pub struct State {
    pub pid: u32,
    pub path: String,
    pub host: String,
    pub width: u32,
    pub height: u32,
    pub fps_num: u32,
    pub fps_den: u32,
    pub fit: String,
    /// the engine was started with `--audio`
    #[serde(default)]
    pub audio: bool,
}

pub(crate) const VIDEO_EXTS: &[&str] = &["mp4", "webm", "mkv", "mov", "m4v", "avi", "wmv"];
pub(crate) const IMAGE_EXTS: &[&str] = &["png", "jpg", "jpeg", "bmp", "webp", "tif", "tiff", "gif"];
/// Web wallpapers: a single .html file runs in the engine's WebView2 host.
pub(crate) const WEB_EXTS: &[&str] = &["html", "htm"];

/// Shadertoy-style shader files. The engine's scene host runs them, so their kind is "scene".
pub(crate) const SHADER_EXTS: &[&str] = &["glsl", "frag"];

pub fn is_shader(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| SHADER_EXTS.contains(&e.to_ascii_lowercase().as_str()))
}

/// The helper files a shader needs: the ones its `#iChannel0 "file://water.glsl"` lines name, and
/// theirs. They belong in the same folder, and may be missing.
pub fn shader_helpers(shader: &Path) -> Vec<PathBuf> {
    /// As in the engine: it reads no larger file, and at most this many.
    const LARGEST: u64 = 512 * 1024;
    const MOST: usize = 8;
    let mut found = vec![shader.to_path_buf()];
    let mut next = 0;
    while next < found.len() && found.len() <= MOST {
        let small = found[next].metadata().is_ok_and(|m| m.len() <= LARGEST);
        let bytes = if small { std::fs::read(&found[next]).unwrap_or_default() } else { Vec::new() };
        for line in String::from_utf8_lossy(&bytes).trim_start_matches('\u{feff}').lines() {
            let Some(rest) = line.trim_start().strip_prefix("#iChannel") else { continue };
            let Some(name) = rest.split('"').nth(1) else { continue };
            let name = name.strip_prefix("file://").unwrap_or(name);
            let name = name.strip_prefix("./").unwrap_or(name);
            let helper = shader.with_file_name(name);
            if !name.contains(['/', '\\', ':'])
                && is_shader(&helper)
                && !is_listed(&found, &helper)
            {
                found.push(helper);
            }
        }
        next += 1;
    }
    found.split_off(1)
}

/// Windows does not tell upper from lower case, so neither does this.
fn is_listed(files: &[PathBuf], file: &Path) -> bool {
    files.iter().any(|known| known.as_os_str().eq_ignore_ascii_case(file))
}

/// Leaves out the shaders that only help another one in the list. When two name each other, both
/// stay.
pub fn without_helpers(files: &mut Vec<PathBuf>) {
    let needs: Vec<(PathBuf, Vec<PathBuf>)> = files
        .iter()
        .filter(|file| is_shader(file))
        .map(|file| (file.clone(), shader_helpers(file)))
        .collect();
    let is_helper = |file: &Path| needs.iter().any(|(_, helpers)| is_listed(helpers, file));
    let helpers: Vec<PathBuf> =
        needs.iter().filter(|(file, _)| !is_helper(file)).flat_map(|(_, h)| h.clone()).collect();
    files.retain(|file| !is_listed(&helpers, file));
}

/// The name of the folder a shader with helpers gets in the library: `Rain-glsl` for `Rain.glsl`.
/// There its helpers cannot get in the way of other files.
fn shader_folder_name(shader: &Path) -> String {
    let ext = shader.extension().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
    format!("{}-{ext}", poster_stem(shader))
}

/// The folder in `library` that belongs to this shader alone, if it has one.
fn shader_folder_in<'a>(library: &Path, shader: &'a Path) -> Option<&'a Path> {
    let folder = shader.parent()?;
    let own = folder.file_name()?.eq_ignore_ascii_case(shader_folder_name(shader));
    (is_shader(shader) && own && folder.parent()? == library).then_some(folder)
}

pub fn shader_folder(shader: &Path) -> Option<&Path> {
    shader_folder_in(&library_dir(), shader)
}

/// The shader that a library folder was made for.
fn shader_in(folder: &Path) -> Option<PathBuf> {
    let (stem, ext) = folder.file_name()?.to_str()?.rsplit_once('-')?;
    let shader = folder.join(format!("{stem}.{ext}"));
    (is_shader(&shader) && shader.is_file()).then_some(shader)
}

/// Copies a shader into `library`, with its helpers when it names any. Gives its new place.
pub fn copy_shader(shader: &Path, library: &Path) -> std::io::Result<PathBuf> {
    let helpers = shader_helpers(shader);
    let folder = if helpers.is_empty() {
        library.to_path_buf()
    } else {
        library.join(shader_folder_name(shader))
    };
    std::fs::create_dir_all(&folder)?;
    // A missing helper is no reason to stop: the engine names it when the shader is applied.
    for file in helpers.iter().filter(|helper| helper.is_file()) {
        std::fs::copy(file, folder.join(file.file_name().unwrap_or_default()))?;
    }
    let target = folder.join(shader.file_name().unwrap_or_default());
    std::fs::copy(shader, &target)?;
    Ok(target)
}

/// What the engine calls this file: "video", "image", "gif", "web" or "scene".
pub fn media_kind(path: &Path) -> &'static str {
    crate::media_jobs::media_kind_for_path(path)
}

/// A file the studio offers as a wallpaper: video, still image, GIF, web page or shader.
pub fn is_library_media(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| {
            let e = e.to_ascii_lowercase();
            VIDEO_EXTS.contains(&e.as_str())
                || IMAGE_EXTS.contains(&e.as_str())
                || WEB_EXTS.contains(&e.as_str())
                || SHADER_EXTS.contains(&e.as_str())
        })
        .unwrap_or(false)
}

/// A Wallpaper Engine web project stored as a folder: `project.json` with
/// `"type": "web"`. The engine's `config::is_web_path` runs the folder in
/// the WebView2 host.
pub fn is_web_project_dir(path: &Path) -> bool {
    if !path.is_dir() {
        return false;
    }
    let Ok(text) = std::fs::read_to_string(path.join("project.json")) else {
        return false;
    };
    serde_json::from_str::<serde_json::Value>(&text)
        .ok()
        .and_then(|v| {
            v.get("type")
                .and_then(|t| t.as_str())
                .map(|t| t.trim().eq_ignore_ascii_case("web"))
        })
        .unwrap_or(false)
}

/// A Wallpaper Engine scene project folder or `.pkg` archive.
pub fn is_scene_project_dir(path: &Path) -> bool {
    crate::media_jobs::is_scene_project(path)
}

/// What the library lists: a media file, a web project folder or a scene project.
pub fn is_library_entry(path: &Path) -> bool {
    (path.is_file() && is_library_media(path)) || is_web_project_dir(path) || is_scene_project_dir(path)
}

/// Copies a folder tree (an imported web project) into the library.
pub fn copy_dir_all(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let to = dst.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir_all(&entry.path(), &to)?;
        } else {
            std::fs::copy(entry.path(), to)?;
        }
    }
    Ok(())
}

pub fn dir() -> PathBuf {
    PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("RustyWallpaper")
}

pub fn file() -> PathBuf {
    dir().join("state.json")
}

pub fn write(state: &State) {
    let _ = std::fs::create_dir_all(dir());
    if let Ok(text) = serde_json::to_string_pretty(state) {
        let _ = std::fs::write(file(), text);
    }
}

pub fn read() -> Option<State> {
    let text = std::fs::read_to_string(file()).ok()?;
    serde_json::from_str(&text).ok()
}

pub fn remove() {
    let _ = std::fs::remove_file(file());
}

pub fn to_json(state: &State) -> String {
    serde_json::to_string(state).unwrap_or_default()
}

// --- studio state: library, settings, playlists (moved from studio.rs; no gpui types here) ---

pub fn library_dir() -> PathBuf {
    let dir = dir().join("library");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn scan_library() -> Vec<PathBuf> {
    scan_library_inner(true)
}

/// [`scan_library`] without the `library.json` sync: the boot path —
/// first paint must not stat every video and rewrite the engine's
/// library file before the window is on screen. The full scan (sync
/// included) runs right after, on the background executor.
pub fn scan_library_fast() -> Vec<PathBuf> {
    scan_library_inner(false)
}

fn scan_library_inner(sync: bool) -> Vec<PathBuf> {
    let mut videos: Vec<PathBuf> = std::fs::read_dir(library_dir())
        .map(|entries| {
            entries
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter_map(|p| if is_library_entry(&p) { Some(p) } else { shader_in(&p) })
                .collect()
        })
        .unwrap_or_default();
    // The Wallpaper Engine connection (issue #5): only the full scan adds those
    // entries, so the boot path (scan_library_fast) never walks the Steam
    // Workshop tree before the first paint.
    if sync {
        let settings = load_settings();
        if settings.we_library {
            let hidden = we_hidden();
            // Folders the user added for Wallpaper Engine wallpapers downloaded
            // outside Steam: scanned like the WE library itself (issue #5).
            let folders: Vec<PathBuf> = settings.we_folders.iter().map(PathBuf::from).collect();
            for path in crate::we_library::scan(&folders) {
                if hidden.iter().any(|h| same_entry_path(h, &path))
                    || videos.iter().any(|v| same_entry_path(v, &path))
                {
                    continue;
                }
                videos.push(path);
            }
        }
    }
    videos.sort_by_key(|p| entry_name(p).to_lowercase());
    if sync {
        sync_library_json(&videos);
    }
    videos
}

fn same_entry_path(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy())
}

/// Wallpaper Engine entries the user took out of the studio's list. Only the
/// list hides them: the files stay where Steam or Wallpaper Engine keeps them.
fn we_hidden() -> Vec<PathBuf> {
    std::fs::read_to_string(dir().join("we-hidden.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<Vec<String>>(&t).ok())
        .unwrap_or_default()
        .into_iter()
        .map(PathBuf::from)
        .collect()
}

/// Hides a connected Wallpaper Engine entry from the studio's library list.
pub fn hide_we_entry(path: &Path) {
    let mut paths = we_hidden();
    if !paths.iter().any(|h| same_entry_path(h, path)) {
        paths.push(path.to_path_buf());
    }
    let list: Vec<String> = paths
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    if let Ok(text) = serde_json::to_string_pretty(&list) {
        let _ = std::fs::write(dir().join("we-hidden.json"), text);
    }
}

/// True when `path` lives inside the studio's own library folder. Connected
/// Wallpaper Engine entries live in Steam's folders instead: the studio only
/// plays them from there, never re-encodes or deletes them (issue #5).
pub fn in_library(path: &Path) -> bool {
    path.starts_with(dir().join("library"))
}

/// The name a library entry shows: the Wallpaper Engine project's own title
/// when it has one (`project.json` `title`), else the file or folder name.
/// Titles are cached per folder for the process: render must not read disk.
pub fn entry_name(path: &Path) -> String {
    if let Some(title) = project_title(path) {
        return title;
    }
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn project_title(path: &Path) -> Option<String> {
    use std::sync::{Mutex, OnceLock};
    let dir = if path.is_dir() {
        path.to_path_buf()
    } else {
        path.parent()?.to_path_buf()
    };
    static TITLES: OnceLock<Mutex<std::collections::HashMap<PathBuf, Option<String>>>> =
        OnceLock::new();
    let titles = TITLES.get_or_init(|| Mutex::new(std::collections::HashMap::new()));
    if let Ok(map) = titles.lock()
        && let Some(hit) = map.get(&dir)
    {
        return hit.clone();
    }
    let title = std::fs::read_to_string(dir.join("project.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| {
            v.get("title")
                .and_then(|t| t.as_str())
                .map(|s| s.trim().to_string())
        })
        .filter(|t| !t.is_empty());
    if let Ok(mut map) = titles.lock() {
        map.insert(dir, title.clone());
    }
    title
}

/// The lighter re-encode of `video` (Muivly's "Lighten" shape):
/// `library/light/<stem>.mp4`. The original is never modified or
/// deleted — the light copy is a separate file the studio may play
/// instead when `use_light_copies` is on. Missing = no light copy.
pub fn light_path_for(video: &Path) -> PathBuf {
    let stem = video
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "wallpaper".into());
    library_dir().join("light").join(format!("{stem}.mp4"))
}

pub fn light_copy_exists(video: &Path) -> bool {
    light_path_for(video).is_file()
}

/// A copy is only playable when its pixels are square: scaling an odd source
/// (4096x2730 -> 1920x1280) can keep a non-1:1 SAR such as 4096:4095, which
/// the engine decoder refuses. Copies made before `setsar=1` therefore do
/// not count as present and get remade.
pub fn light_copy_is_playable(dst: &Path) -> bool {
    if !dst.is_file() {
        return false;
    }
    let mut cmd = std::process::Command::new(crate::ffmpeg::tool("ffprobe"));
    hide_console(&mut cmd);
    let out = cmd
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=sample_aspect_ratio",
            "-of",
            "default=nw=1:nk=1",
        ])
        .arg(dst)
        .output();
    match out {
        Ok(o) if o.status.success() => {
            let sar = String::from_utf8_lossy(&o.stdout).trim().to_string();
            // Square sources report 1:1 or no entry at all (N/A).
            sar.is_empty() || sar == "1:1" || sar == "N/A" || sar == "0:1"
        }
        // No answer from ffprobe: assume the copy is fine rather than
        // churning an encode on every apply.
        _ => true,
    }
}

/// A light copy exists and will actually play.
pub fn light_copy_ready(video: &Path) -> bool {
    let dst = light_path_for(video);
    dst.is_file() && light_copy_is_playable(&dst)
}

/// The file the engine should actually play for `video`: the light
/// copy when the user opted in and one exists, else the original.
pub fn playable_path(video: &Path, use_light: bool) -> PathBuf {
    // Only the studio's own library gets a light copy; connected Wallpaper
    // Engine entries play where they live.
    if use_light && in_library(video) {
        let light = light_path_for(video);
        if light.is_file() && light_copy_is_playable(&light) {
            return light;
        }
    }
    video.to_path_buf()
}

/// The original library video a path points at: a light copy
/// (`library/light/<name>.mp4`) resolves to `library/<name>.mp4`;
/// anything else is returned unchanged. Layouts are keyed by the
/// original, so a light copy and its source share one widget layout —
/// without this the live layout lookup missed when Lighten was playing
/// the copy and the studio fell back to General (and sent its empty
/// widget doc over the wallpaper's real one).
pub fn light_source(video: &Path) -> PathBuf {
    let light = library_dir().join("light");
    let is_light = match (video.parent(), std::fs::canonicalize(&light).ok()) {
        (Some(parent), Some(lp)) => std::fs::canonicalize(parent)
            .map(|p| p.to_string_lossy().eq_ignore_ascii_case(&lp.to_string_lossy()))
            .unwrap_or(false),
        _ => false,
    };
    if is_light {
        if let Some(name) = video.file_name() {
            return library_dir().join(name);
        }
    }
    video.to_path_buf()
}

/// Encoder for a Lighten copy.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LightenCodec {
    H264,
    Hevc,
    Av1,
}

impl LightenCodec {
    pub fn parse(name: &str) -> Self {
        match name {
            "hevc" => Self::Hevc,
            "av1" => Self::Av1,
            _ => Self::H264,
        }
    }
}

/// Encoder effort: how much time the encode may spend to save bytes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LightenSpeed {
    Fast,
    Balanced,
    Smaller,
}

/// What a Lighten encode should look like: every knob is the user's call
/// (Preferences > Lighter copies), none of them is fixed in the encoder.
#[derive(Clone, Copy, Debug)]
pub struct LightenOpts {
    /// Scale so the width is at most this; 0 keeps the source size.
    pub max_width: u32,
    pub codec: LightenCodec,
    /// Quality (CRF, clamped per codec in `encode_light_tmp`).
    pub crf: u32,
    pub speed: LightenSpeed,
    /// x264 `-tune animation` (H.264 only): cleaner lines and gradients.
    pub tune_animation: bool,
    /// Drop frames above this rate (None = keep the source rate).
    pub fps_cap: Option<u32>,
    /// Drop the audio track instead of copying it.
    pub drop_audio: bool,
    /// Light temporal denoise before scaling: smaller files on grainy clips.
    pub denoise: bool,
    /// 10-bit encode (HEVC/AV1 only): smoother gradients, less banding.
    pub ten_bit: bool,
}

impl Default for LightenOpts {
    fn default() -> Self {
        Self {
            max_width: 1920,
            codec: LightenCodec::H264,
            crf: 20,
            speed: LightenSpeed::Balanced,
            tune_animation: true,
            fps_cap: None,
            drop_audio: false,
            denoise: false,
            ten_bit: false,
        }
    }
}

/// Encode `src` to the light temp beside its destination and return the
/// temp path. One reference frame keeps the decoder's picture-buffer floor
/// at one frame, which is where most of Lighten's memory saving comes from.
/// Codec, CRF, effort, filters and audio all come from `opts` (the user's
/// choices in Preferences); CRF is clamped to each codec's sane range.
/// `progress` receives 0..=100 while ffmpeg runs. Publishing is the caller's
/// job: when the destination is the file currently playing, the engine must
/// stop first (see `publish_light_tmp`).
pub fn encode_light_tmp(
    src: &Path,
    opts: LightenOpts,
    progress: &std::sync::atomic::AtomicU32,
) -> Result<PathBuf, String> {
    use std::sync::atomic::Ordering;
    let dst = light_path_for(src);
    std::fs::create_dir_all(dst.parent().expect("light dir")).map_err(|e| e.to_string())?;
    let tmp = {
        let stem = dst
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "wallpaper".into());
        dst.with_file_name(format!("{stem}.light-tmp.mp4"))
    };
    let _ = std::fs::remove_file(&tmp);
    progress.store(0, Ordering::Relaxed);
    let probe = probe_media(src);
    let total_secs = probe.duration;
    let source_fps = probe.fps;
    let mut filters: Vec<String> = Vec::new();
    if opts.denoise {
        filters.push("hqdn3d=2:1.5:4:3".into());
    }
    if opts.max_width > 0 {
        let w = opts.max_width.clamp(640, 7680);
        filters.push(format!("scale='min({w},iw)':-2"));
    }
    if let (Some(cap), Some(fps)) = (opts.fps_cap, source_fps) {
        // Only when the source really runs faster: fps=N would duplicate
        // frames of a slower clip and make the file bigger.
        if cap > 0 && fps > f64::from(cap) + 0.5 {
            filters.push(format!("fps={cap}"));
        }
    }
    // Odd sources (4096x2730 scaled to 1920x1280) keep a non-1:1 SAR when
    // only one side is scaled, and the engine decoder refuses non-square
    // pixels; force square pixels so a light copy always plays.
    filters.push("setsar=1".into());
    let vf = filters.join(",");
    let mut cmd = std::process::Command::new(crate::ffmpeg::tool("ffmpeg"));
    cmd.args([
        "-y", "-hide_banner", "-loglevel", "error", "-nostats", "-progress", "pipe:1", "-i",
    ])
    .arg(src);
    if !vf.is_empty() {
        cmd.args(["-vf", &vf]);
    }
    let (crf_min, crf_max) = match opts.codec {
        LightenCodec::H264 => (14, 32),
        LightenCodec::Hevc => (16, 36),
        LightenCodec::Av1 => (20, 50),
    };
    let crf = opts.crf.clamp(crf_min, crf_max).to_string();
    let threads = this_encode_threads();
    let thread_count = threads.to_string();
    match opts.codec {
        LightenCodec::H264 => {
            let preset = match opts.speed {
                LightenSpeed::Fast => "medium",
                LightenSpeed::Balanced => "slow",
                LightenSpeed::Smaller => "slower",
            };
            cmd.args([
                "-c:v", "libx264", "-preset", preset, "-crf", &crf, "-refs", "1", "-threads",
                &thread_count, "-pix_fmt", "yuv420p",
            ]);
            if opts.tune_animation {
                cmd.args(["-tune", "animation"]);
            }
        }
        LightenCodec::Hevc => {
            let preset = match opts.speed {
                LightenSpeed::Fast => "fast",
                LightenSpeed::Balanced => "medium",
                LightenSpeed::Smaller => "slow",
            };
            let pix = if opts.ten_bit { "yuv420p10le" } else { "yuv420p" };
            // rc-lookahead=20: smaller files than x265's slow-preset default
            // lookahead on this footage and ~130 MB less working memory
            // (measured: 5.50 vs 5.60 MB, 1637 vs 1767 MB peak on a 2560-wide
            // 10-bit clip); fast preset stays light and is left as is.
            let params = match opts.speed {
                LightenSpeed::Fast => format!("log-level=error:ref=1:pools={threads}"),
                _ => format!("log-level=error:ref=1:rc-lookahead=20:pools={threads}"),
            };
            cmd.args([
                "-c:v", "libx265", "-preset", preset, "-crf", &crf, "-x265-params",
                &params, "-pix_fmt", pix,
            ]);
        }
        LightenCodec::Av1 => {
            let preset = match opts.speed {
                LightenSpeed::Fast => "8",
                LightenSpeed::Balanced => "6",
                LightenSpeed::Smaller => "4",
            };
            let pix = if opts.ten_bit { "yuv420p10le" } else { "yuv420p" };
            let lp = format!("lp={threads}");
            cmd.args([
                "-c:v", "libsvtav1", "-preset", preset, "-crf", &crf, "-svtav1-params", &lp,
                "-pix_fmt", pix,
            ]);
        }
    }
    if opts.drop_audio {
        cmd.arg("-an");
    } else {
        cmd.args(["-c:a", "copy"]);
    }
    cmd.args(["-movflags", "+faststart"])
        .arg(&tmp)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    hide_console_low_priority(&mut cmd);
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("ffmpeg not found ({e}). Install it, or add it to PATH."))?;
    // Drain stderr on its own thread so a chatty ffmpeg can never block on a full pipe.
    let stderr_pipe = child.stderr.take();
    let stderr_thread = std::thread::spawn(move || {
        use std::io::Read;
        let mut text = String::new();
        if let Some(mut pipe) = stderr_pipe {
            let _ = pipe.read_to_string(&mut text);
        }
        text
    });
    if let Some(stdout) = child.stdout.take() {
        use std::io::BufRead;
        let mut reader = std::io::BufReader::new(stdout);
        let mut line = String::new();
        loop {
            line.clear();
            match reader.read_line(&mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    let trimmed = line.trim();
                    if trimmed == "progress=end" {
                        progress.store(100, Ordering::Relaxed);
                    } else if let Some((key, value)) = trimmed.split_once('=') {
                        if key == "out_time_us" || key == "out_time_ms" {
                            if let (Ok(us), Some(total)) = (value.parse::<i64>(), total_secs) {
                                let done = us as f64 / 1_000_000.0;
                                let pct = ((done / total) * 100.0).clamp(0.0, 100.0) as u32;
                                // Monotonic: a stray timestamp never pulls the bar back.
                                let prev = progress.load(Ordering::Relaxed);
                                progress.store(prev.max(pct), Ordering::Relaxed);
                            }
                        }
                    }
                }
            }
        }
    }
    let status = child.wait();
    let stderr_text = stderr_thread.join().unwrap_or_default();
    let ok = matches!(&status, Ok(s) if s.success());
    if ok && tmp.is_file() {
        progress.store(100, Ordering::Relaxed);
        Ok(tmp)
    } else {
        let _ = std::fs::remove_file(&tmp);
        let tail = stderr_text
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("")
            .trim();
        let status = status
            .map(|s| s.to_string())
            .unwrap_or_else(|e| e.to_string());
        if tail.is_empty() {
            Err(format!("ffmpeg failed (exit {status})"))
        } else {
            Err(format!("ffmpeg failed (exit {status}): {tail}"))
        }
    }
}

/// What `probe_media` could read from the file.
struct MediaProbe {
    duration: Option<f64>,
    fps: Option<f64>,
    width: Option<u32>,
    height: Option<u32>,
}

/// Everything the Lighter copies estimate needs from the source file.
#[derive(Clone, Copy, Debug)]
pub struct LightMeta {
    pub duration: f64,
    pub fps: f64,
    pub width: u32,
    pub height: u32,
}

/// Probes a video for the estimate shown above the Lighten controls.
/// `None` when ffprobe is missing or the file does not report all four.
pub fn probe_light_meta(path: &Path) -> Option<LightMeta> {
    let m = probe_media(path);
    Some(LightMeta {
        duration: m.duration?,
        fps: m.fps?,
        width: m.width?,
        height: m.height?,
    })
}

/// Rough predicted result of a Lighten encode: size, output frame and a
/// time guess. Not a promise — it is calibrated from the library
/// benchmarks (H.264 slow CRF 20 tune animation measured 0.044-0.136
/// bits per pixel per frame at 1080p; 0.075 is the middle).
#[derive(Clone, Copy, Debug)]
pub struct LightEstimate {
    pub bytes: f64,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub encode_secs: f64,
}

pub fn estimate_light_copy(opts: &LightenOpts, meta: &LightMeta) -> LightEstimate {
    let out_w = if opts.max_width == 0 {
        meta.width
    } else {
        meta.width.min(opts.max_width)
    };
    let scale = f64::from(out_w) / f64::from(meta.width.max(1));
    let out_h = (((f64::from(meta.height) * scale) / 2.0).round() * 2.0).max(2.0) as u32;
    let out_fps = match opts.fps_cap {
        Some(cap) if cap > 0 && meta.fps > f64::from(cap) + 0.5 => f64::from(cap),
        _ => meta.fps.max(1.0),
    };
    let mut bpp = 0.075_f64;
    let (default_crf, crf_step) = match opts.codec {
        LightenCodec::H264 => (20_i32, 0.88_f64),
        LightenCodec::Hevc => {
            bpp *= 0.50;
            (24, 0.90)
        }
        LightenCodec::Av1 => {
            bpp *= 0.40;
            (34, 0.92)
        }
    };
    let crf = opts.crf.clamp(14, 50) as i32;
    bpp *= crf_step.powi(crf - default_crf);
    bpp *= match opts.speed {
        LightenSpeed::Fast => 1.20,
        LightenSpeed::Balanced => 1.0,
        LightenSpeed::Smaller => 0.95,
    };
    if opts.codec == LightenCodec::H264 && !opts.tune_animation {
        bpp *= 1.10;
    }
    if opts.denoise {
        bpp *= 0.94;
    }
    if opts.ten_bit {
        bpp *= 0.98;
    }
    if out_fps < meta.fps {
        bpp *= (out_fps / meta.fps).powf(0.25);
    }
    if opts.drop_audio {
        bpp *= 0.97;
    }
    let bytes = bpp * f64::from(out_w) * f64::from(out_h) * out_fps * meta.duration / 8.0;
    // Encode speed in pixels per second (measured around 1080p on this
    // machine: x264 slow ~55 Mpx/s, x265 medium ~50, x265 slow ~15,
    // SVT-AV1 preset 6 ~45; the rest are extrapolated).
    let mpx_per_s = match (opts.codec, opts.speed) {
        (LightenCodec::H264, LightenSpeed::Fast) => 70.0,
        (LightenCodec::H264, LightenSpeed::Balanced) => 55.0,
        (LightenCodec::H264, LightenSpeed::Smaller) => 38.0,
        (LightenCodec::Hevc, LightenSpeed::Fast) => 55.0,
        (LightenCodec::Hevc, LightenSpeed::Balanced) => 48.0,
        (LightenCodec::Hevc, LightenSpeed::Smaller) => 15.0,
        (LightenCodec::Av1, LightenSpeed::Fast) => 60.0,
        (LightenCodec::Av1, LightenSpeed::Balanced) => 40.0,
        (LightenCodec::Av1, LightenSpeed::Smaller) => 8.0,
    };
    let frames = meta.duration * out_fps;
    let encode_secs = 1.5 + f64::from(out_w) * f64::from(out_h) * frames / (mpx_per_s * 1_000_000.0);
    LightEstimate {
        bytes,
        width: out_w,
        height: out_h,
        fps: out_fps,
        encode_secs,
    }
}

/// Video duration (seconds), source frame rate, width and height via
/// `ffprobe`, for the encode progress bar, the fps-cap check and the
/// size estimate. Each field is `None` when ffprobe is missing or the
/// file does not report it — the bar then sits at 0 until ffmpeg
/// finishes, and no fps filter is added.
fn probe_media(path: &Path) -> MediaProbe {
    let mut out = MediaProbe {
        duration: None,
        fps: None,
        width: None,
        height: None,
    };
    let mut cmd = std::process::Command::new(crate::ffmpeg::tool("ffprobe"));
    cmd.args([
        "-v",
        "error",
        "-select_streams",
        "v:0",
        "-show_entries",
        "stream=r_frame_rate,width,height:format=duration",
        "-of",
        "default=noprint_wrappers=1",
    ])
    .arg(path)
    .stdin(std::process::Stdio::null())
    .stdout(std::process::Stdio::piped())
    .stderr(std::process::Stdio::null());
    hide_console(&mut cmd);
    let Ok(raw) = cmd.output() else {
        return out;
    };
    let text = String::from_utf8_lossy(&raw.stdout);
    for line in text.lines() {
        let Some((key, value)) = line.trim().split_once('=') else {
            continue;
        };
        let value = value.trim();
        match key {
            "duration" => {
                out.duration = value
                    .parse::<f64>()
                    .ok()
                    .filter(|d| d.is_finite() && *d > 0.0);
            }
            "r_frame_rate" => {
                out.fps = value.split_once('/').and_then(|(num, den)| {
                    let num = num.parse::<f64>().ok()?;
                    let den = den.parse::<f64>().ok()?;
                    (num > 0.0 && den > 0.0).then_some(num / den)
                });
            }
            "width" => out.width = value.parse::<u32>().ok().filter(|w| *w > 0),
            "height" => out.height = value.parse::<u32>().ok().filter(|h| *h > 0),
            _ => {}
        }
    }
    out
}

/// A console child of this GUI app would flash its own terminal window;
/// ffmpeg/ffprobe run headless with CREATE_NO_WINDOW.
fn hide_console(cmd: &mut std::process::Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    #[cfg(not(windows))]
    let _ = cmd;
}

/// An encode is background work: no console window, and BELOW_NORMAL_PRIORITY_CLASS so the
/// window the user is working in keeps the CPU over a re-encode that runs for a minute.
fn hide_console_low_priority(cmd: &mut std::process::Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000 | 0x0000_4000);
    }
    #[cfg(not(windows))]
    let _ = cmd;
}

/// How many threads a Lighter copy encode may use: half the logical cores, at least one, so
/// the machine stays usable while ffmpeg runs (libx264 takes `-threads`, x265 `pools=` in
/// its params, SVT-AV1 `lp=` in its params; x265 ignores ffmpeg's `-threads`).
pub fn encode_threads(cores: usize) -> usize {
    (cores / 2).max(1)
}

fn this_encode_threads() -> usize {
    encode_threads(std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2))
}

/// Logical processor count of this PC (at least one), so an engine CPU reading in percent
/// of one core can be shown as a share of the whole machine.
pub fn pc_cores() -> usize {
    std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1)
}

/// Installed physical memory in bytes, or 0 when the platform does not say (non-Windows).
pub fn pc_total_ram_bytes() -> u64 {
    #[cfg(windows)]
    {
        #[repr(C)]
        struct MemoryStatusEx {
            length: u32,
            memory_load: u32,
            total_phys: u64,
            avail_phys: u64,
            total_page_file: u64,
            avail_page_file: u64,
            total_virtual: u64,
            avail_virtual: u64,
            avail_extended_virtual: u64,
        }
        unsafe extern "system" {
            fn GlobalMemoryStatusEx(buffer: *mut MemoryStatusEx) -> i32;
        }
        let mut status = MemoryStatusEx {
            length: std::mem::size_of::<MemoryStatusEx>() as u32,
            memory_load: 0,
            total_phys: 0,
            avail_phys: 0,
            total_page_file: 0,
            avail_page_file: 0,
            total_virtual: 0,
            avail_virtual: 0,
            avail_extended_virtual: 0,
        };
        if unsafe { GlobalMemoryStatusEx(&mut status) } != 0 {
            status.total_phys
        } else {
            0
        }
    }
    #[cfg(not(windows))]
    {
        0
    }
}

pub fn publish_light_tmp(tmp: &Path, dst: &Path) -> Result<PathBuf, String> {
    let mut last_err = None;
    for _ in 0..20 {
        match std::fs::rename(tmp, dst) {
            Ok(()) => return Ok(dst.to_path_buf()),
            Err(e) => {
                last_err = Some(e);
                std::thread::sleep(std::time::Duration::from_millis(250));
            }
        }
    }
    Err(format!(
        "Couldn't install the new light copy ({}). Is the wallpaper still playing it?",
        last_err.map(|e| e.to_string()).unwrap_or_default()
    ))
}

pub fn make_light_copy(src: &Path, opts: LightenOpts) -> Result<PathBuf, String> {
    let dst = light_path_for(src);
    let tmp = encode_light_tmp(src, opts, &std::sync::atomic::AtomicU32::new(0))?;
    publish_light_tmp(&tmp, &dst)
}

/// The poster the engine should use for `video`: the generated PNG beside the
/// library when present, else the video path itself (always a real file).
pub fn poster_path_for(video: &Path) -> String {
    if is_shader(video) {
        // Runs on the interface thread too, so it never has the engine draw a missing picture.
        let poster = poster_path(video);
        let picture = if poster.is_file() { &poster } else { video };
        return picture.to_string_lossy().into_owned();
    }
    if matches!(media_kind(video), "web" | "scene") {
        return poster_for(video).unwrap_or_else(|_| video.to_string_lossy().into_owned());
    }
    if media_kind(video) != "video" {
        return video.to_string_lossy().into_owned();
    }
    let poster = poster_path(video);
    if poster.is_file() {
        poster.to_string_lossy().into_owned()
    } else {
        video.to_string_lossy().into_owned()
    }
}

/// The engine validates playlist items against `Library/library.json`
/// (path/bytes/revision, revision = FILETIME last-write as a decimal string).
/// Nothing else writes that file, so the studio — which owns the scan — maintains it.
pub fn sync_library_json(videos: &[PathBuf]) {
    const FILETIME_EPOCH_OFFSET_100NS: u64 = 116_444_736_000_000_000;
    let mut items = Vec::with_capacity(videos.len());
    for p in videos {
        let Ok(meta) = std::fs::metadata(p) else { continue };
        let revision = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| (d.as_nanos() / 100 + FILETIME_EPOCH_OFFSET_100NS as u128).to_string())
            .unwrap_or_default();
        items.push(serde_json::json!({
            "path": p.to_string_lossy(),
            "bytes": meta.len(),
            "revision": revision,
            "kind": media_kind(p),
            // validate_assignment absolutizes the poster unconditionally, so it
            // must be a real path: the generated poster when we have one, else the video
            "poster": poster_path_for(p),
        }));
    }
    let dir = dir().join("Library");
    let _ = std::fs::create_dir_all(&dir);
    let doc = serde_json::json!({ "items": items });
    if let Ok(text) = serde_json::to_string_pretty(&doc) {
        let _ = std::fs::write(dir.join("library.json"), text);
    }
}

/// Per-wallpaper playback look: fit, speed and the five visual sliders,
/// keyed by the canonical wallpaper path. Saved on Apply, loaded when that
/// wallpaper is selected, removed by Reset properties.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct WallpaperProps {
    #[serde(default)]
    pub fit: Option<String>,
    #[serde(default)]
    pub speed: Option<f64>,
    #[serde(default)]
    pub visual: Option<[f64; 5]>,
}

#[derive(Serialize, Deserialize, Default)]
struct WallpaperPropsFile {
    #[serde(default)]
    schema: u32,
    #[serde(default)]
    props: std::collections::BTreeMap<String, WallpaperProps>,
}

pub fn load_wallpaper_props() -> std::collections::BTreeMap<String, WallpaperProps> {
    let path = dir().join("wallpaper-props.json");
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Default::default();
    };
    serde_json::from_str::<WallpaperPropsFile>(&text)
        .map(|f| f.props)
        .unwrap_or_default()
}

pub fn save_wallpaper_props(props: &std::collections::BTreeMap<String, WallpaperProps>) {
    let file = WallpaperPropsFile {
        schema: 1,
        props: props.clone(),
    };
    let _ = std::fs::create_dir_all(dir());
    if let Ok(text) = serde_json::to_string_pretty(&file) {
        let _ = std::fs::write(dir().join("wallpaper-props.json"), text);
    }
}

pub fn this_secs(secs: u32) -> String {
    if secs >= 3600 {
        format!("{:.0}h", secs as f64 / 3600.0)
    } else if secs >= 60 {
        format!("{}m", secs / 60)
    } else {
        format!("{secs}s")
    }
}

/// One playlist as stored in `playlists.json` — the exact document the engine's
/// `playlists::load_playlists` reads (id/name/items/seconds/shuffle/loop), so the studio
/// edits the same file the runtime rotates from.
#[derive(Clone)]
pub struct PlaylistDoc {
    pub id: String,
    pub name: String,
    pub items: Vec<PathBuf>,
    pub seconds: u32,
    pub shuffle: bool,
    pub looped: bool,
}

pub fn load_playlists() -> Vec<PlaylistDoc> {
    let file = dir().join("playlists.json");
    let Ok(text) = std::fs::read_to_string(&file) else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
        return Vec::new();
    };
    let Some(array) = value.as_array() else {
        return Vec::new();
    };
    array
        .iter()
        .filter_map(|item| {
            Some(PlaylistDoc {
                id: item.get("id")?.as_str()?.to_string(),
                name: item.get("name")?.as_str()?.to_string(),
                items: item
                    .get("items")?
                    .as_array()?
                    .iter()
                    .filter_map(|p| p.as_str().map(PathBuf::from))
                    .collect(),
                seconds: item.get("seconds").and_then(|v| v.as_u64()).unwrap_or(60) as u32,
                shuffle: item.get("shuffle").and_then(|v| v.as_bool()).unwrap_or(false),
                looped: item.get("loop").and_then(|v| v.as_bool()).unwrap_or(true),
            })
        })
        .collect()
}

pub fn save_playlists(lists: &[PlaylistDoc]) {
    let array: Vec<serde_json::Value> = lists
        .iter()
        .map(|pl| {
            serde_json::json!({
                "id": pl.id,
                "name": pl.name,
                "items": pl.items.iter().map(|p| p.to_string_lossy().into_owned()).collect::<Vec<_>>(),
                "seconds": pl.seconds,
                "shuffle": pl.shuffle,
                "loop": pl.looped,
            })
        })
        .collect();
    let _ = std::fs::write(
        dir().join("playlists.json"),
        serde_json::to_string_pretty(&serde_json::Value::Array(array)).unwrap_or_default(),
    );
}

/// Shows a folder in File Explorer, or the folder a file is in with that file selected.
pub fn open_folder(path: &Path) {
    use std::os::windows::process::CommandExt;
    let mut explorer = Command::new("explorer.exe");
    if path.is_file() {
        // Given only a file, Explorer opens it in its own program. The quotes belong after the
        // comma, which `arg` would not do.
        explorer.raw_arg(format!("/select,\"{}\"", path.display()));
    } else if path.is_dir() {
        explorer.arg(path);
    } else {
        // Gone since the last look. Explorer would open some other folder.
        explorer.arg(library_dir());
    }
    let _ = explorer.spawn();
}

/// User-starred favorites (`%LOCALAPPDATA%\RustyWallpaper\favorites.json`):
/// a plain array of wallpaper paths, studio-owned (the engine's
/// `recent.json` stays the "Recent" pill's data, not this star).
pub fn favorite_paths() -> Vec<PathBuf> {
    std::fs::read_to_string(dir().join("favorites.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| {
            v.as_array().map(|rows| {
                rows.iter()
                    .filter_map(|r| r.as_str())
                    .map(PathBuf::from)
                    .collect()
            })
        })
        .unwrap_or_default()
}

pub fn save_favorite_paths(paths: &[PathBuf]) {
    let _ = std::fs::create_dir_all(dir());
    let text = serde_json::to_string_pretty(
        &paths
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect::<Vec<_>>(),
    )
    .unwrap_or_default();
    let _ = std::fs::write(dir().join("favorites.json"), text);
}

/// The library kind label for a path (frame-rust's Type filter / chip):
/// "Video" for the engine's formats, "Image" for stills (poster files
/// also count as library entries once animated thumbs land).
pub fn library_kind(path: &Path) -> &'static str {
    if path.is_dir() {
        return if is_scene_project_dir(path) { "Scene" } else { "Web" };
    }
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .as_deref()
    {
        Some("mp4" | "webm" | "mkv" | "mov" | "m4v" | "avi" | "wmv") => "Video",
        Some("gif") => "GIF",
        Some("png" | "jpg" | "jpeg" | "webp" | "bmp") => "Image",
        Some("html" | "htm") => "Web",
        Some("glsl" | "frag") => "Shader",
        _ => "Video",
    }
}

/// The short badge a library tile wears: "Video", "Scene", "Web", "GIF",
/// "Image". Uses the engine's own kind (`media_kind`), so a scene folder or
/// `.pkg` reads Scene and a web folder reads Web instead of "Video".
pub fn kind_badge(path: &Path) -> &'static str {
    match media_kind(path) {
        "video" => "Video",
        "image" => "Image",
        "gif" => "GIF",
        "web" => "Web",
        "scene" if is_shader(path) => "Shader",
        "scene" => "Scene",
        _ => "Video",
    }
}

/// One quality preset: the fps cap, visual vector and quality dials
/// (render scale, battery cap, buffered frames, preload) it applies.
/// The engine knows no preset names — applying one writes these into
/// `Settings` and the normal Apply sends them. Internal names stay
/// `low/medium/high/ultra` so existing `settings.json` keeps working;
/// the labels read Battery Saver / Balanced / Smooth / Max Quality.
pub struct QualityPreset {
    pub name: &'static str,
    pub label: &'static str,
    pub fps: Option<u32>,
    pub visual: [f64; 5],
    pub render_scale_pct: u32,
    pub battery_fps_cap: u32,
    pub buffered_frames: u32,
    pub preload_neighbors: bool,
    pub blurb: &'static str,
}

pub const QUALITY_PRESETS: &[QualityPreset] = &[
    QualityPreset {
        name: "low",
        label: "Battery Saver",
        fps: Some(15),
        visual: [-10.0, -5.0, 0.0, 0.0, 0.0],
        render_scale_pct: 75,
        battery_fps_cap: 15,
        buffered_frames: 1,
        preload_neighbors: false,
        blurb: "15 FPS · 75% render · least RAM",
    },
    QualityPreset {
        name: "medium",
        label: "Balanced",
        fps: Some(30),
        visual: [-5.0, 0.0, 5.0, 0.0, 0.0],
        render_scale_pct: 100,
        battery_fps_cap: 24,
        buffered_frames: 2,
        preload_neighbors: true,
        blurb: "30 FPS · full render · 2 waiting frames",
    },
    QualityPreset {
        name: "high",
        label: "Smooth",
        fps: Some(30),
        visual: [0.0, 0.0, 0.0, 0.0, 0.0],
        render_scale_pct: 100,
        battery_fps_cap: 0,
        buffered_frames: 4,
        preload_neighbors: true,
        blurb: "30 FPS · native picture · 4 waiting frames",
    },
    QualityPreset {
        name: "ultra",
        label: "Max Quality",
        fps: None,
        visual: [5.0, 5.0, 10.0, 0.0, 5.0],
        render_scale_pct: 100,
        battery_fps_cap: 0,
        buffered_frames: 4,
        preload_neighbors: true,
        blurb: "Uncapped · boosted colour and sharpness",
    },
];

/// The quality preset this PC's engine tier supports: modern gets Smooth,
/// standard Balanced, legacy Battery Saver; a governor that already had to
/// step down (level 2+) drops one step so the preset matches what the
/// engine is quietly doing anyway.
pub fn recommended_preset(tier: &str, governor_level: u64) -> &'static str {
    let base = match tier {
        "legacy" => "low",
        "standard" => "medium",
        _ => "high",
    };
    if governor_level >= 2 {
        match base {
            "high" => "medium",
            "medium" => "low",
            other => other,
        }
    } else {
        base
    }
}

pub fn quality_preset(name: &str) -> &'static QualityPreset {
    QUALITY_PRESETS
        .iter()
        .find(|q| q.name == name)
        .unwrap_or(&QUALITY_PRESETS[2])
}

/// The paths the engine recorded in `recent.json` (the library's Favorites pill).
pub fn recent_paths() -> Vec<PathBuf> {
    std::fs::read_to_string(dir().join("recent.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| {
            v.as_array().map(|rows| {
                rows.iter()
                    .filter_map(|r| r.get("path").and_then(|p| p.as_str()))
                    .map(PathBuf::from)
                    .collect()
            })
        })
        .unwrap_or_default()
}

pub fn file_name(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string())
}

/// Middle-truncates a long file name to `max` chars, keeping the head and
/// the tail (extension + resolution suffix) visible: WE/frame-rust
/// head-truncate (`anime-girl-by-the…`), which hides exactly the part
/// that distinguishes same-prefixed downloads.
pub fn middle_truncate(name: &str, max: usize) -> String {
    let chars: Vec<char> = name.chars().collect();
    if chars.len() <= max || max < 8 {
        return name.to_string();
    }
    let head = (max - 1) / 2;
    let tail = max - 1 - head;
    let mut out: String = chars[..head].iter().collect();
    out.push('…');
    out.extend(&chars[chars.len() - tail..]);
    out
}

/// The studio's own settings (`%LOCALAPPDATA%\RustyWallpaper\settings.json`), handed to the
/// engine on Apply: speed, transition, fps cap and pause rules.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Settings {
    #[serde(default = "one")]
    pub speed: f64,
    #[serde(default = "half_second")]
    pub transition_ms: u64,
    /// "fade" (engine crossfade) or "circle" (hyprpaper's circle reveal)
    #[serde(default = "fade")]
    pub transition: String,
    #[serde(default)]
    pub max_fps: Option<u32>,
    #[serde(default)]
    pub pause_apps: Vec<String>,
    #[serde(default = "yes")]
    pub pause_fullscreen: bool,
    /// The Adjust tab: brightness, contrast, saturation, hue, sharpness (-100..=100)
    #[serde(default)]
    pub visual: [f64; 5],
    /// Inspector TARGET combo: "all" displays or "primary" only (studio-side, persisted)
    #[serde(default = "all_displays")]
    pub target: String,
    /// Inspector MONITOR MODE combo: "per-monitor" or "span" (sent to the engine)
    #[serde(default = "per_monitor")]
    pub monitor_mode: String,
    /// Audio: mute the wallpaper when another app is playing audio
    #[serde(default = "yes")]
    pub audio_mute_other: bool,
    /// Audio: mute the wallpaper while a fullscreen app runs
    #[serde(default = "yes")]
    pub audio_mute_fullscreen: bool,
    /// Behavior: what happens on focus loss (`keep` | `pause`)
    #[serde(default = "keep_str")]
    pub focus_mode: String,
    /// Behavior: what happens when covered by other windows (`keep` | `pause`)
    #[serde(default = "pause_str")]
    pub covered_mode: String,
    /// Behavior: fullscreen mode is 3-way in the engine (`pause` | `keep` | `release`);
    /// the bool above is the on/off face. Fullscreen selects the mode itself.
    #[serde(default = "pause_str")]
    pub fullscreen_mode: String,
    /// Behavior: power policy (`normal` | `reduce` | `pause`)
    #[serde(default = "reduce_str")]
    pub power_mode: String,
    /// Behavior: adaptive governor (`auto` | `quality` | `eco`)
    #[serde(default = "auto_str")]
    pub adaptive_mode: String,
    /// Playback quality: render-scale ceiling percent (50/60/70/75/85/100)
    #[serde(default = "hundred_u32")]
    pub render_scale_pct: u32,
    /// Playback quality: fps cap used while conserving power (0 = none)
    #[serde(default)]
    pub battery_fps_cap: u32,
    /// Playback quality: decoded frames kept ready per output (1|2|3|4)
    #[serde(default = "four_u32")]
    pub buffered_frames: u32,
    /// Playback quality: preload playlist/library neighbours
    #[serde(default = "yes")]
    pub preload_neighbors: bool,
    /// Playback quality: return memory when paused/stopped
    #[serde(default = "yes")]
    pub trim_on_pause: bool,
    /// Playback quality: only the primary display builds a presenter
    /// (others untouched). Empty/false = every display. Sent as
    /// behavior.only_output = "primary".
    #[serde(default)]
    pub single_output: bool,
    /// Behavior: global hotkeys master switch (the four bindings below)
    #[serde(default)]
    pub hotkeys: bool,
    /// Selector shortcut (`Win+T` default, `Ctrl+Alt+W` also always lives).
    /// Studio-side only: never enters the engine doc. Empty = defaults.
    #[serde(default)]
    pub hotkey_selector: String,
    #[serde(default)]
    pub hotkey_pause: String,
    #[serde(default)]
    pub hotkey_mute: String,
    #[serde(default)]
    pub hotkey_next: String,
    #[serde(default)]
    pub hotkey_prev: String,
    /// Behavior: day/night auto-switch (`off` | `theme` | `schedule`) + bounds
    #[serde(default = "off_str")]
    pub auto_switch_mode: String,
    #[serde(default)]
    pub day_path: String,
    #[serde(default)]
    pub day_poster: String,
    #[serde(default)]
    pub night_path: String,
    #[serde(default)]
    pub night_poster: String,
    #[serde(default = "day_hour_default")]
    pub day_hour: u32,
    #[serde(default = "night_hour_default")]
    pub night_hour: u32,
    /// Behavior: start with Windows (engine startup task, queried live)
    #[serde(default)]
    pub start_with_windows: bool,
    /// Behavior: the user switched Start with Windows off here. Apply turns
    /// autostart on once so a reboot lands with the wallpaper (issue #5), but
    /// it never overrides an explicit off.
    #[serde(default)]
    pub autostart_declined: bool,
    /// Appearance: accent colour as `#RRGGBB`; empty = the house teal
    /// (dark `#2DD4BF`, light `#0F766E`). Studio-side only; never sent
    /// to the engine. Drives `Palette` accent + the recolored brand mark.
    #[serde(default)]
    pub accent_color: String,
    /// Appearance: UI font family; empty = RustyFiles' default story
    /// (Segoe UI Variable Text when installed, else Segoe UI / system).
    /// `Inal Sans` names the bundled faces in `src/ui_font.rs`.
    #[serde(default)]
    pub font_family: String,
    /// Appearance: UI text size, percent of the usual 16px rem
    /// (87/93/100/112/125 like RustyFiles). Studio-side only.
    #[serde(default = "hundred_u16")]
    pub text_percent: u16,
    /// Appearance: UI animations (`system` | `on` | `off`) — studio-side
    /// only, resolved by `motion::AnimPref` and pushed via
    /// `App::set_reduce_motion`; never sent to the engine (its strict
    /// parser would reject the key).
    #[serde(default = "anim_system")]
    pub animations: String,
    /// Behavior: desktop chrome master switches — each defaults on; off
    /// hides that whole surface from the desktop (see Desktop page).
    #[serde(default = "yes")]
    pub show_taskbar: bool,
    #[serde(default = "yes")]
    pub show_widgets: bool,
    #[serde(default = "yes")]
    pub show_start_menu: bool,
    #[serde(default = "yes")]
    pub show_hud: bool,
    /// Explorer's desktop icon/file layer (the SysListView32 under
    /// SHELLDLL_DefView). Off hides every desktop icon and file;
    /// reconciled against the live visibility on apply (the DESK
    /// widget can also flip it — the switch re-reads, never assumes).
    #[serde(default = "yes")]
    pub show_desktop_icons: bool,
    /// Per-monitor wallpaper assignment: monitor name -> wallpaper path.
    /// Sent to the engine as `assign` (see `engine::assign_monitors`);
    /// monitors absent here follow the shared selection.
    #[serde(default)]
    pub monitor_assignments: std::collections::BTreeMap<String, String>,
    /// Per-monitor fit override (monitor name -> fill|fit|stretch|center).
    /// Absent = the shared fit. Rides the per-output assignment document.
    #[serde(default)]
    pub monitor_fits: std::collections::BTreeMap<String, String>,
    /// Audio: master mute + volume (0..=100)
    #[serde(default = "yes")]
    pub audio_muted: bool,
    /// Library presentation (WE-shaped studio): `false` = list rows
    /// (the default), `true` = 2-column thumbnail grid.
    #[serde(default)]
    pub library_grid: bool,
    /// Library tile density (frame-rust's S/M/L): 0 compact (158px),
    /// 1 medium (212px, default), 2 large (276px). Studio-side only.
    #[serde(default = "density_default")]
    pub library_density: u8,
    /// The frame-rust Filter Results drawer is open beside the grid.
    #[serde(default)]
    pub filter_drawer_open: bool,
    /// Whether the studio lists the wallpapers already in the user's
    /// Wallpaper Engine library (Steam Workshop 431960 and the WE projects)
    /// beside the local ones. Off by default; the connection is read-only
    /// (issue #5).
    #[serde(default)]
    pub we_library: bool,
    /// Folders of Wallpaper Engine wallpapers downloaded outside Steam (each
    /// wallpaper its own project folder with `project.json`). Scanned beside
    /// the WE library while `we_library` is on (issue #5).
    #[serde(default)]
    pub we_folders: Vec<String>,
    /// Quality preset (`low` | `medium` | `high` | `ultra`): maps to the
    /// fps cap + visual sliders below. Studio-side only (the preset name
    /// never enters the engine document).
    #[serde(default = "quality_default")]
    pub quality_preset: String,
    #[serde(default = "volume_default")]
    pub audio_volume: i32,
    /// Lighter copies (Muivly "Lighten"): when on, a wallpaper with a
    /// re-encoded light copy in `library/light/` plays THAT file
    /// (screen-sized, 1 reference frame) instead of the original.
    /// The original is never touched or deleted; off is byte-identical
    /// to pre-feature behaviour. Studio-side only.
    #[serde(default)]
    pub use_light_copies: bool,
    /// Lighter copies: ask before an automatic copy is made when you switch to a video
    /// without one. Off (default) starts it on its own after the quiet beat, as before.
    #[serde(default)]
    pub lighten_ask: bool,
    /// Lighter copies: every knob below is the user's (Preferences >
    /// Lighter copies). Studio-side only.
    #[serde(default = "h264_str")]
    pub lighten_codec: String,
    #[serde(default = "crf_default_20")]
    pub lighten_crf_h264: u32,
    #[serde(default = "crf_default_24")]
    pub lighten_crf_hevc: u32,
    #[serde(default = "crf_default_34")]
    pub lighten_crf_av1: u32,
    /// `fast` | `balanced` | `smaller`: encoder effort, mapped per codec.
    #[serde(default = "balanced_str")]
    pub lighten_speed: String,
    #[serde(default = "yes")]
    pub lighten_tune_animation: bool,
    /// `source` | `24` | `30` | `60`: frame rate cap for the encode.
    #[serde(default = "source_str")]
    pub lighten_fps: String,
    /// `keep` | `drop`.
    #[serde(default = "keep_str")]
    pub lighten_audio: String,
    #[serde(default)]
    pub lighten_denoise: bool,
    #[serde(default)]
    pub lighten_ten_bit: bool,
    /// `screen` | `1280` | `1920` | `2560` | `3840` | `source`.
    #[serde(default = "screen_str")]
    pub lighten_width: String,
    /// Remembered studio window frame (px; `window_max` for a maximized
    /// window). Written when the studio closes; absent = the centred
    /// 1280x780 default. Studio-side only.
    #[serde(default)]
    pub window_set: bool,
    #[serde(default)]
    pub window_max: bool,
    #[serde(default)]
    pub window_x: f32,
    #[serde(default)]
    pub window_y: f32,
    #[serde(default = "win_w_default")]
    pub window_w: f32,
    #[serde(default = "win_h_default")]
    pub window_h: f32,
}

pub fn win_w_default() -> f32 {
    1280.0
}
pub fn win_h_default() -> f32 {
    780.0
}

pub fn hundred_u16() -> u16 {
    100
}
pub fn hundred_u32() -> u32 {
    100
}
pub fn four_u32() -> u32 {
    4
}

pub fn anim_system() -> String {
    "system".into()
}
pub fn one() -> f64 {
    1.0
}
pub fn half_second() -> u64 {
    500
}
pub fn fade() -> String {
    "circle".into()
}
pub fn yes() -> bool {
    true
}
pub fn all_displays() -> String {
    "all".into()
}
pub fn per_monitor() -> String {
    "per-monitor".into()
}
pub fn keep_str() -> String {
    "keep".into()
}

pub fn h264_str() -> String {
    "h264".into()
}

pub fn balanced_str() -> String {
    "balanced".into()
}

pub fn source_str() -> String {
    "source".into()
}

pub fn screen_str() -> String {
    "screen".into()
}

pub fn crf_default_20() -> u32 {
    20
}

pub fn crf_default_24() -> u32 {
    24
}

pub fn crf_default_34() -> u32 {
    34
}
pub fn pause_str() -> String {
    "pause".into()
}
pub fn reduce_str() -> String {
    "reduce".into()
}
pub fn auto_str() -> String {
    "auto".into()
}
pub fn off_str() -> String {
    "off".into()
}
pub fn day_hour_default() -> u32 {
    6
}
pub fn night_hour_default() -> u32 {
    18
}
pub fn volume_default() -> i32 {
    50
}
pub fn density_default() -> u8 {
    1
}
pub fn quality_default() -> String {
    "high".into()
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            speed: 1.0,
            transition_ms: 500,
            transition: "circle".into(),
            max_fps: None,
            pause_apps: Vec::new(),
            pause_fullscreen: true,
            visual: [0.0; 5],
            target: "all".into(),
            monitor_mode: "per-monitor".into(),
            audio_mute_other: true,
            audio_mute_fullscreen: true,
            focus_mode: "keep".into(),
            covered_mode: "pause".into(),
            fullscreen_mode: "pause".into(),
            power_mode: "reduce".into(),
            adaptive_mode: "auto".into(),
            render_scale_pct: 100,
            battery_fps_cap: 0,
            buffered_frames: 4,
            preload_neighbors: true,
            trim_on_pause: true,
            single_output: false,
            hotkeys: false,
            hotkey_selector: String::new(),
            hotkey_pause: String::new(),
            hotkey_mute: String::new(),
            hotkey_next: String::new(),
            hotkey_prev: String::new(),
            auto_switch_mode: "off".into(),
            day_path: String::new(),
            day_poster: String::new(),
            night_path: String::new(),
            night_poster: String::new(),
            day_hour: 6,
            night_hour: 18,
            start_with_windows: false,
            autostart_declined: false,
            accent_color: String::new(),
            font_family: String::new(),
            text_percent: 100,
            animations: "system".into(),
            show_taskbar: true,
            show_widgets: true,
            show_start_menu: true,
            show_desktop_icons: true,
            show_hud: true,
            monitor_assignments: Default::default(),
            monitor_fits: Default::default(),
            audio_muted: true,
            library_grid: true,
            library_density: 1,
            filter_drawer_open: false,
            we_library: false,
            we_folders: Vec::new(),
            quality_preset: "high".into(),
            audio_volume: 50,
            use_light_copies: false,
            lighten_ask: false,
            lighten_codec: "h264".into(),
            lighten_crf_h264: 20,
            lighten_crf_hevc: 24,
            lighten_crf_av1: 34,
            lighten_speed: "balanced".into(),
            lighten_tune_animation: true,
            lighten_fps: "source".into(),
            lighten_audio: "keep".into(),
            lighten_denoise: false,
            lighten_ten_bit: false,
            lighten_width: "screen".into(),
            window_set: false,
            window_max: false,
            window_x: 0.0,
            window_y: 0.0,
            window_w: 1280.0,
            window_h: 780.0,
        }
    }
}

impl Settings {
    /// The Lighten encode the stored options describe. `screen_width` is
    /// the widest monitor, used when the width choice is "screen"; the
    /// other widths map directly, and 0 (source) keeps the file's size.
    pub fn lighten_opts(&self, screen_width: u32) -> LightenOpts {
        let max_width = match self.lighten_width.as_str() {
            "source" => 0,
            "1280" => 1280,
            "1920" => 1920,
            "2560" => 2560,
            "3840" => 3840,
            _ => screen_width,
        };
        let codec = LightenCodec::parse(&self.lighten_codec);
        let crf = match codec {
            LightenCodec::H264 => self.lighten_crf_h264,
            LightenCodec::Hevc => self.lighten_crf_hevc,
            LightenCodec::Av1 => self.lighten_crf_av1,
        };
        let speed = match self.lighten_speed.as_str() {
            "fast" => LightenSpeed::Fast,
            "smaller" => LightenSpeed::Smaller,
            _ => LightenSpeed::Balanced,
        };
        let fps_cap = match self.lighten_fps.as_str() {
            "24" => Some(24),
            "30" => Some(30),
            "60" => Some(60),
            _ => None,
        };
        LightenOpts {
            max_width,
            codec,
            crf,
            speed,
            tune_animation: self.lighten_tune_animation,
            fps_cap,
            drop_audio: self.lighten_audio == "drop",
            denoise: self.lighten_denoise,
            // H.264 High 10 has no hardware decode path; the UI hides the
            // toggle there, and this keeps a stale value harmless.
            ten_bit: self.lighten_ten_bit && codec != LightenCodec::H264,
        }
    }

    /// Which named Lighten preset the stored options match, or "custom"
    /// when any knob has been moved off a preset.
    pub fn lighten_preset(&self) -> &'static str {
        let common = self.lighten_width == "screen"
            && self.lighten_audio == "keep"
            && !self.lighten_denoise
            && !self.lighten_ten_bit
            && self.lighten_tune_animation;
        if !common {
            return "custom";
        }
        match (
            self.lighten_codec.as_str(),
            self.lighten_speed.as_str(),
            self.lighten_fps.as_str(),
        ) {
            ("h264", "balanced", "source") if self.lighten_crf_h264 == 20 => "compatible",
            ("hevc", "balanced", "source") if self.lighten_crf_hevc == 24 => "small",
            ("hevc", "smaller", "30") if self.lighten_crf_hevc == 26 => "smallest",
            _ => "custom",
        }
    }
}

/// Display label for a pause rule, e.g. `pause` -> "Pause wallpaper".
pub fn behavior_label(mode: &str) -> &'static str {
    match mode {
        "pause" => "Pause wallpaper",
        "release" => "Release wallpaper",
        _ => "Keep running",
    }
}

/// One line describing the effective automation state (Preferences footer).
pub fn automation_summary(s: &Settings) -> String {
    let hotkeys = if s.hotkeys { "On" } else { "Disabled" };
    let day = if s.day_path.is_empty() { "Unassigned" } else { "Set" };
    let night = if s.night_path.is_empty() { "Unassigned" } else { "Set" };
    format!("Hotkeys: {hotkeys} · Day: {day} · Night: {night}")
}

/// The accent colour as written (`#RRGGBB`/`RRGGBB`/`#RGB`), `None` when
/// empty or not a colour (rustyfiles' `rf_win::accent::parse_hex`).
pub fn parse_hex_color(text: &str) -> Option<u32> {
    let t = text.trim().trim_start_matches('#');
    if t.is_empty() || !t.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    match t.len() {
        6 => u32::from_str_radix(t, 16).ok(),
        3 => {
            let d: Vec<u32> = t.chars().filter_map(|c| c.to_digit(16)).collect();
            Some((d[0] * 17) << 16 | (d[1] * 17) << 8 | d[2] * 17)
        }
        _ => None,
    }
}

/// A colour as it is kept in the settings: `#RRGGBB`.
pub fn to_hex_color(color: u32) -> String {
    format!("#{:06X}", color & 0xFF_FFFF)
}

/// The base rem size (px) for a text-size percent (RustyFiles' `rem_for`).
pub fn rem_for_percent(percent: u16) -> f32 {
    16.0 * f32::from(percent.clamp(75, 125)) / 100.0
}

/// RustyFiles' Fluent accent choices, plus the house teal.
pub const ACCENT_CHOICES: [u32; 10] = [
    0x2DD4BF, 0x0078D4, 0x8764B8, 0xE3008C, 0xE81123, 0xF7630C, 0xFFB900, 0x107C10, 0x00B7C3, 0x69797E,
];

pub fn load_settings() -> Settings {
    std::fs::read_to_string(dir().join("settings.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

pub fn save_settings(s: &Settings) {
    let dir = dir();
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(t) = serde_json::to_string_pretty(s) {
        let _ = std::fs::write(dir.join("settings.json"), t);
    }
}

/// The runtime's `PlaybackSettings` document, built from the studio's settings: the runtime
/// replaces all of its settings with this document on every Apply.
pub fn engine_settings(s: &Settings) -> serde_json::Value {
    // The fullscreen bool is the on/off face; the 3-way mode rides underneath
    // so Release stays selectable. Off always means engine-keep.
    let fullscreen = if s.pause_fullscreen {
        if s.fullscreen_mode == "release" { "release" } else { "pause" }
    } else {
        "keep"
    };
    // NOTE: no desktop-visibility keys here — PlaybackSettings::parse
    // rejects unknown keys, so the studio sends those through the
    // tool-config verbs instead (apply_desktop_visibility).
    let mut behavior = serde_json::json!({
        "fullscreen": fullscreen,
        "focus": s.focus_mode,
        "covered": s.covered_mode,
        "power": s.power_mode,
        "hotkeys": s.hotkeys,
        "transition_ms": s.transition_ms,
        "transition": s.transition,
        "pause_apps": s.pause_apps,
        "adaptive_mode": s.adaptive_mode,
    });
    let obj = behavior.as_object_mut().expect("behavior object");
    if !s.hotkey_pause.is_empty() {
        obj.insert("hotkey_pause".into(), serde_json::json!(s.hotkey_pause));
    }
    if !s.hotkey_mute.is_empty() {
        obj.insert("hotkey_mute".into(), serde_json::json!(s.hotkey_mute));
    }
    if !s.hotkey_next.is_empty() {
        obj.insert("hotkey_next".into(), serde_json::json!(s.hotkey_next));
    }
    if !s.hotkey_prev.is_empty() {
        obj.insert("hotkey_prev".into(), serde_json::json!(s.hotkey_prev));
    }
    // Quality dials: sent only when non-default so untouched
    // settings stay out of the engine doc (its parser is strict but
    // the new keys are allowlisted; defaults elide for cleanliness).
    if s.render_scale_pct != 100 {
        obj.insert("render_scale_pct".into(), serde_json::json!(s.render_scale_pct));
    }
    if s.battery_fps_cap != 0 {
        obj.insert("battery_fps_cap".into(), serde_json::json!(s.battery_fps_cap));
    }
    if s.buffered_frames != 4 {
        obj.insert("buffered_frames".into(), serde_json::json!(s.buffered_frames));
    }
    if !s.preload_neighbors {
        obj.insert("preload_neighbors".into(), serde_json::json!(false));
    }
    if !s.trim_on_pause {
        obj.insert("trim_on_pause".into(), serde_json::json!(false));
    }
    if s.single_output {
        obj.insert("only_output".into(), serde_json::json!("primary"));
    }
    if s.auto_switch_mode != "off"
        || !s.day_path.is_empty()
        || !s.night_path.is_empty()
        || s.day_hour != 6
        || s.night_hour != 18
    {
        // Day/night slots play through the same playable-path rule as
        // the shared wallpaper: light copy when opted in and present,
        // else the stored original. Posters stay the original's (the
        // light copy is a re-encode of the same picture).
        let resolve = |p: &str| -> String {
            if p.is_empty() {
                return String::new();
            }
            playable_path(std::path::Path::new(p), s.use_light_copies)
                .to_string_lossy()
                .into_owned()
        };
        obj.insert("auto_switch_mode".into(), serde_json::json!(s.auto_switch_mode));
        obj.insert("day_path".into(), serde_json::json!(resolve(&s.day_path)));
        obj.insert("day_poster".into(), serde_json::json!(s.day_poster));
        obj.insert("night_path".into(), serde_json::json!(resolve(&s.night_path)));
        obj.insert("night_poster".into(), serde_json::json!(s.night_poster));
        obj.insert("day_hour".into(), serde_json::json!(s.day_hour));
        obj.insert("night_hour".into(), serde_json::json!(s.night_hour));
    }
    serde_json::json!({
        "speed": s.speed,
        "fps_cap": s.max_fps.unwrap_or(0),
        "visual": {
            "brightness": s.visual[0],
            "contrast": s.visual[1],
            "saturation": s.visual[2],
            "hue": s.visual[3],
            "sharpness": s.visual[4],
        },
        "behavior": behavior,
        "audio": {"muted": s.audio_muted, "volume": s.audio_volume.clamp(0, 100), "auto_mute_other_audio": s.audio_mute_other, "auto_mute_fullscreen": s.audio_mute_fullscreen},
    })
}

/// The frame-0 poster the runtime requires for a video, made with the engine's codec path
/// (`make_preview`: Media Foundation frame 0 → PNG, at most 1280×720).
pub fn poster_path(video: &Path) -> PathBuf {
    if matches!(media_kind(video), "web" | "scene") {
        // The project folder's own preview image is the best tile art; a
        // drawn globe stands in when there is none.
        if video.is_dir() {
            if let Some(preview) = web_preview_image(video) {
                return preview;
            }
        }
        // `Rain.glsl`, `Rain.frag` and a `Rain.glsl` in its own folder each have their picture.
        let own = shader_folder(video).unwrap_or(video);
        let name = if is_shader(video) {
            format!("shader-{}.png", own.file_name().unwrap_or_default().to_string_lossy())
        } else {
            format!("web-{}.png", poster_stem(video))
        };
        return dir().join("posters").join(name);
    }
    if media_kind(video) != "video" {
        return video.to_path_buf();
    }
    let stem = video
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "wallpaper".into());
    // A Wallpaper Engine video project keeps its clip in a named folder; the
    // project folder name keeps its poster apart from the same `video.mp4` in
    // every other project.
    let stem = match video.parent() {
        Some(parent) if parent.join("project.json").is_file() => parent
            .file_name()
            .map(|name| format!("{}-{stem}", name.to_string_lossy()))
            .unwrap_or(stem),
        _ => stem,
    };
    dir().join("posters").join(format!("{stem}.png"))
}

/// The hover-animated preview thumb (`posters\<stem>.anim.gif`),
/// generated beside the still poster. `None` until generated.
pub fn animated_thumb_path(video: &Path) -> PathBuf {
    let stem = video
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "wallpaper".into());
    dir().join("posters").join(format!("{stem}.anim.gif"))
}

/// The animated thumb path IF it already exists on disk. Render must
/// never generate: thumbnail decoding is seconds of Media Foundation
/// work and would freeze the UI thread on the first paint of every
/// tile. Generation happens on the background executor (see
/// `ensure_animated_thumb` in studio.rs); render only reads.
pub fn animated_thumb_if_exists(video: &Path) -> Option<PathBuf> {
    let thumb = animated_thumb_path(video);
    thumb.exists().then_some(thumb)
}

/// Generates the animated thumb when stale/absent; returns the path if
/// generation succeeded. Best-effort: any failure is `None` and the
/// tile keeps its static poster (frame-rust falls back the same way).
/// Call OFF the render path only.
///
/// Single-flight per video AND globally one-at-a-time (`Mutex`):
/// hover sweeps and import bursts must never queue concurrent full-file
/// Media Foundation decodes — that was the studio RAM spike (each job
/// holds a multi-MB frame buffer plus a decoder pool).
pub fn animated_thumb(video: &Path) -> Option<PathBuf> {
    static IN_FLIGHT: Mutex<Option<PathBuf>> = Mutex::new(None);
    {
        let mut guard = IN_FLIGHT.lock().ok()?;
        if guard.is_some() {
            return None;
        }
        *guard = Some(video.to_path_buf());
    }
    let result = animated_thumb_claimed(video);
    if let Ok(mut guard) = IN_FLIGHT.lock() {
        *guard = None;
    }
    result
}

fn animated_thumb_claimed(video: &Path) -> Option<PathBuf> {
    if media_kind(video) != "video" {
        return None;
    }
    let dirp = dir().join("posters");
    std::fs::create_dir_all(&dirp).ok()?;
    let thumb = animated_thumb_path(video);
    let fresh = match (thumb.metadata(), video.metadata()) {
        (Ok(t), Ok(v)) => t.modified().ok().map(|tm| tm >= v.modified().unwrap_or(tm)).unwrap_or(false) && t.len() > 0,
        _ => false,
    };
    if !fresh {
        crate::media_jobs::make_animated_thumb(video, &thumb).ok()?;
    }
    thumb.exists().then_some(thumb)
}

/// User-property edits made in the inspector for web and scene wallpapers:
/// `web-props.json` maps the canonical project folder path to
/// `{ propertyName: value }`. Keyed by canonical path so a moved folder
/// simply loses its overrides.
pub fn load_web_props() -> std::collections::BTreeMap<String, serde_json::Map<String, serde_json::Value>> {
    std::fs::read_to_string(dir().join("web-props.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

pub fn save_web_props(
    props: &std::collections::BTreeMap<String, serde_json::Map<String, serde_json::Value>>,
) {
    if let Ok(text) = serde_json::to_string_pretty(props) {
        let _ = std::fs::write(dir().join("web-props.json"), text);
    }
}

/// The editable property definitions of a Wallpaper Engine web or scene project:
/// `properties` in project.json, sorted by their `order` field (or name),
/// returned as (name, definition object).
pub fn web_property_defs(project_dir: &Path) -> Vec<(String, serde_json::Value)> {
    if !project_dir.is_dir() {
        return Vec::new();
    }
    let Ok(text) = std::fs::read_to_string(project_dir.join("project.json")) else {
        return Vec::new();
    };
    let Ok(doc) = serde_json::from_str::<serde_json::Value>(&text) else {
        return Vec::new();
    };
    let Some(props) = doc.get("properties").and_then(|p| p.as_object()) else {
        return Vec::new();
    };
    let mut list: Vec<(i64, String, serde_json::Value)> = props
        .iter()
        .map(|(name, def)| {
            let order = def.get("order").and_then(|o| o.as_i64()).unwrap_or(0);
            (order, name.clone(), def.clone())
        })
        .collect();
    list.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    list.into_iter().map(|(_, name, def)| (name, def)).collect()
}

/// A WE project file's user properties as string keys for the engine
/// (`web-properties` for web pages, `scene-properties` for scenes): the map
/// is the value-only shape the shim puts straight into `applyUserProperties`.
pub fn web_property_defaults(project_dir: &Path) -> serde_json::Map<String, serde_json::Value> {
    web_property_defs(project_dir)
        .into_iter()
        .filter_map(|(name, def)| def.get("value").cloned().map(|v| (name, v)))
        .collect()
}

/// The best available preview image for a web project folder: the names
/// Wallpaper Engine projects ship under (`preview.*`, then the common
/// alternates), else any image sitting next to the project file.
pub fn web_preview_image(dir: &Path) -> Option<PathBuf> {
    const STEMS: [&str; 4] = ["preview", "cover", "thumbnail", "screenshot"];
    for stem in STEMS {
        for ext in ["jpg", "png", "jpeg", "webp"] {
            let candidate = dir.join(format!("{stem}.{ext}"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    let mut images: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| {
            path.is_file()
                && path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| {
                        matches!(
                            ext.to_ascii_lowercase().as_str(),
                            "png" | "jpg" | "jpeg" | "webp" | "gif"
                        )
                    })
        })
        .collect();
    images.sort();
    images.into_iter().next()
}

/// Whether the picture of a shader has to be drawn (again): it is missing, or older than the
/// shader, one of its helpers or the engine. A newer engine may show what an older one could not.
pub fn shader_poster_is_old(shader: &Path) -> bool {
    let modified = |path: &Path| path.metadata().and_then(|m| m.modified()).ok();
    let drawn = modified(&poster_path(shader));
    drawn < modified(shader)
        || crate::engine::engine_path().is_some_and(|engine| drawn < modified(&engine))
        || shader_helpers(shader).iter().any(|helper| drawn < modified(helper))
}

pub fn poster_for(video: &Path) -> Result<String, String> {
    if matches!(media_kind(video), "web" | "scene") {
        if !video.exists() {
            return Err(format!("{} is not in the library any more", video.display()));
        }
        // A web project folder usually ships its own preview image.
        if video.is_dir() {
            if let Some(preview) = web_preview_image(video) {
                return Ok(preview.to_string_lossy().into_owned());
            }
        }
        let dir = dir().join("posters");
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let poster = poster_path(video);
        // One at a time: whoever waited finds the picture done.
        static DRAWING: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _drawing = is_shader(video).then(|| DRAWING.lock());
        let stale = poster.metadata().map(|m| m.len() == 0).unwrap_or(true)
            || (is_shader(video) && shader_poster_is_old(video));
        // A shader that does not work gets the globe; applying it says what is wrong.
        if stale && !(is_shader(video) && crate::engine::shader_preview(video, &poster)) {
            write_web_poster(&poster)?;
        }
        return Ok(poster.to_string_lossy().into_owned());
    }
    if media_kind(video) != "video" {
        if !video.is_file() {
            return Err(format!("{} is not in the library any more", video.display()));
        }
        return Ok(video.to_string_lossy().into_owned());
    }
    let dir = dir().join("posters");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let poster = poster_path(video);
    let fresh = |poster: &Path| -> bool {
        match (poster.metadata(), video.metadata()) {
            (Ok(p), Ok(v)) => match (p.modified(), v.modified()) {
                (Ok(pm), Ok(vm)) => pm >= vm && p.len() > 0,
                _ => p.len() > 0,
            },
            _ => false,
        }
    };
    if !fresh(&poster) {
        crate::media_jobs::make_preview(video, &poster).map_err(|e| e.to_string())?;
    }
    Ok(poster.to_string_lossy().into_owned())
}


fn poster_stem(video: &Path) -> String {
    video
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "wallpaper".into())
}

/// A 480x270 card with a teal wireframe globe: the stand-in thumbnail for
/// a web or scene wallpaper, which has no video frame to grab.
fn write_web_poster(path: &Path) -> Result<(), String> {
    let w = 480u32;
    let h = 270u32;
    let mut img = image::RgbaImage::new(w, h);
    let cx = w as f32 / 2.0;
    let cy = h as f32 / 2.0;
    let r = 74.0f32;
    for y in 0..h {
        for x in 0..w {
            let fx = x as f32 - cx;
            let fy = y as f32 - cy;
            let d = (fx * fx + fy * fy).sqrt();
            // Vertical shade from #10171a to #0e2b29.
            let t = y as f32 / h as f32;
            let mut c = [
                16.0 - 2.0 * t,
                23.0 + 20.0 * t,
                26.0 + 15.0 * t,
            ];
            let ring = (d - r).abs() < 2.0;
            let meridian = ((fx / (r * 0.42)).powi(2) + (fy / r).powi(2) - 1.0).abs() < 0.03
                && fx.abs() <= r;
            let equator = fy.abs() < 1.6 && fx.abs() <= r;
            if d <= r && (ring || meridian || equator) {
                c = [47.0, 214.0, 201.0];
            }
            img.put_pixel(x, y, image::Rgba([c[0] as u8, c[1] as u8, c[2] as u8, 255]));
        }
    }
    img.save(path).map_err(|e| e.to_string())
}

#[cfg(test)]
mod settings_tests {
    use super::*;

    #[test]
    fn new_switches_default_on_except_startup() {
        let s = Settings::default();
        assert!(s.show_taskbar && s.show_widgets && s.show_start_menu && s.show_hud && s.show_desktop_icons);
        assert!(!s.start_with_windows);
    }

    #[test]
    fn engine_document_has_only_the_accepted_keys() {
        // The engine's strict parser (keys()) rejects anything extra, so
        // the document must stay exactly speed/fps_cap/visual/behavior/audio.
        let doc = engine_settings(&Settings::default());
        let obj = doc.as_object().unwrap();
        let mut keys: Vec<&str> = obj.keys().map(|k| k.as_str()).collect();
        keys.sort();
        assert_eq!(keys, vec!["audio", "behavior", "fps_cap", "speed", "visual"]);
    }

    #[test]
    fn monitor_assignments_default_empty() {
        assert!(Settings::default().monitor_assignments.is_empty());
    }

    #[test]
    fn accent_and_type_defaults_are_rustyfiles() {
        let s = Settings::default();
        assert!(s.accent_color.is_empty());
        assert!(s.font_family.is_empty());
        assert_eq!(s.text_percent, 100);
        assert_eq!(parse_hex_color("#F7630C"), Some(0xF7630C));
        assert_eq!(parse_hex_color("#abc"), Some(0xAABBCC));
        assert_eq!(parse_hex_color("turuncu"), None);
        assert_eq!(to_hex_color(0xF7630C), "#F7630C");
        assert!((rem_for_percent(87) - 13.92).abs() < 0.01);
        assert!((rem_for_percent(125) - 20.0).abs() < 0.01);
    }

    #[test]
    fn animations_default_to_system() {
        assert_eq!(Settings::default().animations, "system");
    }

    #[test]
    fn middle_truncate_keeps_head_and_tail() {
        let long = "anime-girl-by-the-sunset-window.3840x2160.mp4";
        let out = middle_truncate(long, 24);
        // head 11 + "…" + tail 12 = 24 chars
        assert_eq!(out, "anime-girl-…840x2160.mp4");
        assert_eq!(out.chars().count(), 24);
        assert_eq!(middle_truncate("short.mp4", 24), "short.mp4");
        assert_eq!(middle_truncate("x.mp4", 4), "x.mp4");
    }

    #[test]
    fn shaders_with_helpers_get_their_own_folder() {
        let root = std::env::temp_dir().join(format!("rw-helpers-{}", std::process::id()));
        let (from, library) = (root.join("from"), root.join("library"));
        let write = |folder: &Path, name: &str, text: &str| {
            std::fs::create_dir_all(folder).unwrap();
            std::fs::write(folder.join(name), text).unwrap();
            folder.join(name)
        };
        let main = write(&from, "Rain.glsl", "\u{feff}#iChannel0 \"file://Water.glsl\"\n#iChannel1 \"audio\"");
        let water = write(&from, "water.glsl", "#iChannel0 \"self\"\n#iChannel1 \"file://./b.frag\"");
        let b = write(&from, "b.frag", "#iChannel0 \"file://water.glsl\"\n#iChannel1 \"file://../c.glsl\"");
        let plain = write(&from, "plain.glsl", "// nothing");
        assert_eq!(shader_helpers(&main).len(), 2);
        let mut files = vec![b.clone(), main.clone(), plain.clone(), water.clone()];
        without_helpers(&mut files);
        assert_eq!(files, [main.clone(), plain.clone()]);
        let mut circle = vec![b, water];
        without_helpers(&mut circle);
        assert_eq!(circle.len(), 2, "two that name each other do not disappear");

        // A wallpaper of the user with the name of a helper stays what it is.
        let own = write(&library, "water.glsl", "mine");
        assert_eq!(copy_shader(&plain, &library).unwrap(), library.join("plain.glsl"));
        let rain = copy_shader(&main, &library).unwrap();
        assert_eq!(rain, library.join("Rain-glsl").join("Rain.glsl"));
        assert_eq!(std::fs::read_to_string(&own).unwrap(), "mine");
        assert!(rain.with_file_name("water.glsl").is_file() && rain.with_file_name("b.frag").is_file());
        assert_eq!(shader_in(&library.join("Rain-glsl")), Some(rain.clone()));

        // Removing deletes the folder of the shader itself and never another one.
        assert_eq!(shader_folder_in(&library, &rain), rain.parent());
        assert_eq!(shader_folder_in(&library, &own), None);
        assert_eq!(shader_folder_in(&library, &rain.with_file_name("water.glsl")), None);
        assert_eq!(shader_folder_in(&root, &rain), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn behavior_labels_match_the_modes() {
        assert_eq!(behavior_label("pause"), "Pause wallpaper");
        assert_eq!(behavior_label("release"), "Release wallpaper");
        assert_eq!(behavior_label("keep"), "Keep running");
    }

    #[test]
    fn automation_summary_reflects_state() {
        let s = Settings::default();
        assert_eq!(automation_summary(&s), "Hotkeys: Disabled · Day: Unassigned · Night: Unassigned");
    }

    #[test]
    fn recommended_preset_follows_the_tier_and_governor() {
        assert_eq!(recommended_preset("modern", 0), "high");
        assert_eq!(recommended_preset("standard", 0), "medium");
        assert_eq!(recommended_preset("legacy", 0), "low");
        // a governor that stepped down drops the pick one step
        assert_eq!(recommended_preset("modern", 2), "medium");
        assert_eq!(recommended_preset("standard", 3), "low");
        // unknown tier reads as modern (the safe default everywhere else)
        assert_eq!(recommended_preset("", 0), "high");
    }
}
