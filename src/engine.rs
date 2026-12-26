//! The engine link. `rustywallpaper-engine.exe` is the engine runtime
//! (`vendor/litewall/runtime`). The studio talks to the resident runtime over its command
//! pipe directly (`litewall_win::ipc::send_command`) — no process spawn per action; only
//! when nothing is running does it start the exe (the CLI becomes the resident runtime).
//!
//! Verbs used here: `--set-video <path> --poster <png> --fit <fit> --settings-file <json>`,
//! `--settings --settings-file <json>`, `--status`, `--pause`, `--resume`, `--stop`,
//! and the desktop-tool payload verbs (`--taskbar-config` etc., file-backed like
//! `--settings-file` — the engine CLI has no payload flags of its own).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::Value;

use crate::state;

pub fn engine_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("RUSTYWALLPAPER_ENGINE") {
        let path = PathBuf::from(path);
        return path.is_file().then_some(path);
    }
    let dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    let exe = dir.join("rustywallpaper-engine.exe");
    exe.is_file().then_some(exe)
}

/// Has the engine draw one frame of a shader file into `png`. False when it could not.
pub fn shader_preview(shader: &Path, png: &Path) -> bool {
    engine_path().is_some_and(|exe| {
        litewall_win::process::run_limited(
            Command::new(exe).arg("--shader-preview").args([shader, png]),
            Duration::from_secs(15),
            2 << 30,
        )
        .is_ok_and(|(status, _)| status.success())
    })
}

/// The studio's IPC identity for the resident runtime (same `local_identity()` the runtime
/// CLI uses: Local\RustyWallpaper-<sid>-<session>).
fn identity() -> Option<&'static litewall_win::ipc::Identity> {
    static ID: std::sync::OnceLock<Option<litewall_win::ipc::Identity>> =
        std::sync::OnceLock::new();
    ID.get_or_init(|| litewall_win::ipc::local_identity().ok())
        .as_ref()
}

/// Translates the studio's CLI-shaped arguments into the runtime's command document, for the
/// in-process pipe fast path (no process spawn per action — the spawn alone was ~18 ms).
fn command_for(args: &[&str]) -> Option<litewall_core::config::Command> {
    use litewall_core::config::Command;
    use litewall_core::settings::PlaybackSettings;
    let mut cmd = Command::default();
    match args.first().copied()? {
        "--status" => cmd.verb = "status".into(),
        "--pause" => cmd.verb = "pause".into(),
        "--resume" => cmd.verb = "resume".into(),
        "--stop" => cmd.verb = "stop".into(),
        "--monitor-mode" => {
            cmd.verb = "monitor-mode".into();
            cmd.monitor_mode = args.get(1)?.to_string();
        }
        "--playlist" => {
            cmd.verb = "playlist".into();
            cmd.playlist = args.get(1)?.to_string();
            // per-monitor targeting rides the existing output field
            if let Some(pos) = args.iter().position(|a| *a == "--output") {
                cmd.output = args.get(pos + 1)?.to_string();
            }
        }
        "--next" => cmd.verb = "next".into(),
        "--previous" => cmd.verb = "previous".into(),
        "--register-startup" => cmd.verb = "register-startup".into(),
        "--unregister-startup" => cmd.verb = "unregister-startup".into(),
        "--query-startup" => cmd.verb = "query-startup".into(),
        // Desktop-tool payload verbs (taskbar / HUD / start menu / widgets):
        // the payload document rides a file, exactly like `--settings-file`.
        "--taskbar-config" | "--taskbar-restore" | "--taskbar-hud-config"
        | "--taskbar-hud-restore" | "--start-menu-config" | "--start-menu-restore"
        | "--widgets-config" | "--widgets-restore"
        | "--web-properties" | "--web-directories" | "--scene-properties" => {
            cmd.verb = args[0].trim_start_matches('-').to_string();
            if let Some(pos) = args.iter().position(|a| *a == "--payload-file") {
                let text = std::fs::read_to_string(args.get(pos + 1)?).ok()?;
                cmd.payload = litewall_core::Json::parse(&text).ok()?;
            }
        }
        "--assign-file" => {
            cmd.verb = "assign".into();
            let text = std::fs::read_to_string(args.get(1)?).ok()?;
            let json = litewall_core::Json::parse(&text).ok()?;
            cmd.monitor_mode = args
                .iter()
                .position(|a| *a == "--monitor-mode")
                .and_then(|pos| args.get(pos + 1).map(|v| v.to_string()))
                .unwrap_or_default();
            for item in json.as_array()? {
                cmd.assignments
                    .push(litewall_core::config::OutputAssignment::parse(item).ok()?);
            }
            if cmd.assignments.is_empty() {
                return None;
            }
        }
        "--settings" | "--set-video" | "--set-image" | "--set-gif" | "--set-web"
        | "--set-scene" => {
            cmd.verb = args[0].trim_start_matches('-').to_string();
            let mut i = 1;
            while i < args.len() {
                match args[i] {
                    "--poster" => {
                        cmd.poster = args.get(i + 1)?.to_string();
                        i += 2;
                    }
                    "--fit" => {
                        cmd.fit = args.get(i + 1)?.to_string();
                        i += 2;
                    }
                    "--settings-file" => {
                        let text = std::fs::read_to_string(args.get(i + 1)?).ok()?;
                        let json = litewall_core::Json::parse(&text).ok()?;
                        cmd.settings = PlaybackSettings::parse(&json).ok()?;
                        i += 2;
                    }
                    "--output" => {
                        cmd.output = args.get(i + 1)?.to_string();
                        i += 2;
                    }
                    other
                        if !other.starts_with("--")
                            && matches!(
                                cmd.verb.as_str(),
                                "set-video" | "set-image" | "set-gif" | "set-web" | "set-scene"
                            )
                            && cmd.path.is_empty() =>
                    {
                        cmd.path = other.to_string();
                        i += 1;
                    }
                    _ => return None,
                }
            }
            if matches!(
                cmd.verb.as_str(),
                "set-video" | "set-image" | "set-gif" | "set-web" | "set-scene"
            ) && cmd.path.is_empty()
            {
                return None;
            }
        }
        _ => return None,
    }
    Some(cmd)
}

/// Direct pipe call into the resident runtime.
fn send_direct(id: &litewall_win::ipc::Identity, cmd: &litewall_core::config::Command) -> Result<Value, String> {
    let response = litewall_win::ipc::send_command(id, cmd).map_err(|e| e.to_string())?;
    let value: Value = serde_json::from_str(&response.dump()).map_err(|e| e.to_string())?;
    if value.get("ok").and_then(Value::as_bool) == Some(false) {
        let err = value
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("engine refused the command")
            .to_string();
        return Err(err);
    }
    Ok(value)
}

/// Runs one engine command and returns its JSON answer. The resident runtime is asked over its
/// pipe directly (no process spawn). Only when none is running is `rustywallpaper-engine.exe`
/// started — detached, because the CLI itself becomes the resident runtime and never exits.
pub fn call(args: &[&str]) -> Result<Value, String> {
    let Some(cmd) = command_for(args) else {
        return Err("unknown engine verb".to_string());
    };
    let Some(id) = identity() else {
        return Err("engine identity unavailable".to_string());
    };
    if litewall_win::ipc::pipe_present(id) {
        return send_direct(id, &cmd);
    }
    let exe = engine_path()
        .ok_or_else(|| "rustywallpaper-engine.exe is not next to the studio".to_string())?;
    // Verbs that only mutate an already-running runtime (playlist/next/previous/settings)
    // refuse to self-start ("No active runtime"). Boot one with `--start` (restores the
    // saved assignment), wait for its pipe, then send the real command over it.
    let needs_boot = matches!(
        args[0],
        "--playlist"
            | "--next"
            | "--previous"
            | "--settings"
            | "--assign-file"
            | "--taskbar-config"
            | "--taskbar-restore"
            | "--taskbar-hud-config"
            | "--taskbar-hud-restore"
            | "--start-menu-config"
            | "--start-menu-restore"
            | "--widgets-config"
            | "--widgets-restore"
    );
    let mut child = Command::new(exe);
    if needs_boot {
        child.arg("--start");
    } else {
        // The pipe shape `--playlist <id>` is not a CLI form: translate to
        // `--playlist --playlist-id <id>`, the flags the engine CLI parser reads.
        let mut spawn_args: Vec<String> = Vec::with_capacity(args.len());
        let mut i = 0;
        while i < args.len() {
            if args[i] == "--playlist" && i + 1 < args.len() && !args[i + 1].starts_with("--") {
                spawn_args.push("--playlist".into());
                spawn_args.push("--playlist-id".into());
                spawn_args.push(args[i + 1].to_string());
                i += 2;
            } else {
                spawn_args.push(args[i].to_string());
                i += 1;
            }
        }
        child.args(&spawn_args);
    }
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        child
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
    }
    let mut spawned = child.spawn().map_err(|e| e.to_string())?;
    // it answers the first command itself and then serves the pipe: wait for the pipe, then
    // ask it for the state that command produced. Bail as soon as the child exits (a bare
    // --status answers and leaves without ever serving) instead of polling the full 6 s.
    for _ in 0..400 {
        if matches!(spawned.try_wait(), Ok(Some(_))) {
            return Err("engine did not come up".to_string());
        }
        if litewall_win::ipc::pipe_present(id) {
            if needs_boot {
                return send_direct(id, &cmd);
            }
            let mut status = litewall_core::config::Command::default();
            status.verb = "status".into();
            return send_direct(id, &status);
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    Err("engine did not come up".to_string())
}

/// What the runtime says about itself right now (`--status`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Now {
    /// `not-running`, `static-fallback`, `starting`, `video`, ...
    pub state: String,
    pub path: String,
    pub fit: String,
    pub paused: bool,
    pub blocker: String,
    pub blocker_text: String,
    /// Per-output pause reasons (monitor -> reason), empty when no
    /// output is paused. One entry per held output, so the studio can
    /// say which display is covered/fullscreen instead of one global
    /// blocker for all three.
    pub pause_reasons: std::collections::BTreeMap<String, String>,
    pub presents: u64,
    pub outputs: usize,
    /// Shared decoders alive right now (1 for a normal multi-monitor share, 2 mid-reveal).
    pub decoders: u64,
    /// Engine private commit, MB.
    pub private_mb: f64,
    /// Engine uptime, seconds.
    pub uptime_s: f64,
    /// First error line, if any.
    pub error: String,
    /// Raw outputs: (display name, width, height, primary, left, top).
    /// left/top are virtual-desktop coordinates — needed to place widgets
    /// on a specific monitor (x/y are virtual-desktop px in the engine).
    pub monitors: Vec<(String, u32, u32, bool, i32, i32)>,
    /// Full status payload (live stats page): lifetime counters, memory
    /// attribution, adaptive governor, taskbar/HUD/widgets/start-menu
    /// status blocks and the live HUD sample. Kept whole so new engine
    /// fields show up without a studio rebuild.
    pub raw: Value,
    /// `taskbar` status block (style note etc.). `raw` keeps it too; this is
    /// the cheap accessor the Desktop page reads.
    pub taskbar_note: String,
    /// Live HUD sample line (CPU/GPU/RAM/net/SSD), empty when off.
    pub hud_note: String,
    /// Widgets status line (enabled / visible count).
    pub widgets_note: String,
    /// Start-menu status line.
    pub start_menu_note: String,
    /// Live per-monitor assignments from `configuration.assignments`
    /// (monitor name -> wallpaper path); empty when the engine runs one
    /// shared wallpaper.
    pub assignments: std::collections::BTreeMap<String, String>,
}

impl Now {
    /// A wallpaper is applied (motion, or the static fallback while the host is refused).
    pub fn active(&self) -> bool {
        !self.state.is_empty() && self.state != "not-running"
    }

    /// Same status apart from the numbers that move on every answer (frames, memory, uptime,
    /// the HUD sample, the raw document). A page that shows none of those has nothing new to draw.
    pub fn same_apart_from_counters(&self, other: &Now) -> bool {
        // Every field is named here, so a new one has to be put on one side or the other.
        let Now {
            state, path, fit, paused, blocker, blocker_text, pause_reasons, presents: _, outputs,
            decoders: _, private_mb: _, uptime_s: _, error, monitors, raw: _, taskbar_note,
            hud_note: _, widgets_note, start_menu_note, assignments,
        } = self;
        (state, path, fit, paused, blocker, blocker_text)
            == (&other.state, &other.path, &other.fit, &other.paused, &other.blocker, &other.blocker_text)
            && (pause_reasons, outputs, error, monitors, assignments)
                == (&other.pause_reasons, &other.outputs, &other.error, &other.monitors, &other.assignments)
            && (taskbar_note, widgets_note, start_menu_note)
                == (&other.taskbar_note, &other.widgets_note, &other.start_menu_note)
    }

    pub fn status_text(&self) -> String {
        match self.state.as_str() {
            "video" if self.paused => format!("Paused · {}", self.blocker_text),
            "video" => format!("Playing {} · fit {}", crate::file_name(&self.path), self.fit),
            "static-gpu" => format!("Showing {} · image", crate::file_name(&self.path)),
            "web" => format!("Showing {} · web", crate::file_name(&self.path)),
            "static-fallback" => {
                if self.blocker_text.is_empty() {
                    "Static fallback".to_string()
                } else {
                    self.blocker_text.clone()
                }
            }
            "" | "not-running" => "Nothing playing · static wallpaper showing".to_string(),
            other => other.to_string(),
        }
    }
}

pub fn status() -> Option<Now> {
    let v = call(&["--status"]).ok()?;
    let s = |key: &str| v.get(key).and_then(Value::as_str).unwrap_or("").to_string();
    let cfg = v.get("configuration").cloned().unwrap_or(Value::Null);
    let cfg_str = |key: &str| cfg.get(key).and_then(Value::as_str).unwrap_or("").to_string();
    let counters = v.get("lifetime_counters").cloned().unwrap_or(Value::Null);
    Some(Now {
        state: s("state"),
        path: cfg_str("path"),
        fit: cfg_str("fit"),
        paused: v.get("paused_by_app_rule").and_then(Value::as_bool).unwrap_or(false)
            || v.get("paused").and_then(Value::as_bool).unwrap_or(false)
            || v.get("gates").and_then(Value::as_f64).map(|g| g > 0.0).unwrap_or(false),
        blocker: s("blocker"),
        blocker_text: s("blocker_text"),
        pause_reasons: v
            .get("outputs")
            .and_then(Value::as_array)
            .map(|outs| {
                outs.iter()
                    .filter_map(|o| {
                        let reason = o.get("pause_reason")?.as_str()?.trim();
                        if reason.is_empty() {
                            None
                        } else {
                            Some((
                                o.get("monitor")?.as_str()?.to_string(),
                                reason.to_string(),
                            ))
                        }
                    })
                    .collect()
            })
            .unwrap_or_default(),
        presents: counters.get("presents").and_then(Value::as_u64).unwrap_or(0),
        outputs: v.get("outputs").and_then(Value::as_array).map(|a| a.len()).unwrap_or(0),
        decoders: v.get("decoder_count").and_then(Value::as_u64).unwrap_or(0),
        private_mb: v
            .get("process_memory")
            .and_then(|m| m.get("private_commit_bytes"))
            .and_then(Value::as_f64)
            .map(|b| b / 1_048_576.0)
            .unwrap_or(0.0),
        uptime_s: v.get("elapsed_seconds").and_then(Value::as_f64).unwrap_or(0.0),
        error: s("error"),
        monitors: v
            .get("outputs")
            .and_then(Value::as_array)
            .map(|outs| {
                outs.iter()
                    .filter_map(|o| {
                        Some((
                            o.get("monitor")?.as_str()?.to_string(),
                            o.get("width")?.as_u64()? as u32,
                            o.get("height")?.as_u64()? as u32,
                            o.get("primary").and_then(Value::as_bool).unwrap_or(false),
                            o.get("left").and_then(Value::as_i64).unwrap_or(0) as i32,
                            o.get("top").and_then(Value::as_i64).unwrap_or(0) as i32,
                        ))
                    })
                    .collect()
            })
            .unwrap_or_default(),
        raw: v.clone(),
        taskbar_note: block_note(&v, "taskbar", "status_note"),
        hud_note: block_note(&v, "taskbar_hud", "status_note"),
        widgets_note: widgets_note(&v),
        start_menu_note: block_note(&v, "start_menu", "status_note"),
        assignments: cfg
            .get("assignments")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|a| {
                        Some((
                            a.get("monitor")?.as_str()?.to_string(),
                            a.get("path")?.as_str()?.to_string(),
                        ))
                    })
                    .collect()
            })
            .unwrap_or_default(),
    })
}

/// The engine's live status only when a runtime is up: no process is started for a
/// caller (the tray menu) that just wants to know whether something plays right now.
pub fn status_live() -> Option<Now> {
    let id = identity()?;
    if !litewall_win::ipc::pipe_present(id) {
        return None;
    }
    status()
}

/// Writes the settings document the runtime reads (`--settings-file`) into the state dir and
/// returns its path.
pub fn write_settings(settings: &Value) -> Result<PathBuf, String> {
    let dir = state::dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join("engine-settings.json");
    std::fs::write(&path, serde_json::to_string_pretty(settings).unwrap_or_default())
        .map_err(|e| e.to_string())?;
    Ok(path)
}

/// `status_note` from a status block (`taskbar` / `taskbar_hud` / `start_menu`).
fn block_note(v: &Value, block: &str, key: &str) -> String {
    v.get(block)
        .and_then(|b| b.get(key))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

/// Widgets status line from its block (`enabled` + `visible_count`).
fn widgets_note(v: &Value) -> String {
    let Some(w) = v.get("widgets") else { return String::new() };
    let enabled = w.get("enabled").and_then(Value::as_bool).unwrap_or(false);
    let visible = w.get("visible_count").and_then(Value::as_u64).unwrap_or(0);
    if enabled {
        if visible == 1 { "1 widget visible".to_string() } else { format!("{visible} widgets visible") }
    } else {
        "Widgets off".to_string()
    }
}


/// Writes a desktop-tool payload document (taskbar/widgets/…) into the state
/// dir and returns its path — the `--payload-file` twin of `write_settings`.
pub fn write_payload(name: &str, payload: &Value) -> Result<PathBuf, String> {
    let dir = state::dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!("{name}-payload.json"));
    std::fs::write(&path, serde_json::to_string_pretty(payload).unwrap_or_default())
        .map_err(|e| e.to_string())?;
    Ok(path)
}

/// Sends a desktop-tool config verb with a payload file (`<verb>` is the
/// engine verb, e.g. `taskbar-config`; the `--` flag is added here).
/// Payload-less verbs (restore/open/close/toggle) pass `None`.
pub fn send_config(verb: &str, payload: Option<&Value>) -> Result<Value, String> {
    let flag = format!("--{verb}");
    match payload {
        Some(p) => {
            let file = write_payload(verb, p)?;
            let file = file.to_string_lossy().into_owned();
            call(&[&flag, "--payload-file", &file])
        }
        None => call(&[&flag]),
    }
}

/// Applies a video: the runtime starts on the first call, crossfades on later ones.
/// `settings` is the full `PlaybackSettings` document (speed, fps cap, visual, behaviour,
/// audio); the runtime replaces its stored settings with it.
pub fn play(video: &str, poster: &str, fit: &str, settings: &Value) -> Result<Value, String> {
    play_to(video, poster, fit, settings, "")
}

/// Like [`play`], but targeted at one output (monitor name) when `output` is non-empty:
/// the runtime then assigns the wallpaper to that display only.
pub fn play_to(
    video: &str,
    poster: &str,
    fit: &str,
    settings: &Value,
    output: &str,
) -> Result<Value, String> {
    let file = write_settings(settings)?;
    let file = file.to_string_lossy().into_owned();
    // The engine has one verb per media kind: videos take a poster,
    // images and GIFs are their own poster.
    let kind = crate::media_jobs::media_kind_for_path(std::path::Path::new(video));
    let verb = match kind {
        "image" => "--set-image",
        "gif" => "--set-gif",
        "web" => "--set-web",
        "scene" => "--set-scene",
        _ => "--set-video",
    };
    let mut args = vec![verb, video];
    if kind == "video" {
        args.push("--poster");
        args.push(poster);
    }
    args.extend(["--fit", fit, "--settings-file", &file]);
    if !output.is_empty() {
        args.push("--output");
        args.push(output);
    }
    call(&args)
}

/// Sends a full per-monitor assignment set (`assign` verb): one
/// assignment per monitor, each with its own wallpaper/poster/fit and
/// the shared playback settings document. CLI form `--assign-file`.
pub fn assign_monitors(assignments: &[Value], monitor_mode: &str) -> Result<Value, String> {
    let dir = state::dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join("assignments.json");
    std::fs::write(
        &path,
        serde_json::to_string_pretty(&Value::Array(assignments.to_vec())).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let file = path.to_string_lossy().into_owned();
    call(&["--assign-file", &file, "--monitor-mode", monitor_mode])
}

pub fn set_settings(settings: &Value) -> Result<Value, String> {
    let file = write_settings(settings)?;
    let file = file.to_string_lossy().into_owned();
    call(&["--settings", "--settings-file", &file])
}

pub fn pause() -> Result<Value, String> {
    call(&["--pause"])
}

pub fn resume() -> Result<Value, String> {
    call(&["--resume"])
}

pub fn next() -> Result<Value, String> {
    call(&["--next"])
}

pub fn stop() -> Result<Value, String> {
    call(&["--stop"])
}

pub fn set_monitor_mode(mode: &str) -> Result<Value, String> {
    call(&["--monitor-mode", mode])
}

/// Runs one of the engine CLI's own startup verbs in a short-lived child.
/// They are answered before the runtime takes the single-instance pipe, so the
/// pipe path cannot carry them: while an engine was playing, toggling Start
/// with Windows wrote the studio's Run value but never the logon task, and
/// under rustyfiles as shell (no Explorer at logon) nothing booted the
/// wallpaper after a reboot (issue #5).
fn startup_verb(arg: &str) -> Result<Value, String> {
    let exe = engine_path()
        .ok_or_else(|| "rustywallpaper-engine.exe is not next to the studio".to_string())?;
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let output = Command::new(exe)
        .arg(arg)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&output.stdout);
    let text = text.trim();
    serde_json::from_str(text).map_err(|_| format!("startup verb gave no json: {text}"))
}

/// Registers/removes autostart. The resident stub owns the tray and
/// hotkey now, so the Logon entry boots `--resident` (which spawns
/// the engine `--start` at boot); the engine's zero-delay logon task
/// (`--autostart`) is written too, since a non-Explorer shell never
/// runs the Run value (issue #5).
pub fn set_startup(enabled: bool) -> Result<Value, String> {
    crate::resident::set_startup(enabled);
    startup_verb(if enabled {
        "--register-startup"
    } else {
        "--unregister-startup"
    })
}

/// Whether autostart is registered: the resident's Run value, or the
/// engine's logon task. The task is what boots the wallpaper under a
/// non-Explorer shell, where the Run value is never run (issue #5).
pub fn query_startup() -> Result<Value, String> {
    let resident = crate::resident::startup_enabled();
    if resident {
        return Ok(serde_json::json!({ "enabled": true }));
    }
    startup_verb("--query-startup")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counters_alone_do_not_make_a_status_different() {
        let old = Now { state: "video".into(), presents: 10, uptime_s: 1.0, ..Now::default() };
        let later = Now { presents: 70, uptime_s: 2.2, private_mb: 90.0, decoders: 1, ..old.clone() };
        assert!(old != later && old.same_apart_from_counters(&later));
        let paused = Now { paused: true, ..later.clone() };
        assert!(!later.same_apart_from_counters(&paused));
        let covered = Now { blocker: "covered".into(), ..later.clone() };
        assert!(!later.same_apart_from_counters(&covered));
    }
}
