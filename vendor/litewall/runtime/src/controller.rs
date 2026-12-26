//! Runtime control owner: desktop topology, up to 8 output hosts, coverage
//! leases, event-driven media admission, tray, IPC commands and diagnostics.

use crate::playlists;
use litewall_core::adaptive::{
    compute_adaptive_profile, compute_adaptive_profile_scoped, is_effectively_covered,
    AdaptiveGovernor, AdaptiveMode,
    AdaptiveProfile, HardwareTier,
};
use litewall_core::blocker::{playback_blocker, BlockerInput};
use litewall_core::build;
use litewall_core::config::{Command, Config, OutputAssignment, infer_media_kind, is_media_kind, media_kind_for_path};
use litewall_core::coverage::{
    Certificate, Coalescer, State as CoverageState, Token, CERTIFICATE_AGE_US,
};
use litewall_core::output_policy::output_policy;
use litewall_core::output_selection::{
    heal_config_assignments, merge_assignment_resolved, resolve_outputs, resolve_target,
    PRIMARY_TARGET,
};
use litewall_core::output_topology::OutputMapping;
use litewall_core::playlist::{Playlist, PlaylistCursor, Rng};
use litewall_core::policy::{
    self, Generations, Policy, APP_RULE, DESKTOP_COVERED, FOCUSED_APP, FULLSCREEN, INVALID_HOST,
    LOCKED, PAUSED, REMOTE, SAVER, STOPPING, SUSPENDING,
};
use litewall_core::presenters::{OutputIdentity, OutputRecord};
use litewall_core::resource_gate::ResourceGate;
use litewall_core::session_gate::SessionGate;
use litewall_core::settings::{auto_switch_signature, sync_global_behavior};
use litewall_core::start_menu::StartMenuSettings;
use litewall_core::startup_trace::{startup_trace, Stage};
use litewall_core::taskbar::TaskbarSettings;
use litewall_core::taskbar_hud::TaskbarHudSettings;
use litewall_core::widgets::WidgetsSettings;
use litewall_core::trace::RENEWAL_LEAD_US;
use litewall_core::updates::UpdateInfo;
use litewall_core::{now_us, Error, Json, Result};
use litewall_media::{
    Binding, MediaSwapRequest, VideoSession, WallpaperPreloader, VIDEO_FAILED_MESSAGE,
    VIDEO_READY_MESSAGE, VIDEO_RETIRED_MESSAGE, VIDEO_WAITING_MESSAGE,
};
use litewall_win::coverage::{CoverageClassifier, CoverageSnapshot};
use litewall_win::desktop::{
    exclusive_d3d_fullscreen_active, foreground_process_name, inspect_topology,
    is_desktop_shell_overlay, observe_foreground, DesktopHost, Topology, CONTROLLER_CLASS,
    CONTROL_CLASS, HOST_DESTROYED_MESSAGE,
};
use litewall_win::error::{hr, require};
use litewall_win::handles::OwnedHandle;
use litewall_win::hotkeys::{GlobalHotkeys, HotkeyAction, WM_HOTKEY_MSG};
use litewall_win::ipc::PipeServer;
use litewall_win::qos::{QosMode, ThreadQos};
use litewall_win::session::{
    is_remote_session, local_hour_minute, power_snapshot, read_session, system_uses_light_theme,
};
use litewall_win::start_menu::StartMenuController;
use litewall_win::strings::to_wide;
use litewall_win::taskbar::{TapStatus, TaskbarController};
use litewall_win::taskbar_hud::{HudTaskbarContext, TaskbarHudController};
use litewall_win::telemetry::SystemTelemetry;
use litewall_win::tray::{Action as TrayAction, RuntimeTray, TRAY_CALLBACK};
use litewall_win::widgets::DesktopWidgetsController;
use litewall_win::{fileio, imaging, paths, strings, wallpaper};
use std::collections::{BTreeMap, VecDeque};
use crate::playlists::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, RECT, WAIT_OBJECT_0, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{
    CreateMemoryResourceNotification, HighMemoryResourceNotification, LowMemoryResourceNotification,
};
use windows::Win32::System::Power::{
    RegisterPowerSettingNotification, UnregisterPowerSettingNotification, POWERBROADCAST_SETTING,
};
use windows::Win32::System::RemoteDesktop::{
    WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
};
use windows::Win32::System::SystemServices::{
    GUID_ACDC_POWER_SOURCE, GUID_CONSOLE_DISPLAY_STATE, GUID_POWER_SAVING_STATUS,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, OpenProcess, SetPriorityClass,
    HIGH_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, FindWindowW,
    GetClassNameW, GetForegroundWindow, GetWindowLongPtrW, GetWindowRect,
    GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, IsZoomed,
    MsgWaitForMultipleObjectsEx, PeekMessageW, PostMessageW, RegisterClassExW,
    RegisterWindowMessageW, ShowWindow, TranslateMessage, DEVICE_NOTIFY_WINDOW_HANDLE,
    GWL_EXSTYLE, MSG, PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMESUSPEND, PBT_APMSUSPEND,
    PBT_POWERSETTINGCHANGE, QS_ALLINPUT, SW_SHOWNOACTIVATE, WINEVENT_OUTOFCONTEXT,
    WINEVENT_SKIPOWNPROCESS, WM_APP, WM_CLOSE, WM_COMMAND, WM_DEVICECHANGE, WM_DISPLAYCHANGE,
    WM_DPICHANGED, WM_ENDSESSION, WM_NCCREATE, WM_NCDESTROY, WM_POWERBROADCAST, WM_QUERYENDSESSION,
    WM_SETTINGCHANGE, WM_WTSSESSION_CHANGE, WNDCLASSEXW, WS_EX_APPWINDOW, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP,
};

const VISIBILITY_MESSAGE: u32 = WM_APP + 7;
const COVERAGE_MESSAGE: u32 = WM_APP + 8;
const STARTUP_HOUSEKEEPING_MESSAGE: u32 = WM_APP + 11;
pub(crate) const INBOX_WAKE_MESSAGE: u32 = WM_APP + 12;
const UI_REFRESH_MESSAGE: u32 = WM_APP + 43;
const WIDGETS_EVENT_MESSAGE: u32 = WM_APP + 46;

#[derive(Clone, Debug)]
pub(crate) enum QueuedPower {
    Suspend,
    Resume,
    Setting { guid: windows::core::GUID, value: u32 },
}

#[derive(Clone, Debug)]
pub(crate) enum QueuedMsg {
    TaskbarCreated,
    HostDestroyed { host: u64 },
    VideoReady { host: u64 },
    VideoFailed { host: u64 },
    VideoWaiting,
    VideoRetired,
    Visibility,
    Coverage,
    TrayCallback { lparam: isize },
    TrayCommand { id: u32 },
    Hotkey { id: i32 },
    ThemeChanged,
    Power(QueuedPower),
    WtsSessionChange,
    DisplayChange,
    DeviceChange { event_type: u32 },
    WidgetsEvent,
    UpdateCheckDone { info: Option<UpdateInfo> },
    Shutdown,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct QueuedWinEvent {
    pub(crate) event: u32,
    pub(crate) hwnd: isize,
    pub(crate) object: i32,
    pub(crate) child: i32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum AutoSwitchTrigger {
    Periodic,
    SystemEvent,
    UserConfigChanged,
}

#[derive(Default)]
pub(crate) struct CallbackInbox {
    pub(crate) hwnd: isize,
    pub(crate) taskbar_message: u32,
    pub(crate) wake_posted: bool,
    pub(crate) msgs: VecDeque<QueuedMsg>,
    pub(crate) events: VecDeque<QueuedWinEvent>,
}

pub(crate) static SHUTDOWN_SIGNALED: AtomicBool = AtomicBool::new(false);

pub(crate) fn inbox() -> &'static Mutex<CallbackInbox> {
    static INSTANCE: OnceLock<Mutex<CallbackInbox>> = OnceLock::new();
    INSTANCE.get_or_init(|| Mutex::new(CallbackInbox::default()))
}

fn base_generations() -> Generations {
    Generations::new()
}

/// Converts one litewall `Json` value into the serde_json shape frame-web's
/// `apply_user_properties` expects.
fn json_to_serde(value: &Json) -> serde_json::Value {
    match value {
        Json::Null => serde_json::Value::Null,
        Json::Bool(b) => serde_json::Value::Bool(*b),
        Json::Number(n) => serde_json::Number::from_f64(*n)
            .map(serde_json::Value::Number)
            .unwrap_or(serde_json::Value::Null),
        Json::String(s) => serde_json::Value::String(s.clone()),
        Json::Array(items) => {
            serde_json::Value::Array(items.iter().map(json_to_serde).collect())
        }
        Json::Object(map) => serde_json::Value::Object(
            map.iter()
                .map(|(k, v)| (k.clone(), json_to_serde(v)))
                .collect(),
        ),
    }
}

fn saved_scene_props(targets: &[Target]) -> BTreeMap<String, serde_json::Value> {
    let mut props = BTreeMap::new();
    let Some(dir) = targets
        .iter()
        .find(|t| t.kind == "scene")
        .map(|t| std::path::PathBuf::from(&t.assignment.path))
    else {
        return props;
    };
    let key = std::fs::canonicalize(&dir)
        .unwrap_or_else(|_| dir.clone())
        .to_string_lossy()
        .into_owned();
    if let Ok(directory) = paths::data_directory() {
        if let Ok(text) = std::fs::read_to_string(directory.join("web-props.json")) {
            if let Ok(doc) = serde_json::from_str::<serde_json::Value>(&text) {
                if let Some(over) = doc.get(&key).and_then(|v| v.as_object()) {
                    for (name, value) in over {
                        props.insert(name.clone(), value.clone());
                    }
                }
            }
        }
    }
    props
}

/// The web property edits saved by the studio (`web-props.json`) and the
/// `directory` properties of the first web project, for a cold start with no
/// studio running to push them.
fn saved_web_state(
    targets: &[Target],
) -> (
    BTreeMap<String, serde_json::Value>,
    BTreeMap<String, String>,
) {
    let mut props = BTreeMap::new();
    let mut dirs = BTreeMap::new();
    let Some(dir) = targets
        .iter()
        .find(|t| t.kind == "web")
        .map(|t| std::path::PathBuf::from(&t.assignment.path))
    else {
        return (props, dirs);
    };
    let key = std::fs::canonicalize(&dir)
        .unwrap_or_else(|_| dir.clone())
        .to_string_lossy()
        .into_owned();
    if let Ok(directory) = paths::data_directory() {
        if let Ok(text) = std::fs::read_to_string(directory.join("web-props.json")) {
            if let Ok(doc) = serde_json::from_str::<serde_json::Value>(&text) {
                if let Some(over) = doc.get(&key).and_then(|v| v.as_object()) {
                    for (name, value) in over {
                        props.insert(name.clone(), value.clone());
                    }
                }
            }
        }
    }
    if let Ok(text) = std::fs::read_to_string(dir.join("project.json")) {
        if let Ok(doc) = serde_json::from_str::<serde_json::Value>(&text) {
            if let Some(properties) = doc.get("properties").and_then(|v| v.as_object()) {
                for (name, def) in properties {
                    if def.get("type").and_then(|t| t.as_str()) != Some("directory") {
                        continue;
                    }
                    let value = props
                        .get(name)
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string())
                        .or_else(|| {
                            def.get("value")
                                .and_then(|v| v.as_str())
                                .map(|s| s.to_string())
                        })
                        .unwrap_or_default();
                    if value.is_empty() {
                        continue;
                    }
                    let path = std::path::Path::new(&value);
                    let resolved = if path.is_absolute() {
                        path.to_path_buf()
                    } else {
                        dir.join(path)
                    };
                    if resolved.is_dir() {
                        dirs.insert(name.clone(), resolved.to_string_lossy().into_owned());
                    }
                }
            }
        }
    }
    (props, dirs)
}

pub(crate) struct Target {
    pub(crate) mapping: OutputMapping,
    pub(crate) assignment: OutputAssignment,
    /// `media_kind_for_path` of the assignment, kept because that call reads the disk and the
    /// main loop asks on every wake-up.
    pub(crate) kind: &'static str,
    pub(crate) media: Arc<OutputRecord>,
    pub(crate) host: DesktopHost,
    pub(crate) classifier: CoverageClassifier,
    pub(crate) certificate: Certificate,
    pub(crate) coalescer: Coalescer,
    pub(crate) local_mask: u32,
    pub(crate) dynamic: bool,
    pub(crate) ready: bool,
    pub(crate) poster_verified: bool,
    pub(crate) poster_error: String,
    pub(crate) proof: Token,
    pub(crate) topology_id: u64,
    pub(crate) notified_mask: u32,
    pub(crate) released: bool,
    /// A web or scene output that other windows cover (see `sync_session_coverage`).
    pub(crate) hidden: bool,
}

/// How often the audio spectrum is pushed to a web wallpaper that listens to it.
const WEB_AUDIO_PERIOD: Duration = Duration::from_millis(33);
/// How often the desktop cursor is sampled for web wallpapers.
const WEB_MOUSE_PERIOD: Duration = Duration::from_millis(16);

impl Target {
    /// Whether this output plays a live wallpaper of `kind`.
    fn shows(&self, kind: &str) -> bool {
        self.dynamic && self.kind == kind
    }

    /// Web and scene outputs play in their own sessions, without the media presenter: coverage
    /// reaches them through `sync_session_coverage` and not through the admission gates.
    fn in_session(&self) -> bool {
        self.shows("web") || self.shows("scene")
    }

    /// Whether other windows cover this output. Any event of the covering window revokes the
    /// certificate until the next look, at most 50 ms later; the last answer stands meanwhile,
    /// so that typing in a maximized window does not resume and pause the wallpaper each time.
    fn covered_until_next_look(&self) -> bool {
        self.certificate.positive || (self.hidden && self.coalescer.dirty)
    }
}

pub(crate) struct Rotation {
    playlist: Playlist,
    cursor: PlaylistCursor,
    due: Option<Instant>,
    eligible: bool,
}

pub(crate) struct Controller {
    pub(crate) window: HWND,
    pub(crate) taskbar_message: u32,
    pub(crate) tray: RuntimeTray,
    pub(crate) qos: ThreadQos,
    pub(crate) hooks: Vec<HWINEVENTHOOK>,
    pub(crate) power_notifications: Vec<windows::Win32::System::Power::HPOWERNOTIFY>,
    pub(crate) wts: bool,
    pub(crate) memory_low: Option<OwnedHandle>,
    pub(crate) memory_high: Option<OwnedHandle>,
    pub(crate) memory_low_active: bool,
    pub(crate) kernel_memory_low: bool,
    pub(crate) soft_memory_recheck_at: Option<Instant>,
    /// Last periodic idle trim (media pools + working set), so a
    /// long-running engine doesn't hold its warm-up footprint
    /// forever. Trimming is cheap and only touches cold pages.
    pub(crate) last_idle_trim_at: Option<Instant>,
    pub(crate) last_memory_pressure: litewall_win::session::MemoryPressure,
    pub(crate) memory_query_ok: bool,
    pub(crate) memory_transitions: u64,
    pub(crate) saver_active: bool,
    pub(crate) energy_saver_active: bool,
    pub(crate) ac_dc: u8,
    pub(crate) session_gate: SessionGate,
    pub(crate) resource_gate: ResourceGate,
    pub(crate) policy: Policy,
    pub(crate) config: Config,
    pub(crate) directory: std::path::PathBuf,
    pub(crate) targets: Vec<Target>,
    pub(crate) media: Option<VideoSession>,
    /// WebView2 web wallpaper session (frame-web views on the output hosts).
    pub(crate) web: Option<crate::web::WebSession>,
    /// Every web output is hidden behind other windows (see `sync_session_coverage`).
    pub(crate) web_covered: bool,
    /// wgpu scene wallpaper session (frame-render swapchains on the output hosts).
    pub(crate) scene: Option<crate::scene::SceneSession>,
    pub(crate) scene_lost_at: Option<Instant>,
    /// User-property edits last sent for scene wallpapers; applied to the
    /// renderer on start and on every reload.
    pub(crate) scene_props: BTreeMap<String, serde_json::Value>,
    /// Coverage rests while a still scene sits parked (see `refresh_scene_coverage_rest`).
    pub(crate) scene_rest: crate::scene::SceneRest,
    /// User-property edits last sent for web wallpapers; re-applied when a
    /// web session starts so they survive a restart or a wallpaper switch.
    pub(crate) web_props: BTreeMap<String, serde_json::Value>,
    /// WASAPI loopback spectrum worker for web walls registering an audio
    /// listener (started on demand, stopped when no view wants audio).
    pub(crate) web_audio: litewall_win::widget_providers::StereoSpectrumWorker,
    pub(crate) web_audio_pushed: Option<Instant>,
    /// Folder bindings for `directory` web properties (name -> folder path),
    /// re-applied when a web session starts.
    pub(crate) web_dirs: BTreeMap<String, String>,
    /// Last time the bound folders were re-listed for file-change notifications.
    pub(crate) web_dirs_at: Option<Instant>,
    /// GSMTC media-session worker feeding web media listeners, and the last
    /// snapshot pushed to the page.
    pub(crate) web_media: litewall_win::widget_providers::MediaSessionWorker,
    pub(crate) web_media_last: Option<litewall_win::widget_providers::MediaSessionInfo>,
    /// Last cursor sample forwarded to a web view (x, y, primary button).
    pub(crate) web_mouse_last: Option<(i32, i32, bool)>,
    pub(crate) web_mouse_at: Option<Instant>,
    pub(crate) preloader: WallpaperPreloader,
    pub(crate) last_video: Json,
    pub(crate) completed_counters: Json,
    pub(crate) shell_process: Option<OwnedHandle>,
    pub(crate) topology: Topology,
    pub(crate) generations: Generations,
    pub(crate) assignment_epoch: u64,
    pub(crate) next_host: u64,
    pub(crate) next_output_id: u64,
    pub(crate) next_incarnation: u64,
    pub(crate) topology_id: u64,
    pub(crate) output_ids: BTreeMap<String, u64>,
    pub(crate) session_generation: u64,
    pub(crate) state: String,
    pub(crate) error: String,
    pub(crate) recovery_reason: String,
    pub(crate) shutdown: bool,
    pub(crate) rotations: BTreeMap<String, Rotation>,
    pub(crate) rng: Rng,
    pub(crate) started: Instant,
    pub(crate) run_deadline: Option<Instant>,
    pub(crate) needs_rebuild: bool,
    pub(crate) rebuild_at: Option<Instant>,
    pub(crate) suspended_restore: bool,
    pub(crate) resource_restore: bool,
    pub(crate) resource_retry_at: Option<Instant>,
    pub(crate) resource_retry_attempts: u32,
    pub(crate) visibility_dirty: bool,
    pub(crate) coverage_msg_posted: bool,
    pub(crate) gate_dirty: bool,
    pub(crate) foreground: HWND,
    pub(crate) notifications_sent: u32,
    pub(crate) unresolved_outputs: Vec<String>,
    pub(crate) recovery_attempts: u32,
    pub(crate) recovery_count: u64,
    pub(crate) last_ready_at: Option<Instant>,
    pub(crate) hotkeys: GlobalHotkeys,
    pub(crate) foreground_app: String,
    pub(crate) paused_by_app_rule: bool,
    pub(crate) auto_switch_slot: String,
    pub(crate) last_auto_switch_applied_slot: String,
    pub(crate) last_auto_switch_check: Option<Instant>,
    pub(crate) in_auto_switch: bool,
    pub(crate) available_update: Option<UpdateInfo>,
    pub(crate) last_update_spawn: Option<Instant>,
    pub(crate) update_check_in_flight: bool,
    pub(crate) taskbar_settings: TaskbarSettings,
    pub(crate) taskbar: TaskbarController,
    pub(crate) taskbar_hud_settings: TaskbarHudSettings,
    pub(crate) taskbar_hud: TaskbarHudController,
    pub(crate) taskbar_hud_dirty: bool,
    pub(crate) telemetry: SystemTelemetry,
    pub(crate) widgets_settings: WidgetsSettings,
    pub(crate) widgets: DesktopWidgetsController,
    pub(crate) widgets_dirty: bool,
    pub(crate) wallpaper_fps_sample: Option<(u64, Instant)>,
    pub(crate) last_wallpaper_fps: f32,
    pub(crate) start_menu_settings: StartMenuSettings,
    pub(crate) start_menu: StartMenuController,
    pub(crate) taskbar_dirty: bool,
    pub(crate) taskbar_dirty_at: Option<Instant>,
    pub(crate) taskbar_last_eval: Option<Instant>,
    pub(crate) taskbar_recheck_until: Option<Instant>,
    pub(crate) taskbar_status_sig: (bool, TapStatus, u32, u8),
    pub(crate) last_taskbar_metrics_seq: u32,
    pub(crate) taskbar_recreate_times: VecDeque<Instant>,
    pub(crate) start_menu_dirty: bool,
    pub(crate) start_menu_last_eval: Option<Instant>,
    pub(crate) start_menu_recheck_until: Option<Instant>,
    pub(crate) start_menu_status_sig: (bool, TapStatus, u32, u8),
    pub(crate) visibility_dirty_at: Option<Instant>,
    pub(crate) last_fullscreen_active: bool,
    pub(crate) last_ui_notify: Option<Instant>,
    pub(crate) last_status_persist: Option<Instant>,
    /// hot swaps answer the command first and write config/status/recent from the idle loop
    pub(crate) pending_config: bool,
    pub(crate) pending_status: bool,
    pub(crate) pending_recent: bool,
    pub(crate) boot_boost_until: Option<Instant>,
    pub(crate) hibernated: bool,
    pub(crate) hibernate_due_at: Option<Instant>,
    pub(crate) hibernated_count: u64,
    pub(crate) adaptive_tier: HardwareTier,
    pub(crate) adaptive_tier_verified: bool,
    pub(crate) adaptive_governor: AdaptiveGovernor,
    pub(crate) adaptive_profile: AdaptiveProfile,
    pub(crate) last_gov_sample_at: Option<Instant>,
    /// Process CPU sampled every two seconds regardless of what is playing
    /// (the governor only samples video): the last 30 readings, percent of
    /// one core, newest last — what the studio's CPU trace draws.
    pub(crate) cpu_hist_prev: Option<(Instant, u64)>,
    pub(crate) cpu_history: std::collections::VecDeque<f32>,
    pub(crate) last_gov_cpu_100ns: u64,
    pub(crate) last_gov_drops: u64,
    pub(crate) logical_cpus: u32,
}

impl Controller {
    /// Single-output mode filter: when `only_output` is set, true only
    /// for the one named output ("primary", a monitor device path, or a
    /// stable identity). Everything else skips target/presenter build
    /// entirely — no host window, no swapchain, no surface copies.
    pub(crate) fn only_output_match(config_only: &str, mapping: &OutputMapping) -> bool {
        if config_only.is_empty() {
            return true;
        }
        if config_only == PRIMARY_TARGET {
            return mapping.primary;
        }
        mapping.monitor == config_only || mapping.stable_identity == config_only
    }

    pub fn create() -> Result<Box<Self>> {
        let directory = paths::data_directory()?;
        let (logical_cpus_raw, total_ram_mb) = litewall_win::session::system_cpu_and_ram();
        let logical_cpus = logical_cpus_raw.max(1);
        let preliminary_tier =
            if logical_cpus <= 2 || (total_ram_mb > 0 && total_ram_mb < 4096) {
                HardwareTier::Legacy
            } else if logical_cpus <= 4 || (total_ram_mb > 0 && total_ram_mb < 8192) {
                HardwareTier::Standard
            } else {
                HardwareTier::Modern
            };
        let initial_adaptive_profile =
            compute_adaptive_profile(preliminary_tier, AdaptiveMode::Auto, 0, false);
        SHUTDOWN_SIGNALED.store(false, Ordering::Release);
        {
            let mut box_q = inbox().lock().unwrap();
            box_q.msgs.clear();
            box_q.events.clear();
            box_q.wake_posted = false;
            box_q.hwnd = 0;
            box_q.taskbar_message = 0;
        }
        let mut controller = Box::new(Self {
            window: HWND::default(),
            taskbar_message: 0,
            tray: RuntimeTray::new(),
            qos: ThreadQos::new(),
            hooks: Vec::new(),
            power_notifications: Vec::new(),
            wts: false,
            memory_low: None,
            memory_high: None,
            memory_low_active: false,
            kernel_memory_low: false,
            soft_memory_recheck_at: None,
            last_idle_trim_at: None,
            last_memory_pressure: litewall_win::session::MemoryPressure::default(),
            memory_query_ok: false,
            memory_transitions: 0,
            saver_active: false,
            energy_saver_active: false,
            ac_dc: 255,
            session_gate: SessionGate::default(),
            resource_gate: ResourceGate::default(),
            policy: Policy::new(0),
            config: Config::default(),
            directory,
            targets: Vec::new(),
            media: None,
            web: None,
            web_covered: false,
            scene: None,
            scene_lost_at: None,
            scene_props: BTreeMap::new(),
            scene_rest: crate::scene::SceneRest::default(),
            web_props: BTreeMap::new(),
            web_audio: litewall_win::widget_providers::StereoSpectrumWorker::new(),
            web_audio_pushed: None,
            web_dirs: BTreeMap::new(),
            web_dirs_at: None,
            web_media: litewall_win::widget_providers::MediaSessionWorker::new(),
            web_media_last: None,
            web_mouse_last: None,
            web_mouse_at: None,
            preloader: WallpaperPreloader::new(),
            last_video: Json::object(),
            completed_counters: Json::object(),
            shell_process: None,
            topology: Topology::default(),
            generations: base_generations(),
            assignment_epoch: 1,
            next_host: 1,
            next_output_id: 0,
            next_incarnation: 0,
            topology_id: 0,
            output_ids: BTreeMap::new(),
            session_generation: 1,
            state: "starting".into(),
            error: String::new(),
            recovery_reason: String::new(),
            shutdown: false,
            rotations: BTreeMap::new(),
            rng: Rng::from_entropy(),
            started: Instant::now(),
            run_deadline: None,
            needs_rebuild: false,
            rebuild_at: None,
            suspended_restore: false,
            resource_restore: false,
            resource_retry_at: None,
            resource_retry_attempts: 0,
            visibility_dirty: true,
            coverage_msg_posted: false,
            gate_dirty: false,
            foreground: HWND::default(),
            notifications_sent: 0,
            unresolved_outputs: Vec::new(),
            recovery_attempts: 0,
            recovery_count: 0,
            last_ready_at: None,
            hotkeys: GlobalHotkeys::new(),
            foreground_app: String::new(),
            paused_by_app_rule: false,
            auto_switch_slot: String::new(),
            last_auto_switch_applied_slot: String::new(),
            last_auto_switch_check: None,
            in_auto_switch: false,
            available_update: litewall_win::updates::load_state().available,
            last_update_spawn: None,
            update_check_in_flight: false,
            taskbar_settings: TaskbarSettings::default(),
            taskbar: TaskbarController::new(),
            taskbar_hud_settings: TaskbarHudSettings::default(),
            taskbar_hud: TaskbarHudController::new(),
            taskbar_hud_dirty: false,
            telemetry: SystemTelemetry::new(),
            widgets_settings: WidgetsSettings::default(),
            widgets: DesktopWidgetsController::new(),
            widgets_dirty: false,
            wallpaper_fps_sample: None,
            last_wallpaper_fps: 0.0,
            start_menu_settings: StartMenuSettings::default(),
            start_menu: StartMenuController::new(),
            taskbar_dirty: false,
            taskbar_dirty_at: None,
            taskbar_last_eval: None,
            taskbar_recheck_until: None,
            taskbar_status_sig: (false, TapStatus::Disabled, 0, 0),
            last_taskbar_metrics_seq: 0,
            taskbar_recreate_times: VecDeque::new(),
            start_menu_dirty: false,
            start_menu_last_eval: None,
            start_menu_recheck_until: None,
            start_menu_status_sig: (false, TapStatus::Disabled, 0, 0),
            visibility_dirty_at: None,
            last_fullscreen_active: false,
            last_ui_notify: None,
            last_status_persist: None,
            pending_config: false,
            pending_status: false,
            pending_recent: false,
            boot_boost_until: None,
            hibernated: false,
            hibernate_due_at: None,
            hibernated_count: 0,
            adaptive_tier: preliminary_tier,
            adaptive_tier_verified: false,
            adaptive_governor: AdaptiveGovernor::new(),
            adaptive_profile: initial_adaptive_profile,
            last_gov_sample_at: None,
            cpu_hist_prev: None,
            cpu_history: std::collections::VecDeque::new(),
            last_gov_cpu_100ns: 0,
            last_gov_drops: 0,
            logical_cpus,
        });
        controller.initialize()?;
        Ok(controller)
    }

    pub(crate) fn initialize(&mut self) -> Result<()> {
        self.qos.set(QosMode::Deadline);
        let class = to_wide(CONTROLLER_CLASS);
        let title = to_wide("RustyWallpaper controller");
        let module =
            unsafe { GetModuleHandleW(None) }.map_err(|_| Error::new("controller class"))?;
        let instance = windows::Win32::Foundation::HINSTANCE(module.0);
        let (big_icon, small_icon) = litewall_win::icon::load_app_icons(instance);
        let window_class = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            hInstance: instance,
            lpfnWndProc: Some(window_proc),
            lpszClassName: PCWSTR(class.as_ptr()),
            hIcon: big_icon,
            hIconSm: small_icon,
            ..Default::default()
        };
        let atom = unsafe { RegisterClassExW(&window_class) };
        if atom == 0 && litewall_win::error::last_error() != 1410 {
            return Err(litewall_win::error::win32_error(
                "controller class",
                litewall_win::error::last_error(),
            ));
        }
        let taskbar = to_wide("TaskbarCreated");
        self.taskbar_message = unsafe { RegisterWindowMessageW(PCWSTR(taskbar.as_ptr())) };
        self.window = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                PCWSTR(class.as_ptr()),
                PCWSTR(title.as_ptr()),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(instance),
                None,
            )
        }
        .map_err(|_| {
            litewall_win::error::win32_error("controller window", litewall_win::error::last_error())
        })?;
        litewall_win::icon::apply_window_icons(self.window, big_icon, small_icon);
        {
            let mut box_q = inbox().lock().unwrap();
            box_q.hwnd = self.window.0 as isize;
            box_q.taskbar_message = self.taskbar_message;
        }
        self.wts = unsafe { WTSRegisterSessionNotification(self.window, 0) }.is_ok();
        require(self.wts, "session events")?;
        for guid in [
            GUID_CONSOLE_DISPLAY_STATE,
            GUID_POWER_SAVING_STATUS,
            GUID_ACDC_POWER_SOURCE,
        ] {
            let notification = hr(
                unsafe {
                    RegisterPowerSettingNotification(
                        HANDLE(self.window.0),
                        &guid,
                        DEVICE_NOTIFY_WINDOW_HANDLE,
                    )
                },
                "power events",
            )?;
            self.power_notifications.push(notification);
        }
        self.memory_low = Some(
            OwnedHandle::new(hr(
                unsafe { CreateMemoryResourceNotification(LowMemoryResourceNotification) },
                "controller resource notifications",
            )?)
            .ok_or_else(|| Error::new("controller resource notifications"))?,
        );
        self.memory_high = Some(
            OwnedHandle::new(hr(
                unsafe { CreateMemoryResourceNotification(HighMemoryResourceNotification) },
                "controller resource notifications",
            )?)
            .ok_or_else(|| Error::new("controller resource notifications"))?,
        );
        for range in litewall_win::event_hooks::BETA_SESSION_HOOKS {
            let hook = unsafe {
                SetWinEventHook(
                    range.first,
                    range.last,
                    None,
                    Some(event_proc),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                )
            };
            if hook.0.is_null() {
                return Err(Error::new("foreground event subscriptions"));
            }
            self.hooks.push(hook);
        }
        self.session_snapshot(false);
        self.widgets
            .set_notify_target(self.window, WIDGETS_EVENT_MESSAGE);
        self.load_desktop_tools();
        Ok(())
    }

    pub(crate) fn load_desktop_tools(&mut self) {
        let tb_path = self.directory.join("taskbar.json");
        if tb_path.is_file() {
            if let Ok(parsed) =
                fileio::read_json(&tb_path, fileio::MESSAGE_LIMIT).and_then(|v| TaskbarSettings::parse(&v))
            {
                self.taskbar_settings = parsed;
            }
        }
        let sm_path = self.directory.join("start-menu.json");
        if sm_path.is_file() {
            if let Ok(parsed) = fileio::read_json(&sm_path, fileio::MESSAGE_LIMIT)
                .and_then(|v| StartMenuSettings::parse(&v))
            {
                self.start_menu_settings = parsed;
            }
        }
        let hud_path = self.directory.join("taskbar-hud.json");
        if hud_path.is_file() {
            if let Ok(parsed) = fileio::read_json(&hud_path, fileio::MESSAGE_LIMIT)
                .and_then(|v| TaskbarHudSettings::parse(&v))
            {
                self.taskbar_hud_settings = parsed;
            }
        }
        let wgt_path = self.directory.join("widgets.json");
        if wgt_path.is_file() {
            if let Ok(parsed) = fileio::read_json(&wgt_path, fileio::MESSAGE_LIMIT)
                .and_then(|v| WidgetsSettings::parse(&v))
            {
                self.widgets_settings = parsed;
            }
        }
        if self.taskbar_settings.enabled {
            self.taskbar.apply(&self.taskbar_settings);
            self.taskbar_last_eval = Some(Instant::now());
            self.taskbar_status_sig = self.taskbar.status_signature();
            self.taskbar_recheck_until = if self.taskbar_status_sig.2 == 0 {
                Some(Instant::now() + Duration::from_secs(20))
            } else {
                None
            };
        }
        if self.taskbar_hud_settings.enabled {
            self.taskbar_hud_dirty = true;
        }
        if self.widgets_settings.any_active() {
            self.widgets_dirty = true;
        }
        if self.start_menu_settings.enabled {
            self.start_menu.apply(&self.start_menu_settings);
            self.start_menu_last_eval = Some(Instant::now());
            self.start_menu_status_sig = self.start_menu.status_signature();
            self.start_menu_recheck_until = if self.start_menu_status_sig.2 == 0 {
                Some(Instant::now() + Duration::from_secs(15))
            } else {
                None
            };
        }
        self.sync_hotkeys();
    }

    pub(crate) fn hud_context(&self) -> HudTaskbarContext {
        let effective_style = if self.taskbar_settings.enabled {
            self.taskbar.effective_style().to_string()
        } else {
            "normal".to_string()
        };
        let bar_bounds = if self.taskbar_settings.enabled {
            self.taskbar.live_bar_bounds().1
        } else {
            Vec::new()
        };
        HudTaskbarContext {
            taskbar_enabled: self.taskbar_settings.enabled,
            effective_style,
            opacity: self.taskbar_settings.opacity,
            floating: self.taskbar_settings.floating,
            corner_radius: self.taskbar_settings.corner_radius.min(24) as u8,
            margin_x: self.taskbar_settings.margin_x.min(120) as u8,
            margin_y: self.taskbar_settings.margin_y.min(24) as u8,
            all_monitors: self.taskbar_settings.all_monitors,
            session_blocked: self.policy.has(SUSPENDING | LOCKED | policy::DISPLAY_OFF),
            bar_bounds,
        }
    }

    pub(crate) fn build_adaptive_directive_for(
        &self,
        profile: &AdaptiveProfile,
        boot_boost: bool,
    ) -> litewall_media::session::AdaptiveDirective {
        let mut d = Self::build_adaptive_directive(profile, boot_boost);
        // Battery layer: only while actually conserving. In Quality
        // mode the adaptive cap is off, but an explicit battery cap
        // still applies (the user asked for it knowingly).
        d.battery_fps_cap = if self.conserving() {
            self.config.settings.behavior.battery_fps_cap
        } else {
            0
        };
        d.buffered_frames = self.config.settings.behavior.buffered_frames;
        d
    }

    pub(crate) fn build_adaptive_directive(
        profile: &AdaptiveProfile,
        boot_boost: bool,
    ) -> litewall_media::session::AdaptiveDirective {
        litewall_media::session::AdaptiveDirective {
            render_scale_pct: profile.render_scale_pct,
            max_swapchain_size: profile.max_swapchain_size,
            adaptive_fps_cap: profile.adaptive_fps_cap,
            allow_crossfade: profile.allow_crossfade,
            media_eco_qos: profile.media_eco_qos,
            boot_boost,
            battery_fps_cap: 0,
            buffered_frames: 4,
        }
    }

    pub(crate) fn effective_hud_settings_for(
        settings: &TaskbarHudSettings,
        profile: &AdaptiveProfile,
    ) -> TaskbarHudSettings {
        let mut out = settings.clone();
        if profile.hud_min_refresh_ms > 0 {
            let min_ms = u16::try_from(profile.hud_min_refresh_ms).unwrap_or(u16::MAX);
            out.refresh_ms = out.refresh_ms.max(min_ms);
        }
        out
    }

    pub(crate) fn effective_hud_settings(&self) -> TaskbarHudSettings {
        Self::effective_hud_settings_for(&self.taskbar_hud_settings, &self.adaptive_profile)
    }

    pub(crate) fn recompute_adaptive_profile(&mut self, push_to_media: bool) {
        if let Some(tier) = self
            .media
            .as_ref()
            .and_then(|media| media.detected_hardware_tier())
        {
            self.adaptive_tier = tier;
            self.adaptive_tier_verified = true;
        }
        let mode = AdaptiveMode::parse(&self.config.settings.behavior.adaptive_mode);
        if mode == AdaptiveMode::Quality {
            self.adaptive_governor.reset();
        }
        let next = compute_adaptive_profile_scoped(
            self.adaptive_tier,
            mode,
            self.adaptive_governor.level(),
            self.conserving(),
            self.config.settings.behavior.render_scale_pct,
        );
        let threshold_changed =
            next.partial_occlusion_pct != self.adaptive_profile.partial_occlusion_pct;
        self.adaptive_profile = next;
        if threshold_changed {
            self.invalidate_all_coverage();
        }
        if push_to_media {
            if let Some(media) = &self.media {
                media.set_adaptive_directive(self.build_adaptive_directive_for(
                    &self.adaptive_profile,
                    self.boot_boost_until.is_some(),
                ));
            }
        }
    }

    pub(crate) fn governor_sampling_active(&self) -> bool {
        self.media.is_some()
            && !self.shutdown
            && !self.hibernated
            && matches!(self.config.kind.as_str(), "video" | "gif")
            && self.boot_boost_until.is_none()
            && self.policy.eligible()
            && self
                .targets
                .iter()
                .any(|t| t.dynamic && !t.released && t.ready)
    }

    /// One CPU reading every two seconds, percent of one core, kept for the
    /// last minute. Runs in every state; the governor's own sample is video-only.
    pub(crate) fn sample_cpu_history(&mut self) {
        let now = Instant::now();
        let Some((prev_at, prev_cpu)) = self.cpu_hist_prev else {
            self.cpu_hist_prev = Some((now, litewall_win::process::current_cpu_100ns()));
            return;
        };
        let dt = now.duration_since(prev_at);
        if dt < Duration::from_secs(2) {
            return;
        }
        let cpu = litewall_win::process::current_cpu_100ns();
        let wall_100ns = (dt.as_nanos() / 100).max(1) as f64;
        let pct = (cpu.saturating_sub(prev_cpu) as f64 / wall_100ns * 100.0) as f32;
        self.cpu_hist_prev = Some((now, cpu));
        self.cpu_history.push_back(pct.clamp(0.0, 800.0));
        while self.cpu_history.len() > 30 {
            self.cpu_history.pop_front();
        }
    }

    pub(crate) fn service_adaptive_governor(&mut self) {
        self.sample_cpu_history();
        if !self.adaptive_tier_verified
            && self
                .media
                .as_ref()
                .and_then(|media| media.detected_hardware_tier())
                .is_some()
        {
            self.recompute_adaptive_profile(true);
        }
        if !self.governor_sampling_active() {
            self.last_gov_sample_at = None;
            return;
        }
        let now = Instant::now();
        let Some(prev_at) = self.last_gov_sample_at else {
            self.last_gov_sample_at = Some(now);
            self.last_gov_cpu_100ns = litewall_win::process::current_cpu_100ns();
            self.last_gov_drops = self
                .media
                .as_ref()
                .map(|media| media.governor_metrics().0)
                .unwrap_or(0);
            return;
        };
        let dt = now.duration_since(prev_at);
        if dt < Duration::from_secs(4) {
            return;
        }
        let cpu_100ns = litewall_win::process::current_cpu_100ns();
        let (drops, sw_decode) = self
            .media
            .as_ref()
            .map(|media| media.governor_metrics())
            .unwrap_or((0, false));
        let wall_100ns = (dt.as_nanos() / 100).max(1) as f64;
        let cpu_delta = cpu_100ns.saturating_sub(self.last_gov_cpu_100ns) as f64;
        let process_cpu_pct =
            ((cpu_delta / (wall_100ns * f64::from(self.logical_cpus.max(1)))) * 100.0) as f32;
        let drop_delta = drops.saturating_sub(self.last_gov_drops);
        self.last_gov_sample_at = Some(now);
        self.last_gov_cpu_100ns = cpu_100ns;
        self.last_gov_drops = drops;

        let mode = AdaptiveMode::parse(&self.config.settings.behavior.adaptive_mode);
        let prev_level = self.adaptive_governor.level();
        let next_level = self.adaptive_governor.observe(
            process_cpu_pct,
            drop_delta,
            sw_decode,
            self.adaptive_tier,
            mode,
        );
        if next_level != prev_level {
            self.recompute_adaptive_profile(true);
            self.notify_ui();
        }
    }

    pub(crate) fn sync_taskbar_hud(&mut self, poll: bool) {
        self.taskbar_hud_dirty = false;
        if self.shutdown {
            return;
        }
        let ctx = self.hud_context();
        let effective = self.effective_hud_settings();
        self.taskbar_hud.sync_with_telemetry(
            &effective,
            &ctx,
            &mut self.telemetry,
            poll,
        );
    }

    pub(crate) fn current_wallpaper_fps(&mut self) -> f32 {
        if self.state != "video" || self.policy.has(PAUSED | SUSPENDING | LOCKED | FULLSCREEN) {
            self.wallpaper_fps_sample = None;
            self.last_wallpaper_fps = 0.0;
            return 0.0;
        }
        if let Some(ref media) = self.media {
            let snap = media.snapshot(false);
            let presents = snap
                .get("counters")
                .and_then(|c| c.num_field("presents"))
                .unwrap_or(0.0) as u64;
            let now = Instant::now();
            if let Some((prev_p, prev_t)) = self.wallpaper_fps_sample {
                let dt = now.duration_since(prev_t).as_secs_f32();
                if dt >= 0.4 {
                    if presents >= prev_p {
                        self.last_wallpaper_fps = ((presents - prev_p) as f32 / dt).clamp(0.0, 240.0);
                    }
                    self.wallpaper_fps_sample = Some((presents, now));
                }
            } else {
                self.wallpaper_fps_sample = Some((presents, now));
                let cap = self.config.settings.fps_cap;
                self.last_wallpaper_fps = if cap > 0 { cap as f32 } else { 60.0 };
            }
            self.last_wallpaper_fps
        } else {
            0.0
        }
    }

    pub(crate) fn foreground_is_desktop(&self) -> bool {
        let fg = unsafe { GetForegroundWindow() };
        if fg.0.is_null() || is_desktop_shell_overlay(fg) {
            return true;
        }
        let mut class = [0u16; 64];
        let len = unsafe { GetClassNameW(fg, &mut class) };
        if len <= 0 {
            return false;
        }
        let cname = strings::to_utf8_lossy(&class[..len as usize]);
        matches!(cname.as_str(), "Progman" | "WorkerW" | "SHELLDLL_DefView")
    }

    pub(crate) fn active_poster_path(&self) -> String {
        if !self.config.poster.is_empty() {
            return self.config.poster.clone();
        }
        self.config
            .assignments
            .first()
            .map(|a| a.poster.clone())
            .unwrap_or_default()
    }

    pub(crate) fn sync_widgets(&mut self, force_redraw: bool) {
        self.widgets_dirty = false;
        if self.shutdown {
            return;
        }
        let session_blocked = self.policy.has(SUSPENDING | LOCKED | policy::DISPLAY_OFF);
        let light_theme = system_uses_light_theme();
        let fps = self.current_wallpaper_fps();
        let fg_desk = self.foreground_is_desktop();
        let poster = self.active_poster_path();
        self.widgets.sync(
            &self.widgets_settings,
            &mut self.telemetry,
            session_blocked,
            light_theme,
            fps,
            &self.state,
            fg_desk,
            &poster,
            force_redraw,
        );
        if self.widgets.take_updates(&mut self.widgets_settings) {
            let _ = fileio::write_json(
                &self.directory.join("widgets.json"),
                &self.widgets_settings.json(),
            );
            self.notify_ui();
            self.persist_status_throttled();
        }
    }

    pub(crate) fn sync_taskbar(&mut self) {
        self.taskbar_dirty = false;
        if self.shutdown {
            return;
        }
        self.taskbar.apply(&self.taskbar_settings);
        self.taskbar_last_eval = Some(Instant::now());
        let sig = self.taskbar.status_signature();
        if sig.2 > 0 || !self.taskbar_settings.enabled {
            self.taskbar_recheck_until = None;
        }
        if sig != self.taskbar_status_sig {
            self.taskbar_status_sig = sig;
            self.notify_ui();
            self.persist_status_throttled();
        }
        if self.taskbar_hud_settings.enabled {
            self.sync_taskbar_hud(false);
        }
    }

    pub(crate) fn sync_start_menu(&mut self) {
        self.start_menu_dirty = false;
        if self.shutdown {
            return;
        }
        self.start_menu.apply(&self.start_menu_settings);
        self.start_menu_last_eval = Some(Instant::now());
        let sig = self.start_menu.status_signature();
        if sig.2 > 0 || !self.start_menu_settings.enabled {
            self.start_menu_recheck_until = None;
        }
        if sig != self.start_menu_status_sig {
            self.start_menu_status_sig = sig;
            self.notify_ui();
            self.persist_status_throttled();
        }
    }

    pub(crate) fn sync_hotkeys(&mut self) {
        if self.window.0.is_null() {
            self.hotkeys.unregister();
            return;
        }
        let wallpaper_hk = self.config.settings.behavior.hotkeys;
        let b = &self.config.settings.behavior;
        self.hotkeys.register_bindings_with_radial(
            self.window,
            wallpaper_hk,
            [
                b.hotkey_pause.as_str(),
                b.hotkey_mute.as_str(),
                b.hotkey_next.as_str(),
                b.hotkey_prev.as_str(),
            ],
            None,
        );
    }

    pub(crate) fn ensure_topology_outputs(&self) -> Vec<OutputMapping> {
        if !self.topology.outputs.is_empty() {
            self.topology.outputs.clone()
        } else {
            inspect_topology(false).outputs
        }
    }

    pub(crate) fn resolve_command_target(
        &self,
        outputs: &[OutputMapping],
        output: &str,
        identity: &str,
    ) -> (String, String) {
        if output.is_empty() {
            return (String::new(), String::new());
        }
        let sole = output == PRIMARY_TARGET;
        if let Some(mapping) = resolve_target(output, identity, outputs, sole) {
            return (mapping.monitor.clone(), mapping.stable_identity.clone());
        }
        if output == PRIMARY_TARGET {
            if let Some(target) = self
                .targets
                .iter()
                .find(|t| t.mapping.primary)
                .or_else(|| (self.targets.len() == 1).then(|| &self.targets[0]))
            {
                return (
                    target.mapping.monitor.clone(),
                    target.mapping.stable_identity.clone(),
                );
            }
        }
        (output.to_string(), identity.to_string())
    }

    pub(crate) fn heal_current_config(&mut self, outputs: &[OutputMapping]) -> bool {
        heal_config_assignments(&mut self.config, outputs)
    }

    pub(crate) fn current_auto_switch_slot_key(&self) -> String {
        let mode = self.config.settings.behavior.auto_switch_mode.as_str();
        if mode == "off" {
            return String::new();
        }
        let is_light = system_uses_light_theme();
        let (hour, _m, _s) = local_hour_minute();
        let slot = Self::auto_switch_slot_name(&self.config.settings.behavior, is_light, hour);
        if slot.is_empty() {
            String::new()
        } else {
            format!("{mode}:{slot}")
        }
    }

    pub(crate) fn record_manual_auto_switch_slot(&mut self) {
        if !self.in_auto_switch {
            self.last_auto_switch_applied_slot = self.current_auto_switch_slot_key();
        }
    }

    pub(crate) fn resolve_library_poster(&self, target_path: &str) -> String {
        let Ok(library) = playlists::read_library() else {
            return String::new();
        };
        let Some(items) = library.get("items").and_then(Json::as_array) else {
            return String::new();
        };
        let target_abs = Self::normalized_path_str(target_path);
        for item in items {
            let Some(path) = item.get("path").and_then(Json::as_str) else {
                continue;
            };
            if Self::normalized_path_str(path).eq_ignore_ascii_case(&target_abs) {
                if let Some(poster) = item.get("poster").and_then(Json::as_str) {
                    if !poster.is_empty() && std::path::Path::new(poster).is_file() {
                        return poster.to_string();
                    }
                }
            }
        }
        String::new()
    }

    pub(crate) fn handle_hotkey_action(&mut self, action: HotkeyAction) {
        match action {
            HotkeyAction::PauseResume => self.tray_action(TrayAction::PauseResume as u32),
            HotkeyAction::MuteToggle => self.tray_action(TrayAction::MuteToggle as u32),
            HotkeyAction::NextWallpaper => self.tray_action(TrayAction::Next as u32),
            HotkeyAction::PrevWallpaper => self.tray_action(TrayAction::Previous as u32),
            HotkeyAction::RadialMenu => {}
        }
    }

    pub(crate) fn auto_switch_deadline(&self) -> Option<Instant> {
        if !self.config.active || self.config.settings.behavior.auto_switch_mode != "schedule" {
            return None;
        }
        let (_h, m, s) = local_hour_minute();
        let elapsed_secs = u64::from(m.min(59)) * 60 + u64::from(s.min(59));
        let secs_to_next_hour = 3600u64.saturating_sub(elapsed_secs).max(1);
        Some(Instant::now() + Duration::from_secs(secs_to_next_hour))
    }

    pub(crate) fn auto_switch_slot_name(
        behavior: &litewall_core::settings::BehaviorSettings,
        is_light: bool,
        hour: u8,
    ) -> &'static str {
        match behavior.auto_switch_mode.as_str() {
            "theme" => {
                if is_light {
                    "light"
                } else {
                    "dark"
                }
            }
            "schedule" => {
                let h = hour % 24;
                let day = behavior.day_hour.min(23);
                let night = behavior.night_hour.min(23);
                let is_day = if day == night {
                    true
                } else if day < night {
                    h >= day && h < night
                } else {
                    h >= day || h < night
                };
                if is_day {
                    "day"
                } else {
                    "night"
                }
            }
            _ => "",
        }
    }

    pub(crate) fn normalized_path_str(raw: &str) -> String {
        paths::absolute(std::path::Path::new(raw))
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|_| raw.to_string())
    }

    pub(crate) fn apply_startup_auto_switch(&mut self) {
        if !self.config.active || self.config.settings.behavior.auto_switch_mode == "off" {
            self.auto_switch_slot.clear();
            self.last_auto_switch_applied_slot.clear();
            return;
        }
        self.last_auto_switch_check = Some(Instant::now());
        let is_light = system_uses_light_theme();
        let (hour, _m, _s) = local_hour_minute();
        let behavior = &self.config.settings.behavior;
        let slot_name = Self::auto_switch_slot_name(behavior, is_light, hour);
        self.auto_switch_slot = slot_name.into();
        let slot_key = if slot_name.is_empty() {
            String::new()
        } else {
            format!("{}:{slot_name}", behavior.auto_switch_mode)
        };
        self.last_auto_switch_applied_slot = slot_key;
        let Some((target_path, target_poster)) =
            litewall_core::settings::evaluate_auto_switch(behavior, is_light, hour)
        else {
            return;
        };
        let target_path = target_path.to_string();
        let mut target_poster = target_poster.to_string();
        let target_abs = Self::normalized_path_str(&target_path);
        let all_already_match = Self::normalized_path_str(&self.config.path)
            .eq_ignore_ascii_case(&target_abs)
            && self
                .config
                .assignments
                .iter()
                .all(|a| Self::normalized_path_str(&a.path).eq_ignore_ascii_case(&target_abs));
        if all_already_match {
            return;
        }
        let Ok(abs_path) = paths::absolute(std::path::Path::new(&target_path)) else {
            return;
        };
        let kind = media_kind_for_path(&target_path);
        if abs_path.to_string_lossy().starts_with(r"\\")
            || (kind != "web" && kind != "scene" && !abs_path.is_file())
        {
            return;
        }
        if kind == "video"
            && (target_poster.is_empty() || !std::path::Path::new(&target_poster).is_file())
        {
            target_poster = self.resolve_library_poster(&target_path);
        }
        let next_poster = if kind == "web" || kind == "scene" {
            String::new()
        } else if kind == "video" {
            if target_poster.is_empty() {
                return;
            }
            let Ok(abs_poster) = paths::absolute(std::path::Path::new(&target_poster)) else {
                return;
            };
            if imaging::validate_image(&abs_poster).is_err() {
                return;
            }
            abs_poster.to_string_lossy().to_string()
        } else {
            if imaging::validate_image(&abs_path).is_err() {
                return;
            }
            abs_path.to_string_lossy().to_string()
        };
        self.config.kind = kind.into();
        self.config.path = abs_path.to_string_lossy().to_string();
        self.config.poster = next_poster.clone();
        if self.config.monitor_mode == "per-monitor" && self.config.assignments.len() > 1 {
            for assignment in &mut self.config.assignments {
                assignment.path = self.config.path.clone();
                assignment.poster = next_poster.clone();
                assignment.playlist.clear();
                assignment.playlist_index = 0;
            }
        } else {
            self.config.assignments.clear();
        }
        self.persist_config();
    }

    pub(crate) fn service_auto_switch(&mut self, trigger: AutoSwitchTrigger) {
        if self.shutdown || !self.config.active {
            self.auto_switch_slot.clear();
            self.last_auto_switch_applied_slot.clear();
            return;
        }
        let mode = self.config.settings.behavior.auto_switch_mode.clone();
        if mode == "off" {
            self.auto_switch_slot.clear();
            self.last_auto_switch_applied_slot.clear();
            return;
        }
        if trigger == AutoSwitchTrigger::Periodic
            && self
                .last_auto_switch_check
                .is_some_and(|at| at.elapsed() < Duration::from_secs(15))
        {
            return;
        }
        self.last_auto_switch_check = Some(Instant::now());
        let is_light = system_uses_light_theme();
        let (hour, _m, _s) = local_hour_minute();
        let behavior = &self.config.settings.behavior;
        let slot_name = Self::auto_switch_slot_name(behavior, is_light, hour);
        self.auto_switch_slot = slot_name.into();
        let slot_key = if slot_name.is_empty() {
            String::new()
        } else {
            format!("{mode}:{slot_name}")
        };
        if trigger != AutoSwitchTrigger::UserConfigChanged
            && !slot_key.is_empty()
            && self.last_auto_switch_applied_slot == slot_key
        {
            return;
        }
        let Some((target_path, target_poster)) =
            litewall_core::settings::evaluate_auto_switch(behavior, is_light, hour)
        else {
            self.last_auto_switch_applied_slot = slot_key;
            return;
        };
        let target_path = target_path.to_string();
        let mut target_poster = target_poster.to_string();
        let kind = media_kind_for_path(&target_path);
        if kind != "web" && kind != "scene" && !std::path::Path::new(&target_path).is_file() {
            return;
        }
        if kind == "video"
            && (target_poster.is_empty() || !std::path::Path::new(&target_poster).is_file())
        {
            target_poster = self.resolve_library_poster(&target_path);
        }
        if kind == "video"
            && (target_poster.is_empty() || !std::path::Path::new(&target_poster).is_file())
        {
            return;
        }
        if kind != "video" && kind != "web" && kind != "scene" && target_poster.is_empty() {
            target_poster = target_path.clone();
        }
        self.last_auto_switch_applied_slot = slot_key;
        let target_abs = Self::normalized_path_str(&target_path);
        let already_matches = Self::normalized_path_str(&self.config.path)
            .eq_ignore_ascii_case(&target_abs)
            && self
                .config
                .assignments
                .iter()
                .all(|a| Self::normalized_path_str(&a.path).eq_ignore_ascii_case(&target_abs));
        if already_matches {
            return;
        }
        self.in_auto_switch = true;
        if self.config.monitor_mode == "per-monitor" && self.config.assignments.len() > 1 {
            let mut next_assignments = self.config.assignments.clone();
            for assignment in &mut next_assignments {
                assignment.path = target_path.clone();
                assignment.poster = target_poster.clone();
                assignment.playlist.clear();
                assignment.playlist_index = 0;
            }
            let mut assign = Command::default();
            assign.verb = "assign".into();
            assign.assignments = next_assignments;
            assign.monitor_mode = self.config.monitor_mode.clone();
            let _ = self.execute_inner(assign, None);
        } else {
            let mut command = Command::default();
            command.verb = match kind {
                "gif" => "set-gif",
                "image" => "set-image",
                "web" => "set-web",
                "scene" => "set-scene",
                _ => "set-video",
            }
            .into();
            command.path = target_path;
            command.poster = target_poster;
            command.fit = self.config.fit.clone();
            command.monitor_mode = self.config.monitor_mode.clone();
            command.output = String::new();
            command.settings = self.config.settings.clone();
            let _ = self.execute_inner(command, None);
        }
        self.in_auto_switch = false;
    }

    pub(crate) fn notify_ui(&mut self) {
        if self
            .last_ui_notify
            .is_some_and(|t| t.elapsed() < Duration::from_millis(200))
        {
            return;
        }
        let name = to_wide(CONTROL_CLASS);
        if let Ok(window) = unsafe { FindWindowW(PCWSTR(name.as_ptr()), None) } {
            if !window.0.is_null() {
                let _ =
                    unsafe { PostMessageW(Some(window), UI_REFRESH_MESSAGE, WPARAM(0), LPARAM(0)) };
                self.last_ui_notify = Some(Instant::now());
                self.notifications_sent = self.notifications_sent.wrapping_add(1);
            }
        }
    }

    pub(crate) fn open_ui(&mut self) -> Result<()> {
        let cls = to_wide(CONTROL_CLASS);
        if let Ok(existing) = unsafe { FindWindowW(PCWSTR(cls.as_ptr()), None) } {
            if !existing.0.is_null() {
                unsafe {
                    let mut pid = 0u32;
                    GetWindowThreadProcessId(existing, Some(&mut pid));
                    if pid != 0 {
                        let _ = windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(
                            pid,
                        );
                    }
                    let cmd = if IsIconic(existing).as_bool() {
                        windows::Win32::UI::WindowsAndMessaging::SW_RESTORE
                    } else {
                        windows::Win32::UI::WindowsAndMessaging::SW_SHOW
                    };
                    let _ = ShowWindow(existing, cmd);
                    let _ = windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow(existing);
                }
                return Ok(());
            }
        }
        let exe = paths::executable()?;
        let ui = exe
            .parent()
            .map(|parent| parent.join("RustyWallpaper.exe"))
            .ok_or_else(|| Error::new("Runtime location"))?;
        let operation = to_wide("open");
        let file = to_wide(&ui.to_string_lossy());
        let directory = to_wide(
            &ui.parent()
                .map(|value| value.to_string_lossy().to_string())
                .unwrap_or_default(),
        );
        let result = unsafe {
            ShellExecuteW(
                Some(self.window),
                PCWSTR(operation.as_ptr()),
                PCWSTR(file.as_ptr()),
                None,
                PCWSTR(directory.as_ptr()),
                windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
            )
        };
        let code = result.0 as isize;
        if code <= 32 {
            let win32_err = litewall_win::error::last_error();
            let policy_blocked =
                code == 5 || matches!(win32_err, 4551 | 1260 | 577);
            if policy_blocked {
                self.tray.notify_notice(
                    "RustyWallpaper blocked by Windows policy",
                    "Smart App Control blocked unsigned RustyWallpaper.exe. Right-click this tray icon to Pause, Stop & restore, or Exit.",
                );
            }
        }
        require(code > 32, "Open RustyWallpaper controls")
    }

    pub(crate) fn global_mask(&self) -> u32 {
        self.policy.gates
            & !(FULLSCREEN | DESKTOP_COVERED | INVALID_HOST | FOCUSED_APP | SAVER | APP_RULE)
    }

    pub(crate) fn foreground_app_focused(&self, foreground: HWND) -> bool {
        if foreground.0.is_null()
            || !unsafe { IsWindow(Some(foreground)) }.as_bool()
            || !unsafe { IsWindowVisible(foreground) }.as_bool()
            || unsafe { IsIconic(foreground) }.as_bool()
        {
            return false;
        }
        let mut pid = 0u32;
        unsafe {
            GetWindowThreadProcessId(foreground, Some(&mut pid));
        }
        if pid == unsafe { GetCurrentProcessId() } || is_desktop_shell_overlay(foreground) {
            return false;
        }
        let ex = unsafe { GetWindowLongPtrW(foreground, GWL_EXSTYLE) };
        if (ex & WS_EX_TRANSPARENT.0 as isize) != 0
            || ((ex & WS_EX_TOOLWINDOW.0 as isize) != 0 && (ex & WS_EX_APPWINDOW.0 as isize) == 0)
        {
            return false;
        }
        let mut class = [0u16; 128];
        let length = unsafe {
            windows::Win32::UI::WindowsAndMessaging::GetClassNameW(foreground, &mut class)
        };
        if length <= 0 {
            return false;
        }
        let class = strings::to_utf8_lossy(&class[..length as usize]);
        !matches!(
            class.as_str(),
            "Progman"
                | "WorkerW"
                | "Shell_TrayWnd"
                | "Shell_SecondaryTrayWnd"
                | "SHELLDLL_DefView"
                | "RustyWallpaperControl"
                | "QuietWallProductionHost"
                | "QuietWallRuntimeController"
                | "#32768"
                | "tooltips_class32"
        )
    }

    pub(crate) fn conserving(&self) -> bool {
        self.saver_active || self.energy_saver_active || self.ac_dc == 1
    }

    /// Feeds WebView2 audio-reactive web walls: drains their IPC, keeps the
    /// loopback spectrum worker running only while a web view has an audio
    /// listener, and pushes ~30 frames a second from the 32 loopback bands
    /// (each band doubled into the shim's 64-band-per-channel layout).
    pub(crate) fn service_web_audio(&mut self) {
        let wants = match self.web.as_mut() {
            Some(web) => {
                web.pump();
                web.wants_audio() && !web.is_paused()
            }
            None => {
                self.web_audio.set_enabled(false);
                self.web_audio_pushed = None;
                return;
            }
        };
        self.web_audio.set_enabled(wants);
        if !wants {
            return;
        }
        let due = self
            .web_audio_pushed
            .map(|at| at.elapsed() >= WEB_AUDIO_PERIOD)
            .unwrap_or(true);
        if !due {
            return;
        }
        self.web_audio_pushed = Some(Instant::now());
        if !self.web_audio.is_active() {
            return;
        }
        let samples = self.web_audio.samples();
        if let Some(web) = &self.web {
            web.push_audio_spectrum(&samples);
        }
    }

    /// Feeds WebView2 media-reactive web walls from the GSMTC now-playing
    /// session: keeps the worker alive only while a page registered a media
    /// listener, pushes properties/playback/timeline when they change, and
    /// resyncs on DomReady, late listener registration and resume.
    pub(crate) fn service_web_media(&mut self) {
        let (wants, resync) = match self.web.as_mut() {
            Some(web) => {
                let wants = web.wants_media();
                let resync = if wants { web.take_media_resync() } else { false };
                (wants, resync)
            }
            None => {
                self.web_media.set_enabled(false);
                self.web_media_last = None;
                return;
            }
        };
        // Page-side media buttons (`window.wallpaperRequestMediaAction`) go
        // to the GSMTC worker; it stays enabled until its queue drains so a
        // wallpaper without media listeners can still drive playback.
        let actions = self
            .web
            .as_mut()
            .map(|web| web.take_media_actions())
            .unwrap_or_default();
        for action in &actions {
            let mapped = match action.as_str() {
                "playpause" => Some(litewall_win::widget_providers::MediaAction::PlayPause),
                "next" => Some(litewall_win::widget_providers::MediaAction::Next),
                "previous" => Some(litewall_win::widget_providers::MediaAction::Prev),
                _ => None,
            };
            if let Some(media_action) = mapped {
                self.web_media.set_enabled(true);
                self.web_media.send_action(media_action);
            }
        }
        let wants = wants || !actions.is_empty() || self.web_media.has_pending();
        self.web_media.set_enabled(wants);
        if !wants {
            self.web_media_last = None;
            return;
        }
        let info = self.web_media.info();
        if !resync && self.web_media_last.as_ref() == Some(&info) {
            return;
        }
        let prev = self.web_media_last.replace(info.clone());
        let Some(web) = &self.web else {
            return;
        };
        web.push_media_status(true);
        let props_changed = resync
            || prev
                .as_ref()
                .map(|p| {
                    p.title != info.title || p.artist != info.artist || p.active != info.active
                })
                .unwrap_or(true);
        if props_changed {
            web.push_media_properties(&frame_web::MediaPropertiesEvent {
                title: info.title.clone(),
                artist: info.artist.clone(),
                ..Default::default()
            });
        }
        let thumbnail_changed = resync
            || prev
                .as_ref()
                .map(|p| {
                    p.thumbnail != info.thumbnail
                        || p.primary_color != info.primary_color
                        || p.secondary_color != info.secondary_color
                        || p.tertiary_color != info.tertiary_color
                        || p.text_color != info.text_color
                        || p.high_contrast_color != info.high_contrast_color
                })
                .unwrap_or(true);
        if thumbnail_changed {
            let has_thumb = !info.thumbnail.is_empty();
            let pick = |value: &str| -> String {
                if has_thumb {
                    value.to_string()
                } else {
                    "#000000".to_string()
                }
            };
            web.push_media_thumbnail(&frame_web::MediaThumbnailEvent {
                thumbnail: if has_thumb {
                    info.thumbnail.clone()
                } else {
                    "data:image/png;base64,".to_string()
                },
                primary_color: pick(&info.primary_color),
                secondary_color: pick(&info.secondary_color),
                tertiary_color: pick(&info.tertiary_color),
                text_color: pick(&info.text_color),
                high_contrast_color: pick(&info.high_contrast_color),
            });
        }
        let state = if !info.active {
            frame_web::MediaPlaybackState::Stopped
        } else if info.playing {
            frame_web::MediaPlaybackState::Playing
        } else {
            frame_web::MediaPlaybackState::Paused
        };
        web.push_media_playback(state);
        web.push_media_timeline(frame_web::MediaTimelineEvent {
            position: f64::from(info.position_sec),
            duration: f64::from(info.duration_sec),
        });
    }

    /// Forwards the desktop cursor (and primary button) to the web view on
    /// the monitor under it, so interactive web wallpapers see hover and
    /// clicks. Polled at ~60 Hz, only when a web session is alive.
    pub(crate) fn service_web_mouse(&mut self) {
        if self.web.is_none() {
            self.web_mouse_last = None;
            return;
        }
        if let Some(web) = self.web.as_mut() {
            if web.take_dom_ready() {
                self.web_mouse_last = None;
            }
            if web.is_paused() {
                return;
            }
        }
        let due = self
            .web_mouse_at
            .map(|t| t.elapsed() >= WEB_MOUSE_PERIOD)
            .unwrap_or(true);
        if !due {
            return;
        }
        self.web_mouse_at = Some(Instant::now());
        let Some((x, y, down)) = litewall_win::widget_providers::cursor_and_primary_button() else {
            return;
        };
        if self.web_mouse_last == Some((x, y, down)) {
            return;
        }
        let prev_down = self.web_mouse_last.map(|m| m.2).unwrap_or(false);
        self.web_mouse_last = Some((x, y, down));
        let Some(web) = &self.web else {
            return;
        };
        if down != prev_down {
            web.forward_mouse_button(x, y, down);
        }
        web.forward_mouse_move(x, y, u8::from(down));
    }

    /// Re-lists bound web folders every couple of seconds so pages hear
    /// about files added or removed after the initial listing.
    pub(crate) fn service_web_dirs(&mut self) {
        if self.web.is_none() {
            self.web_dirs_at = None;
            return;
        }
        let due = self
            .web_dirs_at
            .map(|at| at.elapsed() >= Duration::from_secs(2))
            .unwrap_or(true);
        if !due {
            return;
        }
        self.web_dirs_at = Some(Instant::now());
        if let Some(web) = &mut self.web {
            web.poll_directories();
        }
    }

    /// When the web wallpaper's pollers have to run again. A paused page needs none; the slower
    /// media and folder checks ride on the cursor's wake-ups.
    pub(crate) fn web_deadline(&self) -> Option<Instant> {
        let web = self.web.as_ref().filter(|web| !web.is_paused())?;
        let after =
            |last: Option<Instant>, period| last.map_or_else(Instant::now, |at| at + period);
        let mouse = after(self.web_mouse_at, WEB_MOUSE_PERIOD);
        Some(if web.wants_audio() {
            mouse.min(after(self.web_audio_pushed, WEB_AUDIO_PERIOD))
        } else {
            mouse
        })
    }

    /// Next scene frame deadline, when a scene session is live and running.
    pub(crate) fn scene_deadline(&self) -> Option<Instant> {
        self.scene.as_ref().and_then(|scene| scene.next_frame_due())
    }

    /// Renders one scene frame once the frame period has elapsed.
    pub(crate) fn service_scene(&mut self) {
        let now = Instant::now();
        let due = self
            .scene
            .as_ref()
            .and_then(|scene| scene.next_frame_due())
            .is_some_and(|due| now >= due);
        if !due {
            return;
        }
        let mut lost = false;
        if let Some(scene) = &mut self.scene {
            scene.tick(now);
            lost = scene.is_lost();
        }
        if lost {
            // One new start helps after a driver update. A wallpaper that hangs the graphics card
            // would do it again.
            let again = self.scene_lost_at.replace(now);
            if again.is_some_and(|before| now - before < Duration::from_secs(600)) {
                self.fallback_internal("the graphics card stopped drawing this wallpaper");
            } else if let Err(error) = self.start_domain() {
                self.fallback_internal(error.message());
            }
        }
    }

    pub(crate) fn publish_policy(&mut self, acknowledge: bool) {
        if self.shutdown {
            return;
        }
        let global = self.global_mask();
        let foreground = unsafe { GetForegroundWindow() };
        self.foreground = foreground;
        let own_pid = unsafe { GetCurrentProcessId() };
        let app_focused = self.foreground_app_focused(foreground);
        let conserving = self.conserving();
        let fg_exe = foreground_process_name(foreground).unwrap_or_default();
        self.foreground_app = fg_exe.clone();
        let exclusive_fs = exclusive_d3d_fullscreen_active();
        let multi_target = self.targets.len() > 1;
        let mut any_fullscreen = false;
        let mut any_app_rule = false;
        let mut unblock_occlusion = false;
        let mut became_visible = false;
        let mut changed = false;
        let prev_paused_by_app_rule = self.paused_by_app_rule;
        let mut releases = Vec::new();
        for index in 0..self.targets.len() {
            let target = &self.targets[index];
            if target.media.admission.read(false, None).gates & INVALID_HOST != 0 && !target.dynamic
            {
                continue;
            }
            let observation = observe_foreground(foreground, target.mapping.bounds_rect(), own_pid);
            let full = observation.inhibits() || (exclusive_fs && (!multi_target || observation.valid));
            any_fullscreen |= full;
            let app_rule = !fg_exe.is_empty()
                && litewall_core::settings::matches_pause_app(
                    &target.assignment.settings.behavior.pause_apps,
                    &fg_exe,
                );
            any_app_rule |= app_rule;
            let decision = output_policy(
                &target.assignment.settings.behavior,
                &litewall_core::output_policy::PolicyObservation {
                    fullscreen: full,
                    focused: app_focused,
                    conserving,
                    app_rule,
                },
            );
            // A web or scene output has no media presenter to release (the
            // page or scene keeps its last frame); its local gates pause the
            // session instead.
            let web_target = matches!(target.kind, "web" | "scene");
            let target = &mut self.targets[index];
            target.local_mask = decision.local;
            let mask = global | decision.local;
            target.media.admission.set_policy_gates(mask, None);
            if web_target && target.dynamic {
                // Window events are ignored while the output is gated, so look again at what
                // covers it once it runs (and when it first starts).
                if mask == 0 && target.notified_mask != 0 {
                    target.coalescer.discover(now_us());
                }
                target.notified_mask = mask;
            }
            if decision.release && !target.released && !web_target {
                releases.push(index);
                continue;
            }
            if target.released {
                if !full {
                    self.needs_rebuild = true;
                    self.rebuild_at
                        .get_or_insert_with(|| Instant::now() + Duration::from_millis(200));
                } else {
                    let fullscreen = FULLSCREEN;
                    target
                        .media
                        .admission
                        .set_policy_gates(mask | fullscreen, None);
                }
                continue;
            }
            if target.dynamic && !matches!(target.kind, "web" | "scene") {
                if let Some(media) = &self.media {
                    let old_mask = target.notified_mask;
                    let gates = target.media.admission.read(false, None).gates;
                    if gates == 0 && target.media.presentation_blocked() {
                        unblock_occlusion = true;
                    }
                    if gates == 0 && target.ready && old_mask != 0 {
                        became_visible = true;
                    }
                    if gates == 0 && old_mask != 0 && old_mask != u32::MAX {
                        target.coalescer.discover(now_us());
                    }
                    if acknowledge || target.notified_mask != gates {
                        let result =
                            media.set_output_gates(target.media.identity, gates, acknowledge);
                        if let Err(error) = result {
                            self.error = error.to_string();
                        }
                    }
                    if target.notified_mask != gates {
                        target.notified_mask = gates;
                        changed = true;
                    }
                }
            }
        }
        if self.hibernated && self.targets.is_empty() {
            if !fg_exe.is_empty()
                && litewall_core::settings::matches_pause_app(
                    &self.config.settings.behavior.pause_apps,
                    &fg_exe,
                )
            {
                any_app_rule = true;
            }
            for assignment in &self.config.assignments {
                if !fg_exe.is_empty()
                    && litewall_core::settings::matches_pause_app(
                        &assignment.settings.behavior.pause_apps,
                        &fg_exe,
                    )
                {
                    any_app_rule = true;
                    break;
                }
            }
            for output in &self.topology.outputs {
                let obs = observe_foreground(foreground, output.bounds_rect(), own_pid);
                if obs.inhibits() || (exclusive_fs && (!multi_target || obs.valid)) {
                    any_fullscreen = true;
                    break;
                }
            }
        }
        self.paused_by_app_rule = any_app_rule;
        if any_app_rule != prev_paused_by_app_rule {
            changed = true;
        }
        if any_fullscreen != self.last_fullscreen_active {
            self.last_fullscreen_active = any_fullscreen;
            if let Some(media) = &self.media {
                media.set_fullscreen_active(any_fullscreen);
            }
            changed = true;
        }
        if let Some(media) = &self.media {
            if unblock_occlusion {
                media.presentation_changed();
            }
        }
        let had_releases = !releases.is_empty();
        for index in releases {
            self.release_target(index);
        }
        if became_visible {
            self.ensure_hosts_attached();
        }
        if let Some(web) = &mut self.web {
            let any_local = self
                .targets
                .iter()
                .any(|t| t.kind == "web" && (t.local_mask != 0 || t.released));
            let paused = !self.config.active
                || self.hibernated
                || global != 0
                || any_local
                || self.web_covered
                || self
                    .policy
                    .has(PAUSED | SUSPENDING | LOCKED | SAVER | REMOTE | policy::DISPLAY_OFF);
            web.set_paused(paused);
            web.set_muted(self.config.settings.audio.muted);
        }
        if let Some(scene) = &mut self.scene {
            let any_local = self
                .targets
                .iter()
                .any(|t| t.kind == "scene" && (t.local_mask != 0 || t.released));
            let paused = !self.config.active
                || self.hibernated
                || global != 0
                || any_local
                || self
                    .policy
                    .has(PAUSED | SUSPENDING | LOCKED | SAVER | REMOTE | policy::DISPLAY_OFF);
            scene.set_paused(paused);
            scene.set_muted(self.config.settings.audio.muted, self.config.settings.audio.volume);
        }
        if changed || had_releases {
            self.notify_ui();
        }
    }

    /// Checks whether the foreground window is maximized/covering all desktop outputs while hibernated.
    pub(crate) fn foreground_covers_all_outputs(&self, foreground: HWND, own_pid: u32) -> bool {
        if exclusive_d3d_fullscreen_active() {
            return true;
        }
        if !self.foreground_app_focused(foreground) || self.topology.outputs.is_empty() {
            return false;
        }
        let mut fg_rect = RECT::default();
        let have_rect = unsafe { GetWindowRect(foreground, &mut fg_rect) }.is_ok();
        let zoomed = unsafe { IsZoomed(foreground) }.as_bool();
        self.topology.outputs.iter().all(|output| {
            if observe_foreground(foreground, output.bounds_rect(), own_pid).inhibits() {
                return true;
            }
            if !zoomed || !have_rect {
                return false;
            }
            let ob = output.bounds_rect();
            let ix0 = fg_rect.left.max(ob.left);
            let iy0 = fg_rect.top.max(ob.top);
            let ix1 = fg_rect.right.min(ob.right);
            let iy1 = fg_rect.bottom.min(ob.bottom);
            let iw = i64::from((ix1 - ix0).max(0));
            let ih = i64::from((iy1 - iy0).max(0));
            let ow = i64::from((ob.right - ob.left).max(1));
            let oh = i64::from((ob.bottom - ob.top).max(1));
            (iw * ih * 100) >= (ow * oh * 85)
        })
    }

    pub(crate) fn config_fullscreen_pauses(config: &Config) -> bool {
        if !config.assignments.is_empty() {
            config
                .assignments
                .iter()
                .all(|a| a.settings.behavior.fullscreen != "keep")
        } else {
            config.settings.behavior.fullscreen != "keep"
        }
    }

    pub(crate) fn config_covered_pauses(config: &Config) -> bool {
        if !config.assignments.is_empty() {
            config
                .assignments
                .iter()
                .all(|a| a.settings.behavior.covered != "keep")
        } else {
            config.settings.behavior.covered != "keep"
        }
    }

    pub(crate) fn fullscreen_pauses_playback(&self) -> bool {
        if !self.targets.is_empty() {
            let dynamic: Vec<_> = self
                .targets
                .iter()
                .filter(|t| t.dynamic && !t.released)
                .collect();
            return !dynamic.is_empty()
                && dynamic
                    .iter()
                    .all(|t| t.assignment.settings.behavior.fullscreen != "keep");
        }
        Self::config_fullscreen_pauses(&self.config)
    }

    pub(crate) fn covered_pauses_playback(&self) -> bool {
        Self::config_covered_pauses(&self.config)
    }

    pub(crate) fn hibernation_condition(&self) -> Option<Duration> {
        if !self.config.active || !matches!(self.config.kind.as_str(), "video" | "gif") {
            return None;
        }
        if self.policy.has(policy::DISPLAY_OFF | SAVER) {
            return Some(Duration::from_secs(3));
        }
        if self.policy.has(LOCKED) {
            return Some(Duration::from_secs(120));
        }
        if self.paused_by_app_rule {
            return Some(Duration::from_secs(60));
        }
        if (self.policy.has(FULLSCREEN) || self.last_fullscreen_active)
            && self.fullscreen_pauses_playback()
        {
            // The global FULLSCREEN bit means "some output is covered",
            // not "the desktop is covered": hibernate only once the
            // foreground actually covers every output.
            let fg = unsafe { GetForegroundWindow() };
            let own_pid = unsafe { GetCurrentProcessId() };
            if self.foreground_covers_all_outputs(fg, own_pid) {
                return Some(Duration::from_secs(60));
            }
            if self.targets.is_empty() {
                return None;
            }
        }
        if !self.targets.is_empty() {
            let dynamic: Vec<_> = self
                .targets
                .iter()
                .filter(|t| t.dynamic && !t.released && !matches!(t.kind, "web" | "scene"))
                .collect();
            if !dynamic.is_empty()
                && dynamic.iter().all(|t| {
                    t.assignment.settings.behavior.covered != "keep"
                        && t.ready
                        && !t.certificate.positive
                        && ((t.notified_mask & DESKTOP_COVERED) != 0
                            || t.coalescer.state == CoverageState::Covered)
                })
            {
                return Some(Duration::from_secs(60));
            }
            return None;
        }
        if (self.policy.has(policy::DISPLAY_OFF | SAVER) || self.hibernated)
            && self.covered_pauses_playback()
        {
            let fg = unsafe { GetForegroundWindow() };
            let own_pid = unsafe { GetCurrentProcessId() };
            if self.foreground_covers_all_outputs(fg, own_pid) {
                return Some(Duration::from_secs(60));
            }
        }
        None
    }

    /// Stops GPU decoder/swapchain domains after sustained occlusion or fullscreen to drop VRAM to 0 MB.
    pub(crate) fn service_hibernation(&mut self) {
        if self.shutdown || self.policy.has(SUSPENDING | REMOTE | policy::RESOURCE_PRESSURE) {
            self.hibernate_due_at = None;
            return;
        }
        let cond = self.hibernation_condition();
        if self.media.is_some() || self.web.is_some() || self.scene.is_some() {
            if let Some(grace) = cond {
                let due = *self
                    .hibernate_due_at
                    .get_or_insert_with(|| Instant::now() + grace);
                if Instant::now() >= due {
                    let posters: Vec<(OutputMapping, OutputAssignment)> = self
                        .targets
                        .iter()
                        .map(|t| (t.mapping.clone(), t.assignment.clone()))
                        .collect();
                    self.stop_domain();
                    for (mapping, assignment) in posters {
                        let _ = self.poster_for(&mapping, &assignment);
                    }
                    self.hibernated = true;
                    self.hibernate_due_at = None;
                    self.hibernated_count = self.hibernated_count.saturating_add(1);
                    self.state = "quiescent-hibernated".into();
                    if !self.taskbar_hud_settings.enabled && !self.widgets_settings.any_active() {
                        litewall_win::d2d_shared::release_target();
                    }
                    litewall_win::process::trim_working_set();
                    self.persist_status();
                    self.notify_ui();
                }
            } else {
                self.hibernate_due_at = None;
            }
            return;
        }
        if self.hibernated
            && cond.is_none()
            && self.config.active
            && matches!(self.config.kind.as_str(), "video" | "gif")
            && !self.policy.has(PAUSED)
        {
            self.hibernated = false;
            self.hibernate_due_at = None;
            if let Err(error) = self.start_domain() {
                let reason = capability_message(&error);
                if Self::is_resource_pressure_reason(&reason) {
                    self.enter_resource_fallback(&reason);
                } else {
                    self.fallback_internal(&reason);
                    let _ = self.schedule_auto_recovery("Automatic hibernation resume", &reason);
                }
            }
        }
    }

    pub(crate) fn release_target(&mut self, index: usize) {
        if index >= self.targets.len() || self.targets[index].released {
            return;
        }
        self.targets[index].released = true;
        let identity = self.targets[index].media.identity;
        if let Some(media) = &self.media {
            media.remove_output(identity);
        }
        self.targets[index]
            .media
            .admission
            .set_policy_gates(self.global_mask() | FULLSCREEN, None);
        let mapping = self.targets[index].mapping.clone();
        let assignment = self.targets[index].assignment.clone();
        match self.poster_for(&mapping, &assignment) {
            Ok(()) => {
                self.targets[index].poster_verified = true;
                self.targets[index].poster_error.clear();
            }
            Err(error) => {
                self.targets[index].poster_verified = false;
                self.targets[index].poster_error = capability_message(&error);
            }
        }
        self.targets[index].dynamic = false;
        self.targets[index].ready = false;
        self.notify_ui();
    }

    pub(crate) fn library_media_entries() -> Vec<(String, String)> {
        let Ok(library) = playlists::read_library() else {
            return Vec::new();
        };
        let Some(items) = library.get("items").and_then(Json::as_array) else {
            return Vec::new();
        };
        let mut entries = Vec::new();
        for item in items {
            let Some(path) = item.get("path").and_then(Json::as_str) else {
                continue;
            };
            if path.is_empty() || path.starts_with(r"\\") {
                continue;
            }
            let file = std::path::Path::new(path);
            if !file.is_file() {
                continue;
            }
            let poster = item
                .get("poster")
                .and_then(Json::as_str)
                .unwrap_or("")
                .to_string();
            if infer_media_kind(path) == "video"
                && (poster.is_empty() || !std::path::Path::new(&poster).is_file())
            {
                continue;
            }
            if !entries
                .iter()
                .any(|(existing, _): &(String, String)| existing.eq_ignore_ascii_case(path))
            {
                entries.push((path.to_string(), poster));
            }
        }
        entries
    }

    pub fn cycle_library_items(
        entries: &[(String, String)],
        current_path: &str,
        direction: i32,
    ) -> Option<(String, String)> {
        if entries.is_empty() {
            return None;
        }
        if let Some(pos) = entries
            .iter()
            .position(|(p, _)| p.eq_ignore_ascii_case(current_path))
        {
            if entries.len() <= 1 {
                return None;
            }
            let len = entries.len() as isize;
            let step = if direction < 0 { -1 } else { 1 };
            let next = (pos as isize + step).rem_euclid(len) as usize;
            return Some(entries[next].clone());
        }
        if direction < 0 {
            entries.last().cloned()
        } else {
            entries.first().cloned()
        }
    }

    pub fn collect_preload_neighbors(
        items: &[String],
        current_path: &str,
    ) -> Vec<(String, String)> {
        if items.len() <= 1 {
            return Vec::new();
        }
        let mut out: Vec<(String, String)> = Vec::new();
        let push_item = |out: &mut Vec<(String, String)>, path: &str| {
            if path.is_empty()
                || path.eq_ignore_ascii_case(current_path)
                || path.starts_with(r"\\")
                || out.iter().any(|(e, _)| e.eq_ignore_ascii_case(path))
            {
                return;
            }
            out.push((path.to_string(), infer_media_kind(path).into()));
        };
        if let Some(pos) = items
            .iter()
            .position(|p| p.eq_ignore_ascii_case(current_path))
        {
            let next = &items[(pos + 1) % items.len()];
            let prev = &items[(pos + items.len() - 1) % items.len()];
            push_item(&mut out, next);
            push_item(&mut out, prev);
        } else {
            push_item(&mut out, &items[0]);
            if items.len() > 1 {
                push_item(&mut out, &items[items.len() - 1]);
            }
        }
        out.truncate(litewall_media::preloader::MAX_PRELOAD_ITEMS);
        out
    }

    pub(crate) fn schedule_neighbor_preload(&mut self) {
        if !self.config.settings.behavior.preload_neighbors {
            self.preloader.clear();
            return;
        }
        if !self.config.active
            || self.hibernated
            || self.conserving()
            || self.policy.has(
                PAUSED | policy::RESOURCE_PRESSURE | SUSPENDING | LOCKED | SAVER | REMOTE | policy::DISPLAY_OFF,
            )
        {
            self.preloader.clear();
            return;
        }
        let mut candidates: Vec<(String, String)> = Vec::new();
        if let Some((monitor, rotation)) = self.rotations.iter().next() {
            let cur_path = self
                .targets
                .iter()
                .find(|t| &t.mapping.monitor == monitor)
                .map(|t| t.assignment.path.as_str())
                .unwrap_or(self.config.path.as_str());
            candidates = Self::collect_preload_neighbors(&rotation.playlist.items, cur_path);
        } else {
            let library = Self::library_media_entries();
            if library.len() > 1 {
                let paths: Vec<String> = library.into_iter().map(|(p, _)| p).collect();
                let cur_path = self
                    .targets
                    .iter()
                    .find(|t| t.dynamic && t.mapping.primary)
                    .or_else(|| self.targets.iter().find(|t| t.dynamic))
                    .map(|t| t.assignment.path.as_str())
                    .unwrap_or(self.config.path.as_str());
                candidates = Self::collect_preload_neighbors(&paths, cur_path);
            }
        }
        self.preloader.request(candidates);
    }

    pub(crate) fn try_hot_swap_media(&mut self) -> bool {
        if self.media.is_none()
            || self.web.is_some()
            || self.scene.is_some()
            || self.targets.is_empty()
            || !self.targets.iter().any(|t| t.dynamic)
            || self.needs_rebuild
            || self.hibernated
            || self.policy.has(policy::RESOURCE_PRESSURE)
            || !self.topology.qualified()
            || self.topology.outputs.is_empty()
        {
            if std::env::var_os("RW_DEBUG").is_some() {
                eprintln!(
                    "hot_swap: blocked media_none={} targets_empty={} no_dynamic={} needs_rebuild={} hibernated={} resource_pressure={} topology_qualified={} outputs_empty={}",
                    self.media.is_none(),
                    self.targets.is_empty(),
                    !self.targets.iter().any(|t| t.dynamic),
                    self.needs_rebuild,
                    self.hibernated,
                    self.policy.has(policy::RESOURCE_PRESSURE),
                    self.topology.qualified(),
                    self.topology.outputs.is_empty()
                );
            }
            return false;
        }
        let outputs_snapshot = self.topology.outputs.clone();
        if heal_config_assignments(&mut self.config, &outputs_snapshot) {
            self.persist_config();
        }
        let resolved = resolve_outputs(&self.config, &self.topology.outputs);
        let conserving = self.conserving();
        let transition_ms = self.config.settings.behavior.transition_ms;
        let mut updated_assignments: Vec<(usize, OutputAssignment)> = Vec::new();
        let mut requests: Vec<MediaSwapRequest> = Vec::new();

        for (idx, target) in self.targets.iter().enumerate() {
            let assignment = if self.config.monitor_mode == "per-monitor" {
                resolved.concrete.assignment(&target.mapping.monitor)
            } else {
                OutputAssignment {
                    monitor: target.mapping.monitor.clone(),
                    path: self.config.path.clone(),
                    poster: self.config.poster.clone(),
                    fit: self.config.fit.clone(),
                    playlist: String::new(),
                    identity: target.mapping.stable_identity.clone(),
                    settings: self.config.settings.clone(),
                    playlist_index: 0,
                }
            };
            let should_be_dynamic = target.mapping.supported
                && !assignment.path.is_empty()
                && !assignment.path.starts_with(r"\\")
                && std::path::Path::new(&assignment.path).is_file();
            if target.kind == "web"
                || media_kind_for_path(&assignment.path) == "web"
                || target.kind == "scene"
                || media_kind_for_path(&assignment.path) == "scene"
            {
                // Web views and scene swapchains live in their own sessions,
                // not the media session: crossing that boundary needs a
                // domain rebuild.
                return false;
            }
            if target.dynamic != should_be_dynamic {
                if std::env::var_os("RW_DEBUG").is_some() {
                    eprintln!(
                        "hot_swap: dynamic mismatch idx={idx} dynamic={} should_be={} supported={} path={}",
                        target.dynamic, should_be_dynamic, target.mapping.supported, assignment.path
                    );
                }
                return false;
            }
            if !target.dynamic {
                continue;
            }
            let changed = target.assignment.path != assignment.path
                || target.assignment.fit != assignment.fit
                || target.assignment.settings != assignment.settings;
            if changed {
                if std::env::var_os("RW_DEBUG").is_some() {
                    eprintln!(
                        "hot_swap: target idx={idx} changed path={} fit={} settings_changed={}",
                        assignment.path,
                        assignment.fit,
                        target.assignment.settings != assignment.settings
                    );
                }
                let mut asset = self.config.clone();
                asset.kind = infer_media_kind(&assignment.path).into();
                asset.assignments.clear();
                asset.path = assignment.path.clone();
                asset.poster = assignment.poster.clone();
                asset.fit = assignment.fit.clone();
                asset.settings = assignment.settings.clone();
                let preloaded = self.preloader.take(&assignment.path);
                requests.push(MediaSwapRequest {
                    output: target.media.identity,
                    assignment: asset,
                    fit: assignment.fit.clone(),
                    effective_rate: assignment.settings.effective_rate(conserving),
                    transition_ms,
                    transition_circle: assignment.settings.behavior.transition == "circle",
                    preloaded,
                });
            }
            updated_assignments.push((idx, assignment));
        }

        if let Some(ref media) = self.media {
            if !requests.is_empty() {
                let ts = std::time::Instant::now();
                if let Err(err) = media.swap_media(requests) {
                    if std::env::var_os("RW_DEBUG").is_some() {
                        eprintln!("hot_swap: swap_media error: {err}");
                    }
                    return false;
                }
                if std::env::var_os("RW_DEBUG").is_some() {
                    eprintln!("hot_swap: swap_media {}ms", ts.elapsed().as_millis());
                }
            }
            if self.config.monitor_mode == "span" {
                let crops = self.compute_span_crops();
                if !crops.is_empty() {
                    media.set_span_crops(crops);
                }
            }
        } else {
            return false;
        }

        self.unresolved_outputs = resolved.unresolved;
        for (idx, assignment) in updated_assignments {
            let mapping = self.targets[idx].mapping.clone();
            let poster_changed = self.targets[idx].assignment.poster != assignment.poster
                || self.targets[idx].assignment.fit != assignment.fit;
            self.targets[idx].kind = media_kind_for_path(&assignment.path);
            self.targets[idx].assignment = assignment.clone();
            // The new settings may pause under windows that are already there.
            self.targets[idx].coalescer.discover(now_us());
            if poster_changed {
                // The static poster (SPI_SETDESKWALLPAPER compose + broadcast, ~1.2 s for
                // three outputs) is only ever seen when the live host is not up. On a hot
                // swap the host is already showing the new clip: defer the install to the
                // paths that actually put the desktop wallpaper back (fallback_internal,
                // hibernation, release_target, start_domain).
                let _ = &mapping;
                self.targets[idx].poster_verified = false;
                self.targets[idx].poster_error.clear();
            }
        }
        let te = std::time::Instant::now();
        self.state = if self.config.kind == "image" {
            "static-gpu".into()
        } else if self.config.kind == "web" {
            "web".into()
        } else if self.config.kind == "scene" {
            "scene".into()
        } else {
            "video".into()
        };
        self.error.clear();
        self.recovery_reason.clear();
        self.publish_policy(false);
        let t_policy = te.elapsed().as_millis();
        self.attach_tray();
        self.sync_hotkeys();
        if self.rotations.is_empty() {
            self.load_rotations();
        }
        let t_tray = te.elapsed().as_millis();
        self.schedule_neighbor_preload();
        let t_preload = te.elapsed().as_millis();
        self.notify_ui();
        let t_notify = te.elapsed().as_millis();
        if std::env::var_os("RW_DEBUG").is_some() {
            eprintln!(
                "hot_swap: tail policy={t_policy}ms tray={}ms preload={}ms notify_ui={}ms",
                t_tray - t_policy,
                t_preload - t_tray,
                t_notify - t_preload
            );
        }
        if std::env::var_os("RW_DEBUG").is_some() {
            eprintln!("hot_swap: ok");
        }
        true
    }

    pub(crate) fn poster_for(&self, mapping: &OutputMapping, assignment: &OutputAssignment) -> Result<()> {
        let tp0 = std::time::Instant::now();
        let poster = std::path::Path::new(&assignment.poster);
        let image = imaging::compose_output_poster(poster, mapping, &assignment.fit, None)?;
        let tp1 = std::time::Instant::now();
        let res = wallpaper::install_managed_poster(mapping, &image.to_string_lossy());
        if std::env::var_os("RW_DEBUG").is_some() {
            eprintln!(
                "hot_swap: poster_for compose={}ms install={}ms",
                (tp1 - tp0).as_millis(),
                tp1.elapsed().as_millis()
            );
        }
        // Static fallback for a dead engine: the live wallpaper renders through
        // Explorer WorkerW hosts, so a kill/crash leaves whatever the registry
        // `Wallpaper` points at. Install the composed beta-*.png there too —
        // otherwise Windows shows its solid colour when the process dies (the
        // COM path above is unavailable under a non-Explorer shell, and the
        // cold-start skip means nothing was ever installed). Idempotent: the
        // composed name is content-addressed, so repeats no-op.
        let image_text = image.to_string_lossy().to_string();
        let _ = wallpaper::set_desktop_wallpaper_fallback(&image_text);
        if !res? {
            return Err(Error::new(
                "Windows did not verify the composed static wallpaper.",
            ));
        }
        Ok(())
    }

    pub(crate) fn invalidate_target(&mut self, index: usize, immediate: bool) {
        if index >= self.targets.len() {
            return;
        }
        let global = self.global_mask();
        let target = &mut self.targets[index];
        if !target.certificate.positive && target.coalescer.dirty && !immediate {
            return;
        }
        let now = now_us();
        let prev_record = target.media.admission.read(false, None);
        let had_positive = target.certificate.positive
            || prev_record.lease.positive
            || (prev_record.gates & litewall_core::policy::DESKTOP_COVERED) != 0;
        if target.certificate.positive {
            target.certificate.revoke();
        }
        target.coalescer.invalidate(now, immediate);
        let token = self.coverage_token(index);
        let target = &mut self.targets[index];
        target.proof = token;
        target.media.admission.scope(token);
        target
            .media
            .admission
            .set_policy_gates(global | target.local_mask, None);
        if had_positive {
            target.media.admission.revoke_coverage(None);
        }
        let mut notify = false;
        if target.dynamic {
            if let Some(media) = &self.media {
                let gates = target.media.admission.read(false, None).gates;
                if gates != target.notified_mask {
                    target.notified_mask = gates;
                    let _ = media.set_output_gates(target.media.identity, gates, false);
                    notify = true;
                }
            }
        }
        if notify {
            self.notify_ui();
        }
    }

    pub(crate) fn coverage_token(&self, index: usize) -> Token {
        let target = &self.targets[index];
        Token {
            output: target.media.identity.incarnation,
            shell: target.media.generations.shell,
            host: target.media.generations.host,
            session: self.session_generation,
            event: target.coalescer.event_generation,
            output_id: target.media.identity.id,
            topology: target.topology_id,
        }
    }

    pub(crate) fn messages_pending(&self) -> bool {
        let mut message = MSG::default();
        unsafe {
            PeekMessageW(
                &mut message,
                None,
                0,
                0,
                windows::Win32::UI::WindowsAndMessaging::PM_NOREMOVE,
            )
            .as_bool()
        }
    }

    /// True while the runtime's only live wallpaper is a still scene that has parked its
    /// renderer: a frame already on screen cannot be paused or repainted by other windows.
    fn scene_coverage_rests(&self) -> bool {
        self.media.is_none()
            && self.web.is_none()
            && self.scene.as_ref().is_some_and(crate::scene::SceneSession::parked)
    }

    /// Parks the window classifier and its deadlines with a parked still scene. Each paint
    /// or unpark wakes it for one fresh look before it may rest again.
    fn refresh_scene_coverage_rest(&mut self) {
        let parked = self.scene_coverage_rests();
        let paints = self.scene.as_ref().map_or(0, |scene| scene.paints());
        let was_resting = self.scene_rest.resting();
        match self.scene_rest.step(parked, paints) {
            crate::scene::SceneRestStep::Run => {}
            crate::scene::SceneRestStep::LookAgain => self.invalidate_all_coverage(),
            crate::scene::SceneRestStep::Rest if !was_resting => {
                for target in &mut self.targets {
                    target.certificate.revoke();
                    target.coalescer.cancel();
                }
            }
            crate::scene::SceneRestStep::Rest => {}
        }
    }

    pub(crate) fn service_coverage(&mut self) {
        if self.shutdown {
            return;
        }
        self.refresh_scene_coverage_rest();
        if self.scene_rest.resting() {
            return;
        }
        if self.media.is_none() && self.web.is_none() && self.scene.is_none() {
            return;
        }
        self.classify_coverage();
        self.sync_session_coverage();
    }

    /// Pauses web and scene wallpapers hidden behind other windows, as video outputs already are
    /// through their admission gates. A scene skips each hidden monitor; the web session has one
    /// pause for all its pages, so it stops when every web output is hidden.
    fn sync_session_coverage(&mut self) {
        for target in &mut self.targets {
            target.hidden = target.in_session() && target.covered_until_next_look();
        }
        if let Some(scene) = &mut self.scene {
            scene.set_covered(
                self.targets
                    .iter()
                    .filter(|target| target.shows("scene"))
                    .map(|target| target.hidden),
            );
        }
        let mut web_outputs = self
            .targets
            .iter()
            .filter(|target| target.shows("web"))
            .peekable();
        let covered = self.web.is_some()
            && web_outputs.peek().is_some()
            && web_outputs.all(|target| target.hidden);
        if covered != self.web_covered {
            self.web_covered = covered;
            self.publish_policy(false);
        }
    }

    fn classify_coverage(&mut self) {
        let own_pid = unsafe { GetCurrentProcessId() };
        let threshold_pct = self.adaptive_profile.partial_occlusion_pct;
        for index in 0..self.targets.len() {
            let in_session = self.targets[index].in_session();
            if !self.targets[index].dynamic
                || self.targets[index].released
                || self.targets[index].assignment.settings.behavior.covered == "keep"
            {
                // Nobody will look at this output: leaving the request pending would keep the
                // loop's deadline in the past and wake it without pause.
                if self.targets[index].certificate.positive && !self.targets[index].released {
                    self.invalidate_target(index, true);
                }
                self.targets[index].coalescer.dirty = false;
                self.targets[index].coalescer.deadline = i64::MAX;
                continue;
            }
            if !self.targets[index].certificate.positive
                && (self.global_mask() | self.targets[index].local_mask) != 0
            {
                self.targets[index].coalescer.dirty = false;
                self.targets[index].coalescer.deadline = i64::MAX;
                continue;
            }
            let now = now_us();
            let positive = self.targets[index].certificate.positive;
            let due = self.targets[index].coalescer.due(now);
            if positive
                && now < self.targets[index].certificate.expires_at - RENEWAL_LEAD_US
                && !due
            {
                continue;
            }
            if positive {
                let captured = self.targets[index].certificate;
                if now < captured.expires_at {
                    let host = self.targets[index].host.window();
                    let target_bounds = self.targets[index].mapping.bounds;
                    let valid = self.targets[index]
                        .classifier
                        .validate_with_threshold(&self.topology, host, target_bounds, threshold_pct);
                    let drained = !self.messages_pending();
                    let token = self.coverage_token(index);
                    let accepted = valid
                        && drained
                        && token == captured.token
                        && (in_session
                            || self
                                .media
                                .as_ref()
                                .map(|media| {
                                    media.renew_output_coverage(
                                        self.targets[index].media.identity,
                                        &captured,
                                        now,
                                        token,
                                        None,
                                    )
                                })
                                .transpose()
                                .ok()
                                .flatten()
                                .unwrap_or(false));
                    if accepted {
                        self.targets[index].certificate.observed_at = now;
                        self.targets[index].certificate.expires_at = now + CERTIFICATE_AGE_US;
                        let events = self.targets[index].coalescer.event_generation;
                        let leases = self.targets[index].coalescer.lease_generation;
                        let hints = self.targets[index].coalescer.discovery_generation;
                        self.targets[index].coalescer.publish(
                            events,
                            leases,
                            CoverageState::Covered,
                            hints,
                        );
                        self.targets[index].media.admission.set_policy_gates(
                            self.global_mask() | self.targets[index].local_mask,
                            None,
                        );
                        continue;
                    }
                }
                self.invalidate_target(index, true);
                continue;
            }
            if !due {
                continue;
            }
            let host = self.targets[index].host.window();
            let target_bounds = self.targets[index].mapping.bounds;
            let snapshot: CoverageSnapshot = self.targets[index].classifier.snapshot_with_threshold(
                &self.topology,
                host,
                own_pid,
                target_bounds,
                threshold_pct,
            );
            let drained = !self.messages_pending();
            let token = self.coverage_token(index);
            self.targets[index].proof = token;
            self.targets[index].media.admission.scope(token);
            let looks_covered = is_effectively_covered(snapshot.result, threshold_pct);
            let covered = drained && looks_covered;
            let witnesses = self.targets[index].classifier.witness_count();
            let issued = self.targets[index].certificate.issue(
                token,
                token,
                now,
                now_us(),
                witnesses,
                covered,
            );
            let accepted = issued
                && (in_session
                    || self
                        .media
                        .as_ref()
                        .map(|media| {
                            media.issue_output_coverage(
                                self.targets[index].media.identity,
                                &self.targets[index].certificate,
                            )
                        })
                        .transpose()
                        .ok()
                        .flatten()
                        .unwrap_or(false));
            if !accepted {
                let has_cov = self.targets[index].certificate.positive
                    || (self.targets[index]
                        .media
                        .admission
                        .read(false, None)
                        .gates
                        & litewall_core::policy::DESKTOP_COVERED)
                        != 0;
                if self.targets[index].certificate.positive {
                    self.targets[index].certificate.revoke();
                }
                self.targets[index].media.admission.set_policy_gates(
                    self.global_mask() | self.targets[index].local_mask,
                    None,
                );
                if has_cov {
                    self.targets[index].media.admission.revoke_coverage(None);
                }
            }
            let events = self.targets[index].coalescer.event_generation;
            let leases = self.targets[index].coalescer.lease_generation;
            let hints = self.targets[index].coalescer.discovery_generation;
            self.targets[index].coalescer.publish(
                events,
                leases,
                if accepted {
                    CoverageState::Covered
                } else {
                    CoverageState::Unknown
                },
                hints,
            );
            if in_session && looks_covered && !drained {
                // Unrelated messages were waiting (a web page posts its own), and no window
                // event has to follow them: look again.
                self.targets[index].coalescer.discover(now_us());
            }
            self.notify_ui();
        }
    }

    pub(crate) fn session_snapshot(&mut self, force: bool) {
        let observation = read_session();
        self.session_gate.observe(&observation, now_us());
        self.policy.set(LOCKED, self.session_gate.locked());
        self.policy.set(REMOTE, is_remote_session());
        let (saver, ac_dc) = power_snapshot();
        self.saver_active = saver;
        self.ac_dc = ac_dc;
        self.resource_snapshot(force);
        self.power_policy();
        self.gate_dirty = true;
    }

    pub(crate) fn resource_snapshot(&mut self, force: bool) {
        let pressure = self
            .memory_low
            .as_ref()
            .map(|handle| litewall_win::session::read_memory_pressure(handle.get()))
            .unwrap_or_default();
        self.memory_query_ok = pressure.query_ok;
        self.last_memory_pressure = pressure;
        let prev_kernel_low = self.kernel_memory_low;
        self.kernel_memory_low = pressure.query_ok && pressure.kernel_low;
        let changed = self.resource_gate.observe(
            self.memory_query_ok,
            pressure.is_critical(),
            now_us(),
            force,
        );
        self.memory_low_active = self.resource_gate.active();
        self.policy
            .set(policy::RESOURCE_PRESSURE, self.memory_low_active);
        if self.kernel_memory_low && !self.memory_low_active {
            if !prev_kernel_low {
                if let Some(media) = &self.media {
                    media.trim_memory();
                }
            }
            self.soft_memory_recheck_at = Some(Instant::now() + Duration::from_secs(5));
        } else {
            self.soft_memory_recheck_at = None;
        }
        if changed {
            self.memory_transitions += 1;
            self.gate_dirty = true;
        }
        // Periodic idle trim: a long-running engine otherwise holds
        // its warm-up footprint (decoder pools, arena capacity)
        // forever. Media trim + working-set trim only touch cold
        // pages; gate on 60s so a busy tick never double-trims.
        let trim_due = self
            .last_idle_trim_at
            .is_none_or(|at| at.elapsed() >= std::time::Duration::from_secs(60));
        if trim_due && self.config.active && !self.memory_low_active {
            self.last_idle_trim_at = Some(Instant::now());
            if let Some(media) = &self.media {
                media.trim_memory();
            }
            litewall_win::process::trim_working_set();
        }
    }

    pub(crate) fn power_policy(&mut self) {
        let conserving = self.conserving();
        let all_pause = if self.config.assignments.is_empty() {
            self.config.settings.behavior.power == "pause"
        } else {
            self.config
                .assignments
                .iter()
                .all(|assignment| assignment.settings.behavior.power == "pause")
        };
        self.policy.set(SAVER, conserving && all_pause);
        if let Some(media) = &self.media {
            media.settings(
                &self.config.settings,
                self.config.settings.effective_rate(conserving),
            );
            for target in &self.targets {
                if target.dynamic {
                    media.output_settings(
                        target.media.identity,
                        &target.assignment.settings,
                        target.assignment.settings.effective_rate(conserving),
                    );
                }
            }
        }
        self.recompute_adaptive_profile(true);
    }

    pub(crate) fn reconcile_transient(&mut self) {
        let now = now_us();
        if self.session_gate.due(now) {
            let observation = read_session();
            if self.session_gate.observe(&observation, now) {
                self.policy.set(LOCKED, self.session_gate.locked());
                self.gate_dirty = true;
            }
        }
        if self.resource_gate.due(now) {
            self.resource_snapshot(false);
        }
        if self
            .soft_memory_recheck_at
            .is_some_and(|at| Instant::now() >= at)
        {
            self.soft_memory_recheck_at = None;
            self.resource_snapshot(false);
        }
    }

    pub(crate) fn stop_domain(&mut self) {
        self.preloader.clear();
        // Return freed pages NOW, at stop — not just at the next
        // start_domain. HeapCompact (inside trim_working_set) is the
        // only call here that gives commit back; without it, a
        // pause/stop holds the old domain's footprint indefinitely
        // and a restart's fresh pools grow a new high-water beside
        // it (peak commit ratcheted ~+22 MB per monitor-mode switch
        // in measurement). The media session is joined below, so by
        // the time we trim, its pools really are free.
        if let Some(mut media) = self.media.take() {
            let snapshot = media.snapshot(false);
            accumulate_counters(&mut self.completed_counters, &snapshot);
            self.last_video = snapshot;
            media.stop();
        }
        // The WebView2 views are children of the output hosts; tell the pages
        // the media feed is gone, then drop them before the host windows go.
        if let Some(web) = &self.web {
            web.push_media_status(false);
        }
        drop(self.web.take());
        // Scene swapchains and renderers go before the hosts they present to.
        drop(self.scene.take());
        self.scene_rest.reset();
        self.web_audio.set_enabled(false);
        self.web_audio_pushed = None;
        self.web_media.set_enabled(false);
        self.web_media_last = None;
        self.web_mouse_last = None;
        self.web_dirs_at = None;
        self.targets.clear();
        self.shell_process = None;
        self.rotations.clear();
        // Trim-on-pause toggle: off keeps the working set warm for a
        // fast resume; on (default) returns pages immediately.
        if self.config.settings.behavior.trim_on_pause {
            litewall_win::process::trim_working_set();
        }
    }

    pub(crate) fn fallback_internal(&mut self, reason: &str) {
        let posters: Vec<(OutputMapping, OutputAssignment)> = self
            .targets
            .iter()
            .map(|target| (target.mapping.clone(), target.assignment.clone()))
            .collect();
        self.stop_domain();
        self.error = reason.to_string();
        self.recovery_reason = reason.to_string();
        self.state = "static-fallback".into();
        if !posters.is_empty() {
            for (mapping, assignment) in posters {
                let _ = self.poster_for(&mapping, &assignment);
            }
        } else if !self.config.poster.is_empty() {
            let _ = wallpaper::set_static_wallpaper(
                &self.config.poster,
                if self.config.fit.is_empty() {
                    "fill"
                } else {
                    &self.config.fit
                },
            );
        }
        self.persist_status();
        self.notify_ui();
    }

    pub(crate) fn start_domain(&mut self) -> Result<()> {
        self.start_domain_with_options(None, true)
    }

    pub(crate) fn start_domain_with_options(
        &mut self,
        pre_probed: Option<Topology>,
        restore_untargeted: bool,
    ) -> Result<()> {
        self.stop_domain();
        // Evict the old domain's pages before the new one allocates:
        // without this, peak commit grows ~11 MB per mode switch
        // (measured) as fresh pools land beside not-yet-reclaimed
        // ones. EmptyWorkingSet is cheap and only touches cold pages.
        litewall_win::process::trim_working_set();
        if self.policy.has(policy::RESOURCE_PRESSURE) {
            self.enter_resource_fallback("system low-memory state; static poster required");
            self.attach_tray();
            self.sync_hotkeys();
            return Ok(());
        }
        self.assignment_epoch += 1;
        self.topology_id += 1;
        self.topology = match pre_probed {
            Some(topology) => topology,
            None => inspect_topology(true),
        };
        startup_trace().mark(Stage::Mapping);
        if !self.topology.qualified() || self.topology.outputs.is_empty() {
            let reason = Self::host_fallback_reason(
                self.topology.qualified(),
                self.topology.outputs.is_empty(),
                &self.topology.reason,
            );
            self.fallback_internal(&reason);
            self.attach_tray();
            self.sync_hotkeys();
            let _ = self.schedule_fast_host_recovery("Waiting for desktop host", &reason);
            return Ok(());
        }
        let outputs_snapshot = self.topology.outputs.clone();
        if heal_config_assignments(&mut self.config, &outputs_snapshot) {
            self.persist_config();
        }
        if restore_untargeted {
            let _ = wallpaper::restore_managed_wallpapers(
                &self.config.output,
                self.config.output.is_empty(),
            );
        }
        let resolved = resolve_outputs(&self.config, &self.topology.outputs);
        self.unresolved_outputs = resolved.unresolved.clone();
        // Single-output mode: outputs outside `only_output` never even
        // become targets — no host, no presenter, no swapchain. (The
        // decoder was already shared; this saves the other outputs'
        // surfaces. Unmatched name = fall back to all outputs rather
        // than a black desktop, and say so in failures.)
        let only_filter = self.config.settings.behavior.only_output.clone();
        let mut only_matched = only_filter.is_empty()
            || self
                .topology
                .outputs
                .iter()
                .any(|m| Self::only_output_match(&only_filter, m));
        let global = self.global_mask();
        // Dead-engine fallback, installed once per domain start (see below).
        let mut fallback_installed = false;
        let mut dynamic = 0usize;
        let mut failures = Vec::new();
        for mapping in self.topology.outputs.clone().into_iter().take(8) {
            if only_matched && !Self::only_output_match(&only_filter, &mapping) {
                continue;
            }
            let assignment = if self.config.monitor_mode == "per-monitor" {
                resolved.concrete.assignment(&mapping.monitor)
            } else {
                OutputAssignment {
                    monitor: mapping.monitor.clone(),
                    path: self.config.path.clone(),
                    poster: self.config.poster.clone(),
                    fit: self.config.fit.clone(),
                    playlist: String::new(),
                    identity: mapping.stable_identity.clone(),
                    settings: self.config.settings.clone(),
                    playlist_index: 0,
                }
            };
            let id = if let Some(id) = self.output_ids.get(&mapping.monitor) {
                *id
            } else {
                self.next_output_id += 1;
                self.output_ids
                    .insert(mapping.monitor.clone(), self.next_output_id);
                self.next_output_id
            };
            self.next_incarnation += 1;
            self.next_host += 1;
            let generations = Generations {
                shell: self.topology.birth,
                host: self.next_host,
                graphics: 1,
                media: self.assignment_epoch,
            };
            let incarnation = self.next_incarnation;
            let mut record = OutputRecord::new(
                OutputIdentity { id, incarnation },
                generations,
                global | INVALID_HOST,
                Certificate::default(),
            );
            record.topology_generation = self.topology_id;
            let media = Arc::new(record);
            let proof = Token {
                output: incarnation,
                shell: generations.shell,
                host: generations.host,
                session: self.session_generation,
                event: 1,
                output_id: id,
                topology: self.topology_id,
            };
            media.admission.scope(proof);
            let mut target = Target {
                mapping: mapping.clone(),
                kind: media_kind_for_path(&assignment.path),
                assignment: assignment.clone(),
                media: media.clone(),
                host: DesktopHost::default(),
                classifier: CoverageClassifier::new()?,
                certificate: Certificate::default(),
                coalescer: Coalescer::default(),
                local_mask: 0,
                dynamic: false,
                ready: false,
                poster_verified: false,
                poster_error: String::new(),
                proof,
                topology_id: self.topology_id,
                notified_mask: u32::MAX,
                released: false,
                hidden: false,
            };
            // Cold start goes straight to the live host: the poster install
            // (compose + COM wallpaper call, ~600 ms per output, serial) was the
            // bulk of first-Apply latency, and the video covers the desktop within
            // a frame of the host existing. Static poster is installed by the
            // paths that actually need one (hibernation, static fallback,
            // release_target), which call poster_for themselves.
            target.poster_verified = true;
            // Dead-engine fallback (cheap, once): point the registry wallpaper
            // at the already-staged managed poster so a kill/crash leaves the
            // current frame instead of a solid colour. The file is staged at
            // Apply time, so this is just the legacy SPI call — no compose.
            if !fallback_installed
                && !assignment.poster.is_empty()
                && std::path::Path::new(&assignment.poster).is_file()
            {
                fallback_installed =
                    wallpaper::set_desktop_wallpaper_fallback(&assignment.poster).is_ok();
            }
            if !mapping.supported {
                failures.push("output unsupported".into());
            }
            if mapping.supported && target.poster_verified {
                let callback = litewall_core::output_topology::OutputCallback {
                    output: media.identity,
                    topology: self.topology_id,
                    host: generations.host,
                };
                match target
                    .host
                    .create_output(&self.topology, &mapping, self.window, callback)
                {
                    Ok(()) => {
                        target.dynamic = true;
                        target.media.admission.set_policy_gates(global, None);
                        dynamic += 1;
                    }
                    Err(error) => failures.push(format!("host: {}", capability_message(&error))),
                }
            }
            self.targets.push(target);
        }
        if dynamic == 0 {
            let mut reason = if failures.is_empty() {
                "targeted poster/host attachment".to_string()
            } else {
                format!("targeted poster/host attachment: {}", failures.join("; "))
            };
            if !only_matched {
                reason.push_str(&format!(
                    "; only-output '{only_filter}' matched no display — showing on all outputs (fix or clear the setting)"
                ));
            }
            self.fallback_internal(&reason);
            self.attach_tray();
            self.sync_hotkeys();
            let _ = self.schedule_fast_host_recovery("Waiting for desktop host", &reason);
            return Ok(());
        }
        let shell = hr(
            unsafe {
                OpenProcess(
                    windows::Win32::System::Threading::PROCESS_ACCESS_RIGHTS(
                        PROCESS_QUERY_LIMITED_INFORMATION.0 | 0x0010_0000,
                    ),
                    false,
                    self.topology.pid,
                )
            },
            "shell process notification",
        )?;
        let shell =
            OwnedHandle::new(shell).ok_or_else(|| Error::new("shell process notification"))?;
        let mut created = windows::Win32::Foundation::FILETIME::default();
        let mut exited = windows::Win32::Foundation::FILETIME::default();
        let mut kernel = windows::Win32::Foundation::FILETIME::default();
        let mut user = windows::Win32::Foundation::FILETIME::default();
        if unsafe {
            windows::Win32::System::Threading::GetProcessTimes(
                shell.get(),
                &mut created,
                &mut exited,
                &mut kernel,
                &mut user,
            )
        }
        .is_err()
        {
            return Err(Error::new("shell lease birth"));
        }
        let stamp = (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime);
        require(stamp == self.topology.birth, "shell lease identity")?;
        self.shell_process = Some(shell);
        let conserving = self.conserving();
        // Web wallpapers run in frame-web's WebView2 host, one view per output
        // host window, instead of the media session. A per-monitor assignment
        // can mix the two, so each session covers only the outputs whose
        // assignment is of its kind and both can be live at once.
        let any_web_target = self.targets.iter().any(|t| t.dynamic && t.kind == "web");
        if any_web_target {
            // A cold start has no studio to push the saved property edits:
            // the overrides in web-props.json and the directory properties
            // of the project folder come back here.
            if self.web_props.is_empty() && self.web_dirs.is_empty() {
                let (props, dirs) = saved_web_state(&self.targets);
                self.web_props = props;
                self.web_dirs = dirs;
            }
            match crate::web::WebSession::start(&self.config, &self.targets, &self.web_props) {
                Ok(mut web) => {
                    web.bind_directories(&self.web_dirs);
                    self.web = Some(web);
                    for target in &mut self.targets {
                        if target.dynamic && target.kind == "web" {
                            target.ready = true;
                            unsafe {
                                let _ = ShowWindow(target.host.window(), SW_SHOWNOACTIVATE);
                            }
                        }
                    }
                }
                Err(error) => {
                    let reason = capability_message(&error);
                    self.fallback_internal(&reason);
                    self.attach_tray();
                    self.sync_hotkeys();
                    return Ok(());
                }
            }
        }
        let any_scene_target = self.targets.iter().any(|t| t.dynamic && t.kind == "scene");
        if any_scene_target {
            // Scene overrides saved by the studio key by the scene folder's
            // canonical path in the same web-props.json.
            if self.scene_props.is_empty() {
                self.scene_props = saved_scene_props(&self.targets);
            }
            match crate::scene::SceneSession::start(&self.config, &self.targets) {
                Ok(mut scene) => {
                    if !self.scene_props.is_empty() {
                        scene.apply_user_properties(self.scene_props.clone());
                    }
                    self.scene = Some(scene);
                    self.scene_rest.reset();
                    for target in &mut self.targets {
                        if target.dynamic && target.kind == "scene" {
                            target.ready = true;
                            unsafe {
                                let _ = ShowWindow(target.host.window(), SW_SHOWNOACTIVATE);
                            }
                        }
                    }
                }
                Err(error) => {
                    let reason = capability_message(&error);
                    self.fallback_internal(&reason);
                    self.attach_tray();
                    self.sync_hotkeys();
                    return Ok(());
                }
            }
        }
        let mut bindings = Vec::new();
        for target in &self.targets {
            if !target.dynamic || matches!(target.kind, "web" | "scene") {
                continue;
            }
            let mut asset = self.config.clone();
            asset.kind = target.kind.into();
            asset.assignments.clear();
            asset.path = target.assignment.path.clone();
            asset.poster = target.assignment.poster.clone();
            asset.fit = target.assignment.fit.clone();
            asset.settings = target.assignment.settings.clone();
            let binding = Binding {
                window: target.host.window(),
                output: target.media.clone(),
                fit: target.assignment.fit.clone(),
                expected_adapter: target.mapping.adapter,
                assignment: asset,
                effective_rate: target.assignment.settings.effective_rate(conserving),
            };
            bindings.push(binding);
        }
        if bindings.is_empty() {
            // Every dynamic output is a web view: no media session to start.
            self.last_gov_sample_at = None;
            startup_trace().mark(Stage::Host);
            self.state = if self.web.is_some() {
                "web".into()
            } else {
                "scene".into()
            };
            self.error.clear();
            self.recovery_reason.clear();
            self.publish_policy(false);
            self.attach_tray();
            self.sync_hotkeys();
            self.load_rotations();
            self.notify_ui();
            return Ok(());
        }
        match VideoSession::new(self.window, self.config.clone(), bindings) {
            Ok(media) => {
                if self.config.monitor_mode == "span" {
                    let crops = self.compute_span_crops();
                    if !crops.is_empty() {
                        media.set_span_crops(crops);
                    }
                }
                self.media = Some(media);
                self.last_gov_sample_at = None;
                self.recompute_adaptive_profile(true);
                startup_trace().mark(Stage::Host);
                self.state = if self.config.kind == "image" {
                    "static-gpu".into()
                } else {
                    "video-starting".into()
                };
                self.error.clear();
                self.recovery_reason.clear();
                self.publish_policy(false);
                self.attach_tray();
                self.sync_hotkeys();
                self.load_rotations();
                self.schedule_neighbor_preload();
                self.notify_ui();
                Ok(())
            }
            Err(error) => {
                let reason = capability_message(&error);
                if Self::is_resource_pressure_reason(&reason) {
                    self.enter_resource_fallback(&reason);
                } else {
                    self.fallback_internal(&reason);
                    let _ = self.schedule_auto_recovery("Automatic playback recovery", &reason);
                }
                self.attach_tray();
                self.sync_hotkeys();
                Ok(())
            }
        }
    }

    pub(crate) fn compute_span_crops(
        &self,
    ) -> Vec<(OutputIdentity, Option<windows::Win32::Foundation::RECT>)> {
        let mut v_left = i32::MAX;
        let mut v_top = i32::MAX;
        let mut v_right = i32::MIN;
        let mut v_bottom = i32::MIN;
        for t in &self.targets {
            if t.dynamic {
                v_left = v_left.min(t.mapping.bounds.left);
                v_top = v_top.min(t.mapping.bounds.top);
                v_right = v_right.max(t.mapping.bounds.right);
                v_bottom = v_bottom.max(t.mapping.bounds.bottom);
            }
        }
        let v_w = i64::from((v_right - v_left).max(1));
        let v_h = i64::from((v_bottom - v_top).max(1));
        self.targets
            .iter()
            .filter(|t| t.dynamic)
            .map(|t| {
                let b = t.mapping.bounds;
                let rect = windows::Win32::Foundation::RECT {
                    left: ((i64::from(b.left - v_left) * 10_000) / v_w).clamp(0, 9_999) as i32,
                    top: ((i64::from(b.top - v_top) * 10_000) / v_h).clamp(0, 9_999) as i32,
                    right: ((i64::from(b.right - v_left) * 10_000) / v_w).clamp(1, 10_000) as i32,
                    bottom: ((i64::from(b.bottom - v_top) * 10_000) / v_h).clamp(1, 10_000)
                        as i32,
                };
                (t.media.identity, Some(rect))
            })
            .collect()
    }

    pub(crate) fn attach_tray(&mut self) {
        // The studio's tray stub (`rustywallpaper.exe --resident`) owns the one
        // RustyWallpaper icon in the notification area: its accent mark and its
        // themed menu. The runtime attaches none, so one app never shows two
        // icons (issue #5).
        let _ = self.tray.registered();
    }

    pub(crate) fn request_rebuild(&mut self, reason: &str) {
        self.request_rebuild_after(reason, Duration::from_millis(150));
    }

    pub(crate) fn request_rebuild_after(&mut self, reason: &str, delay: Duration) {
        if self.shutdown || !self.config.active {
            return;
        }
        self.needs_rebuild = true;
        let candidate = Instant::now() + delay;
        self.rebuild_at = Some(self.rebuild_at.map_or(candidate, |prev| prev.max(candidate)));
        self.recovery_reason = reason.to_string();
        self.invalidate_all_coverage();
    }

    pub(crate) fn invalidate_all_coverage(&mut self) {
        for index in 0..self.targets.len() {
            if self.targets[index].dynamic {
                self.invalidate_target(index, true);
            }
        }
    }

    pub(crate) fn is_resource_pressure_reason(reason: &str) -> bool {
        let lower = reason.to_ascii_lowercase();
        lower.contains("low-memory")
            || lower.contains("low memory")
            || lower.contains("memory pressure")
            || lower.contains("graphics budget")
            || lower.contains("budget exceeded")
            || lower.contains("allocation budget")
    }

    pub(crate) fn host_fallback_reason(
        qualified: bool,
        outputs_empty: bool,
        topology_reason: &str,
    ) -> String {
        if qualified && outputs_empty {
            "display output mapping is not ready yet".to_string()
        } else if topology_reason.is_empty() {
            "desktop host structure is not ready or unsupported".to_string()
        } else {
            topology_reason.to_string()
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn is_transient_gpu_reason(reason: &str) -> bool {
        let lower = reason.to_ascii_lowercase();
        lower.contains("removed")
            || lower.contains("reset")
            || lower.contains("device")
            || lower.contains("gpu")
            || lower.contains("swapchain")
            || lower.contains("timeout")
            || lower.contains("capacity")
    }

    pub(crate) fn is_terminal_media_reason(reason: &str) -> bool {
        let lower = reason.to_ascii_lowercase();
        lower.contains("missing")
            || lower.contains("not found")
            || lower.contains("choose an existing local")
            || lower.contains("cannot find the file")
            || lower.contains("path not found")
            || lower.contains("hdr")
            || lower.contains("10-bit")
            || lower.contains("bt.2020")
            || lower.contains("interlaced")
            || lower.contains("4k")
            || lower.contains("codec")
            || lower.contains("unsupported decoded format")
            || lower.contains("unsupported format")
            || lower.contains("no video stream")
            || lower.contains("contains no frames")
    }

    pub(crate) fn fast_host_wait_delay(attempt: u32) -> Duration {
        let ms = match attempt {
            0..=15 => 15,
            16..=30 => 30,
            31..=45 => 75,
            _ => 150,
        };
        Duration::from_millis(ms)
    }

    pub(crate) fn auto_recovery_delay(attempt: u32) -> Duration {
        let ms = match attempt {
            0 => 250,
            1 => 500,
            2 => 1_000,
            3 => 2_000,
            4 => 5_000,
            5 => 10_000,
            _ => 30_000,
        };
        Duration::from_millis(ms)
    }

    /// Whether a wallpaper path still exists on disk. A scene or web wallpaper
    /// is a project folder rather than a file, so those count too: without
    /// them the boot recovery gave up and the desktop stayed blank until the
    /// studio was opened (issue #5).
    pub(crate) fn media_asset_exists(path: &str) -> bool {
        if path.is_empty() {
            return false;
        }
        if std::path::Path::new(path).is_file() {
            return true;
        }
        litewall_core::config::is_scene_path(path) || litewall_core::config::is_web_path(path)
    }

    pub(crate) fn has_existing_media_asset(&self) -> bool {
        Self::media_asset_exists(&self.config.path)
            || self
                .config
                .assignments
                .iter()
                .any(|assignment| Self::media_asset_exists(&assignment.path))
    }

    pub(crate) fn schedule_fast_host_recovery(&mut self, prefix: &str, reason: &str) -> bool {
        self.schedule_recovery_with(prefix, reason, Self::fast_host_wait_delay)
    }

    pub(crate) fn schedule_auto_recovery(&mut self, prefix: &str, reason: &str) -> bool {
        self.schedule_recovery_with(prefix, reason, Self::auto_recovery_delay)
    }

    pub(crate) fn schedule_recovery_with(
        &mut self,
        prefix: &str,
        reason: &str,
        backoff: fn(u32) -> Duration,
    ) -> bool {
        if Self::is_resource_pressure_reason(reason) {
            self.enter_resource_fallback(reason);
            return true;
        }
        if self.shutdown
            || !self.config.active
            || !is_media_kind(&self.config.kind)
            || !self.has_existing_media_asset()
            || Self::is_terminal_media_reason(reason)
        {
            return false;
        }
        if !self.needs_rebuild {
            let attempt = self.recovery_attempts;
            self.recovery_attempts = self.recovery_attempts.saturating_add(1);
            self.recovery_count += 1;
            let delay = backoff(attempt);
            self.request_rebuild_after(&format!("{prefix}: {reason}"), delay);
        }
        true
    }

    pub(crate) fn ensure_hosts_attached(&mut self) {
        if self.shutdown || self.needs_rebuild || self.targets.is_empty() {
            return;
        }
        let broken = self.targets.iter().any(|target| {
            target.dynamic
                && !target.released
                && !target.host.ensure_attached(&self.topology, target.ready)
        });
        if broken {
            self.request_rebuild("Explorer/host Z-order detached");
        }
    }

    pub(crate) fn resource_retry_backoff_secs(attempt: u32) -> u64 {
        match attempt {
            0 => 10,
            1 => 15,
            _ => 30,
        }
    }

    pub(crate) fn clear_resource_restore(&mut self) {
        self.resource_restore = false;
        self.resource_retry_at = None;
        self.resource_retry_attempts = 0;
    }

    pub(crate) fn schedule_resource_retry(&mut self) {
        let delay = Duration::from_secs(Self::resource_retry_backoff_secs(
            self.resource_retry_attempts,
        ));
        self.resource_retry_attempts = self.resource_retry_attempts.saturating_add(1);
        self.resource_retry_at = Some(Instant::now() + delay);
    }

    pub(crate) fn graphics_budget_ready(&self) -> bool {
        let mut adapters: Vec<u64> = Vec::new();
        for output in &self.topology.outputs {
            if output.supported && !adapters.contains(&output.adapter) {
                adapters.push(output.adapter);
            }
        }
        if adapters.is_empty() {
            adapters.push(0);
        }
        adapters
            .into_iter()
            .all(litewall_media::d3d::graphics_budget_available)
    }

    pub(crate) fn enter_resource_fallback(&mut self, reason: &str) {
        self.preloader.clear();
        self.resource_snapshot(true);
        let is_media_kind = is_media_kind(&self.config.kind);
        self.resource_restore |= self.config.active && is_media_kind;
        if self.resource_restore && !self.memory_low_active {
            self.schedule_resource_retry();
        } else {
            self.resource_retry_at = None;
        }
        if self.media.is_some() || !self.targets.is_empty() || self.state != "static-fallback" {
            self.fallback_internal(reason);
        } else {
            self.error = reason.to_string();
            self.recovery_reason = reason.to_string();
            self.persist_status();
            self.notify_ui();
        }
    }

    pub(crate) fn check_terminate_gates(&mut self) {
        let is_media_kind = is_media_kind(&self.config.kind);
        if self.media.is_some() || self.web.is_some() || self.scene.is_some() {
            if self.policy.has(SUSPENDING | REMOTE) {
                self.suspended_restore |= self.config.active && is_media_kind;
                self.fallback_internal(
                    "power/session policy uses static poster; explicit resume requalifies",
                );
                return;
            }
            if self.policy.has(policy::RESOURCE_PRESSURE) {
                self.enter_resource_fallback("system low-memory state; static poster required");
                return;
            }
        }
        if self.media.is_none()
            && self.web.is_none()
            && self.scene.is_none()
            && (self.suspended_restore || self.resource_restore)
            && self.config.active
            && is_media_kind
            && !self.policy.has(
                SUSPENDING | REMOTE | LOCKED | policy::DISPLAY_OFF | policy::RESOURCE_PRESSURE,
            )
        {
            if let Some(retry_at) = self.resource_retry_at {
                if Instant::now() < retry_at {
                    return;
                }
            }
            if self.resource_restore
                && self.resource_retry_at.is_some()
                && !self.graphics_budget_ready()
            {
                self.schedule_resource_retry();
                return;
            }
            self.suspended_restore = false;
            self.resource_restore = false;
            self.resource_retry_at = None;
            if let Err(error) = self.start_domain() {
                let reason = capability_message(&error);
                if Self::is_resource_pressure_reason(&reason) {
                    self.enter_resource_fallback(&reason);
                } else {
                    self.fallback_internal(&reason);
                    let _ = self.schedule_auto_recovery("Automatic resume recovery", &reason);
                }
            }
        }
    }

    pub(crate) fn load_rotations(&mut self) {
        self.rotations.clear();
        if self
            .config
            .assignments
            .iter()
            .all(|assignment| assignment.playlist.is_empty())
        {
            return;
        }
        let Ok(lists) = playlists::load_playlists() else {
            return;
        };
        for assignment in &self.config.assignments {
            if assignment.playlist.is_empty() {
                continue;
            }
            let Some(playlist) = lists.iter().find(|list| list.id == assignment.playlist) else {
                continue;
            };
            if playlist.items.is_empty() {
                continue;
            }
            let mut cursor = PlaylistCursor::default();
            cursor.reset(playlist, assignment.playlist_index, &mut self.rng);
            self.rotations.insert(
                assignment.monitor.clone(),
                Rotation {
                    playlist: playlist.clone(),
                    cursor,
                    due: None,
                    eligible: false,
                },
            );
        }
    }

    pub(crate) fn rotation_deadline(&self) -> Option<Instant> {
        self.rotations
            .values()
            .filter_map(|rotation| rotation.due)
            .min()
    }

    pub(crate) fn service_rotations(&mut self) {
        if self.rotations.is_empty() || self.shutdown {
            return;
        }
        let now_us_value = now_us();
        let now = Instant::now();
        let mut advance = Vec::new();
        for (monitor, rotation) in &mut self.rotations {
            if self.media.is_none() && self.web.is_none() && self.scene.is_none() {
                rotation.eligible = false;
                rotation.due = None;
                continue;
            }
            let target = self
                .targets
                .iter()
                .find(|target| &target.mapping.monitor == monitor);
            let eligible = target.is_some_and(|target| {
                target.dynamic
                    && target.ready
                    && target
                        .media
                        .admission
                        .read(true, Some(now_us_value))
                        .effective(now_us_value)
                        == 0
            });
            if !eligible || rotation.playlist.seconds == 0 {
                rotation.eligible = false;
                rotation.due = None;
                continue;
            }
            if !rotation.eligible {
                rotation.eligible = true;
                rotation.due =
                    Some(now + Duration::from_secs(u64::from(rotation.playlist.seconds)));
            } else if rotation.due.is_some_and(|due| now >= due) {
                advance.push(monitor.clone());
            }
        }
        for monitor in advance {
            let mut command = Command::default();
            command.verb = "next".into();
            command.output = monitor.clone();
            let result = self.execute(command, None);
            if result.bool_field("ok") == Some(false) {
                if let Some(rotation) = self.rotations.get_mut(&monitor) {
                    rotation.playlist.seconds = 0;
                    rotation.due = None;
                }
                eprintln!(
                    "playlist stopped: {}",
                    result.str_field("error").unwrap_or("unknown error")
                );
            }
        }
    }

    pub(crate) fn active_assignments(&self, outputs: &[OutputMapping]) -> Vec<OutputAssignment> {
        if !self.config.assignments.is_empty() {
            let mut copy = self.config.clone();
            heal_config_assignments(&mut copy, outputs);
            return copy.assignments;
        }
        if !self.targets.is_empty() {
            return self
                .targets
                .iter()
                .map(|target| {
                    let mut assignment = target.assignment.clone();
                    assignment.monitor = target.mapping.monitor.clone();
                    assignment.identity = target.mapping.stable_identity.clone();
                    assignment
                })
                .collect();
        }
        Vec::new()
    }

    pub(crate) fn select_playlist_item(
        &self,
        assignment: &mut OutputAssignment,
        playlist: &Playlist,
        index: usize,
    ) -> Result<()> {
        let source = playlist
            .items
            .get(index)
            .ok_or_else(|| Error::new("Playlist index"))?;
        let library = playlists::read_library()?;
        let items = library
            .get("items")
            .and_then(Json::as_array)
            .ok_or_else(|| Error::new("Playlist wallpaper was removed from library"))?;
        let found = items
            .iter()
            .find(|item| item.get("path").and_then(Json::as_str) == Some(source.as_str()));
        let found =
            found.ok_or_else(|| Error::new("Playlist wallpaper was removed from library"))?;
        let file = std::path::Path::new(source);
        let bytes = found.get("bytes").and_then(Json::as_f64).unwrap_or(0.0);
        let revision = found.get("revision").and_then(Json::as_str).unwrap_or("");
        let facts = fileio::file_facts(file)
            .map_err(|_| Error::new("Playlist source changed; add the video again"))?;
        if !file.is_file() || bytes as u64 != facts.size || revision != facts.modified.to_string() {
            return Err(Error::new("Playlist source changed; add the video again"));
        }
        assignment.path = source.clone();
        assignment.poster = found
            .get("poster")
            .and_then(Json::as_str)
            .unwrap_or("")
            .to_string();
        assignment.playlist = playlist.id.clone();
        assignment.playlist_index = index;
        let validated = self.validate_assignment(assignment.clone())?;
        *assignment = validated;
        Ok(())
    }

    pub(crate) fn validate_assignment(&self, mut assignment: OutputAssignment) -> Result<OutputAssignment> {
        let source = paths::absolute(std::path::Path::new(&assignment.path))?;
        if media_kind_for_path(&assignment.path) == "web" {
            require(
                !source.to_string_lossy().starts_with(r"\\"),
                "Existing local assignment video",
            )?;
            frame_web::resolve_web_wallpaper_input(&source)
                .map_err(|e| Error::new(format!("web wallpaper: {e}")))?;
            assignment.path = source.to_string_lossy().to_string();
            assignment.poster.clear();
            return Ok(assignment);
        }
        if media_kind_for_path(&assignment.path) == "scene" {
            require(
                !source.to_string_lossy().starts_with(r"\\") && source.exists(),
                "Existing local assignment video",
            )?;
            crate::scene::check_shader(&source)?;
            assignment.path = source.to_string_lossy().to_string();
            assignment.poster.clear();
            return Ok(assignment);
        }
        require(
            !source.to_string_lossy().starts_with(r"\\") && source.is_file(),
            "Existing local assignment video",
        )?;
        assignment.path = source.to_string_lossy().to_string();
        if assignment.poster.is_empty() && infer_media_kind(&assignment.path) != "video" {
            imaging::validate_image(&source)?;
            assignment.poster = assignment.path.clone();
            return Ok(assignment);
        }
        let poster_source = paths::absolute(std::path::Path::new(&assignment.poster))?;
        imaging::validate_image(&poster_source)?;
        // Managed (current or legacy Pictures) copies are already staged:
        // keep the path as-is, so healing an old config never mints a new
        // GUID copy in Pictures again. Anything else gets staged (deduped)
        // into the app-data managed dir.
        if !is_in_managed_poster_dir(&poster_source) {
            let target = stage_managed_poster(&poster_source)?;
            assignment.poster = target.to_string_lossy().to_string();
        }
        Ok(assignment)
    }

    pub(crate) fn record_recent(&self) {
        let _ = (|| -> Result<()> {
            let file = self.directory.join("recent.json");
            let mut rows = if file.is_file() {
                fileio::read_json(&file, 512 * 1024)?
            } else {
                Json::array()
            };
            let array = rows
                .as_array_mut()
                .ok_or_else(|| Error::new("Recent metadata bound"))?;
            if array.len() > 64 {
                return Err(Error::new("Recent metadata bound"));
            }
            let at = (litewall_win::session::now_filetime() / 10_000_000) as f64;
            let paths: Vec<String> = if self.config.assignments.is_empty() {
                vec![self.config.path.clone()]
            } else {
                self.config
                    .assignments
                    .iter()
                    .map(|assignment| assignment.path.clone())
                    .collect()
            };
            for path in paths {
                array.retain(|row| row.get("path").and_then(Json::as_str) != Some(path.as_str()));
                let mut item = Json::object();
                item.set("path", path).set("at", at);
                array.insert(0, item);
                if array.len() > 64 {
                    array.pop();
                }
            }
            fileio::write_json(&file, &rows)
        })();
    }

    pub(crate) fn persist_config(&mut self) {
        let _ = fileio::write_json(&self.directory.join("config.json"), &self.config.json());
    }

    pub(crate) fn persist_status(&mut self) {
        let status = self.snapshot(false);
        let _ = fileio::write_json(&self.directory.join("last-status.json"), &status);
        self.last_status_persist = Some(Instant::now());
    }

    pub(crate) fn persist_status_throttled(&mut self) {
        if self
            .last_status_persist
            .is_some_and(|t| t.elapsed() < Duration::from_millis(250))
        {
            return;
        }
        self.persist_status();
    }

    /// Runs the writes a hot swap deferred so the command answer leaves first.
    pub(crate) fn flush_pending_persist(&mut self) {
        if std::mem::take(&mut self.pending_recent) {
            self.record_recent();
        }
        if std::mem::take(&mut self.pending_config) {
            self.persist_config();
        }
        if std::mem::take(&mut self.pending_status) {
            self.persist_status();
        }
    }

    pub fn execute(&mut self, command: Command, restored: Option<&Config>) -> Json {
        match self.execute_inner(command, restored) {
            Ok(value) => value,
            Err(error) => {
                let mut value = Json::object();
                value.set("ok", false).set("error", error.to_string());
                value
            }
        }
    }

    pub(crate) fn execute_inner(&mut self, command: Command, restored: Option<&Config>) -> Result<Json> {
        if command.run_for > 0 {
            self.run_deadline = Some(Instant::now() + Duration::from_secs(u64::from(command.run_for)));
        }
        if command.fix_fit {
            let _ = wallpaper::set_wallpaper_fit_fill();
        }
        if matches!(
            command.verb.as_str(),
            "set-video" | "set-gif" | "set-image" | "set-web" | "set-scene"
        ) && !command.output.is_empty()
            && self.config.kind == "none"
            && self.directory.join("config.json").is_file()
        {
            if let Ok(saved) =
                fileio::read_json(&self.directory.join("config.json"), fileio::MESSAGE_LIMIT)
                    .and_then(|value| Config::parse(&value))
            {
                self.config = saved;
            }
        }
        match command.verb.as_str() {
            "assign" => {
                require(
                    !command.assignments.is_empty() && command.assignments.len() <= 8,
                    "Assignment bound",
                )?;
                let previous_poster = self.config.poster.clone();
                let outputs = self.ensure_topology_outputs();
                let (resolved_target, _) =
                    self.resolve_command_target(&outputs, &command.output, &command.identity);
                let mut next = self.config.clone();
                next.output.clear();
                next.assignments.clear();
                for assignment in command.assignments {
                    let mut validated = self.validate_assignment(assignment)?;
                    let (mon, id) =
                        self.resolve_command_target(&outputs, &validated.monitor, &validated.identity);
                    if !mon.is_empty() {
                        validated.monitor = mon;
                    }
                    if !id.is_empty() {
                        validated.identity = id;
                    }
                    merge_assignment_resolved(&mut next.assignments, validated, &outputs);
                }
                require(
                    !next.assignments.is_empty() && next.assignments.len() <= 8,
                    "Assignment bound",
                )?;
                let authoritative_behavior = next
                    .assignments
                    .iter()
                    .find(|a| {
                        !resolved_target.is_empty() && a.monitor == resolved_target
                    })
                    .or_else(|| next.assignments.first())
                    .map(|a| a.settings.behavior.clone());
                if let Some(ref auth_b) = authoritative_behavior {
                    for assignment in &mut next.assignments {
                        sync_global_behavior(&mut assignment.settings.behavior, auth_b);
                    }
                }
                if next.assignments.len() == 1 {
                    next.settings = next.assignments[0].settings.clone();
                } else if let Some(ref auth_b) = authoritative_behavior {
                    sync_global_behavior(&mut next.settings.behavior, auth_b);
                }
                self.rotations.retain(|monitor, rotation| {
                    next.assignments.iter().any(|assignment| {
                        assignment.monitor == *monitor
                            && assignment.playlist == rotation.playlist.id
                    })
                });
                let first = next
                    .assignments
                    .first()
                    .cloned()
                    .ok_or_else(|| Error::new("Assignment bound"))?;
                next.kind = media_kind_for_path(&first.path).into();
                next.path = first.path;
                next.poster = first.poster;
                next.fit = first.fit;
                if !command.monitor_mode.is_empty() {
                    next.monitor_mode = command.monitor_mode.clone();
                }
                next.active = true;
                self.clear_resource_restore();
                self.hibernated = false;
                self.hibernate_due_at = None;
                self.needs_rebuild = false;
                self.rebuild_at = None;
                self.recovery_attempts = 0;
                self.config = next;
                self.persist_config();
                self.sync_hotkeys();
                self.record_manual_auto_switch_slot();
                self.retire_previous_poster(&previous_poster);
                self.generations.media_changed();
                self.session_snapshot(true);
                self.publish_policy(true);
                if !self.try_hot_swap_media() {
                    self.start_domain()?;
                }
                self.record_recent();
                self.persist_status();
                Ok(self.snapshot(false))
            }
            "web-properties" => {
                let object = command
                    .payload
                    .as_object()
                    .ok_or_else(|| Error::new("web-properties payload must be an object"))?;
                let props: BTreeMap<String, serde_json::Value> = object
                    .iter()
                    .map(|(k, v)| (k.clone(), json_to_serde(v)))
                    .collect();
                self.web_props = props.clone();
                if let Some(web) = &self.web {
                    web.apply_user_properties(&props);
                }
                Ok(self.snapshot(false))
            }
            "scene-properties" => {
                let object = command
                    .payload
                    .as_object()
                    .ok_or_else(|| Error::new("scene-properties payload must be an object"))?;
                let props: BTreeMap<String, serde_json::Value> = object
                    .iter()
                    .map(|(k, v)| (k.clone(), json_to_serde(v)))
                    .collect();
                self.scene_props = props.clone();
                if let Some(scene) = &mut self.scene {
                    scene.apply_user_properties(props);
                }
                Ok(self.snapshot(false))
            }
            "web-directories" => {
                let object = command
                    .payload
                    .as_object()
                    .ok_or_else(|| Error::new("web-directories payload must be an object"))?;
                let dirs: BTreeMap<String, String> = object
                    .iter()
                    .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                    .collect();
                self.web_dirs = dirs.clone();
                if let Some(web) = &mut self.web {
                    web.bind_directories(&dirs);
                }
                Ok(self.snapshot(false))
            }
            "set-video" | "set-gif" | "set-image" | "set-web" | "set-scene" => {
                let outputs = self.ensure_topology_outputs();
                self.heal_current_config(&outputs);
                let monitor_mode = if !command.monitor_mode.is_empty() {
                    command.monitor_mode.as_str()
                } else {
                    self.config.monitor_mode.as_str()
                };
                let per_monitor = monitor_mode == "per-monitor";
                if !command.output.is_empty()
                    && per_monitor
                    && is_media_kind(&self.config.kind)
                {
                    let (resolved_monitor, resolved_identity) =
                        self.resolve_command_target(&outputs, &command.output, &command.identity);
                    let mut assignments = self.active_assignments(&outputs);
                    for existing in &mut assignments {
                        sync_global_behavior(
                            &mut existing.settings.behavior,
                            &command.settings.behavior,
                        );
                    }
                    let mut assignment = OutputAssignment::default();
                    assignment.monitor = if resolved_monitor.is_empty() {
                        command.output.clone()
                    } else {
                        resolved_monitor
                    };
                    assignment.identity = if resolved_identity.is_empty() {
                        command.identity.clone()
                    } else {
                        resolved_identity
                    };
                    assignment.path = command.path.clone();
                    assignment.poster = if command.verb != "set-video"
                        && command.verb != "set-web"
                        && command.verb != "set-scene"
                        && command.poster.is_empty()
                    {
                        command.path.clone()
                    } else {
                        command.poster.clone()
                    };
                    assignment.fit = command.fit.clone();
                    assignment.settings = command.settings.clone();
                    merge_assignment_resolved(&mut assignments, assignment, &outputs);
                    require(assignments.len() <= 8, "Output assignment bound")?;
                    let mut assign = Command::default();
                    assign.verb = "assign".into();
                    assign.output = command.output;
                    assign.identity = command.identity;
                    assign.assignments = assignments;
                    assign.monitor_mode = command.monitor_mode;
                    return self.execute_inner(assign, None);
                }
                let mut cmd = command;
                if !per_monitor {
                    cmd.output.clear();
                    cmd.identity.clear();
                }
                self.execute_selection(&cmd, false)?;
                Ok(self.snapshot(false))
            }
            "fit" => {
                let outputs = self.ensure_topology_outputs();
                self.heal_current_config(&outputs);
                let (resolved_monitor, _) =
                    self.resolve_command_target(&outputs, &command.output, &command.identity);
                let broadcast =
                    command.output.is_empty() || self.config.monitor_mode != "per-monitor";
                let matches_monitor = |monitor: &str| -> bool {
                    broadcast
                        || monitor == command.output
                        || (!resolved_monitor.is_empty() && monitor == resolved_monitor)
                };
                if broadcast || self.config.assignments.len() <= 1 || self.targets.len() <= 1 {
                    self.config.fit = command.fit.clone();
                }
                let mut target_id = None;
                for t in &mut self.targets {
                    if matches_monitor(&t.mapping.monitor) {
                        t.assignment.fit = command.fit.clone();
                        if !broadcast {
                            target_id = Some(t.media.identity);
                        }
                    }
                }
                for assignment in &mut self.config.assignments {
                    if matches_monitor(&assignment.monitor) {
                        assignment.fit = command.fit.clone();
                    }
                }
                self.persist_config();
                if let Some(media) = &self.media {
                    media.set_fit(target_id, &command.fit);
                }
                self.persist_status();
                Ok(self.snapshot(false))
            }
            "monitor-mode" => {
                self.config.monitor_mode = command.monitor_mode.clone();
                self.persist_config();
                if self.config.active && !self.config.path.is_empty() {
                    let all_same_media = self.targets.len() == self.topology.outputs.len().min(8)
                        && !self.targets.is_empty()
                        && self
                            .targets
                            .iter()
                            .all(|t| t.dynamic && t.assignment.path == self.config.path);
                    if matches!(self.config.monitor_mode.as_str(), "span" | "duplicate")
                        && all_same_media
                    {
                        if let Some(media) = &self.media {
                            if self.config.monitor_mode == "span" {
                                let crops = self.compute_span_crops();
                                media.set_span_crops(crops);
                            } else {
                                let cleared: Vec<_> = self
                                    .targets
                                    .iter()
                                    .filter(|t| t.dynamic)
                                    .map(|t| (t.media.identity, None))
                                    .collect();
                                media.set_span_crops(cleared);
                            }
                        } else {
                            self.start_domain()?;
                        }
                    } else {
                        self.start_domain()?;
                    }
                }
                self.persist_status();
                Ok(self.snapshot(false))
            }
            "settings" => {
                let outputs = self.ensure_topology_outputs();
                self.heal_current_config(&outputs);
                let prev_only_output = self.config.settings.behavior.only_output.clone();
                let prev_auto = {
                    let sig = auto_switch_signature(&self.config.settings.behavior);
                    (
                        sig.0.to_string(),
                        sig.1.to_string(),
                        sig.2.to_string(),
                        sig.3.to_string(),
                        sig.4.to_string(),
                        sig.5,
                        sig.6,
                    )
                };
                let (resolved_monitor, _) =
                    self.resolve_command_target(&outputs, &command.output, &command.identity);
                if !command.output.is_empty()
                    && self.config.assignments.is_empty()
                    && self.config.monitor_mode == "per-monitor"
                    && self.targets.len() > 1
                {
                    self.config.assignments = self.active_assignments(&outputs);
                }
                let broadcast =
                    command.output.is_empty() || self.config.monitor_mode != "per-monitor";
                let matches_monitor = |monitor: &str| -> bool {
                    broadcast
                        || monitor == command.output
                        || (!resolved_monitor.is_empty() && monitor == resolved_monitor)
                };
                if !self.config.assignments.is_empty() {
                    for assignment in &mut self.config.assignments {
                        if matches_monitor(&assignment.monitor) {
                            assignment.settings = command.settings.clone();
                        } else {
                            sync_global_behavior(
                                &mut assignment.settings.behavior,
                                &command.settings.behavior,
                            );
                        }
                    }
                    if broadcast || self.config.assignments.len() <= 1 || self.targets.len() <= 1
                    {
                        self.config.settings = command.settings.clone();
                    } else {
                        sync_global_behavior(
                            &mut self.config.settings.behavior,
                            &command.settings.behavior,
                        );
                    }
                } else {
                    self.config.settings = command.settings.clone();
                }
                for target in &mut self.targets {
                    if matches_monitor(&target.mapping.monitor) {
                        target.assignment.settings = command.settings.clone();
                    } else {
                        sync_global_behavior(
                            &mut target.assignment.settings.behavior,
                            &command.settings.behavior,
                        );
                    }
                    // They may pause under windows that are already there.
                    target.coalescer.discover(now_us());
                }
                let only_changed =
                    prev_only_output != self.config.settings.behavior.only_output;
                self.persist_config();
                self.sync_hotkeys();
                if only_changed
                    && (self.media.is_some() || self.web.is_some() || self.scene.is_some())
                {
                    // only_output is a domain-build filter: rebuild
                    // so the presenter set actually changes. The
                    // settings verb otherwise never rebuilds.
                    if let Err(e) = self.start_domain() {
                        return Err(e);
                    }
                    return Ok(self.snapshot(false));
                }
                if self.config.settings.behavior.auto_switch_mode == "off" {
                    self.auto_switch_slot.clear();
                    self.last_auto_switch_applied_slot.clear();
                } else {
                    let next_auto = {
                        let sig = auto_switch_signature(&self.config.settings.behavior);
                        (
                            sig.0.to_string(),
                            sig.1.to_string(),
                            sig.2.to_string(),
                            sig.3.to_string(),
                            sig.4.to_string(),
                            sig.5,
                            sig.6,
                        )
                    };
                    if next_auto != prev_auto {
                        self.service_auto_switch(AutoSwitchTrigger::UserConfigChanged);
                    }
                }
                self.power_policy();
                self.publish_policy(true);
                self.persist_status();
                Ok(self.snapshot(false))
            }
            "status" => Ok(self.snapshot(false)),
            "diagnostics" => Ok(self.snapshot(true)),
            "fix-fit" => {
                wallpaper::set_wallpaper_fit_fill()?;
                if self.config.active && self.media.is_none() {
                    self.start_domain()?;
                } else if let Some(media) = &self.media {
                    media.native_state_changed();
                }
                Ok(self.snapshot(false))
            }
            "pause" => {
                self.preloader.clear();
                self.policy.set(PAUSED, true);
                self.publish_policy(true);
                // Release the media domain instead of retaining its
                // decoder pools while paused: measured quiescent-
                // retained held WS 136 MB / VRAM 530 MB doing
                // nothing. Resume re-opens via start_domain (its
                // media.is_none() path) — a few hundred ms of decode
                // warm-up in exchange for actually being paused.
                self.stop_domain();
                self.state = "paused".into();
                Ok(self.snapshot(false))
            }
            "resume" => {
                self.invalidate_all_coverage();
                self.policy.set(PAUSED, false);
                self.clear_resource_restore();
                self.session_snapshot(true);
                if self.media.is_none()
                    && self.web.is_none()
                    && self.scene.is_none()
                    && is_media_kind(&self.config.kind)
                    && self.config.active
                    && !self
                        .policy
                        .has(SUSPENDING | SAVER | REMOTE | LOCKED | policy::DISPLAY_OFF)
                {
                    self.start_domain()?;
                } else {
                    self.publish_policy(true);
                    if let Some(media) = &self.media {
                        media.presentation_changed();
                        self.ensure_hosts_attached();
                        self.state = if self.config.kind == "image" {
                            "static-gpu"
                        } else if self.policy.eligible() {
                            "video"
                        } else {
                            "quiescent-retained"
                        }
                        .into();
                    }
                }
                Ok(self.snapshot(false))
            }
            "stop" | "restore" => {
                self.suspended_restore = false;
                self.hibernated = false;
                self.hibernate_due_at = None;
                self.clear_resource_restore();
                self.needs_rebuild = false;
                self.rebuild_at = None;
                self.config.active = false;
                self.persist_config();
                self.rotations.clear();
                self.shutdown = true;
                self.policy.set(STOPPING, true);
                self.taskbar_hud.restore();
                self.widgets.restore();
                self.stop_domain();
                self.state = "stopped".into();
                let mut value = self.snapshot(false);
                if command.verb == "restore" {
                    value.set(
                        "static_restore",
                        wallpaper::restore_managed_wallpapers("", false),
                    );
                }
                let _ = fileio::write_json(&self.directory.join("last-status.json"), &value);
                Ok(value)
            }
            "start" | "autostart" => {
                // The Run entry's resident (`--start`) and the engine's logon
                // task (`--autostart`) can both reach a runtime that is already
                // playing. A second start would tear the hosts down and rebuild
                // them (a blank blink right after logon), so a live domain
                // answers its own snapshot and keeps playing (issue #5).
                if self.media.is_some() || self.web.is_some() || self.scene.is_some() {
                    return Ok(self.snapshot(false));
                }
                self.hibernated = false;
                self.hibernate_due_at = None;
                self.boot_boost_until = Some(Instant::now() + Duration::from_secs(8));
                let candidate = match restored {
                    Some(config) => config.clone(),
                    None => {
                        let cfg_path = self.directory.join("config.json");
                        if cfg_path.is_file() {
                            Config::parse(&fileio::read_json(&cfg_path, fileio::MESSAGE_LIMIT)?)?
                        } else {
                            Config::default()
                        }
                    }
                };
                if command.verb == "autostart"
                    && !candidate.active
                    && !self.taskbar_settings.enabled
                    && !self.start_menu_settings.enabled
                    && !self.taskbar_hud_settings.enabled
                    && !self.widgets_settings.any_active()
                {
                    self.config = candidate;
                    self.state = "stopped".into();
                    self.shutdown = true;
                    return Ok(self.snapshot(false));
                }
                self.config = candidate;
                if !self.config.active || !is_media_kind(&self.config.kind) {
                    self.state = "desktop-tools".into();
                    self.attach_tray();
                    self.sync_hotkeys();
                    if self.taskbar_settings.enabled {
                        self.sync_taskbar();
                    }
                    if self.start_menu_settings.enabled {
                        self.sync_start_menu();
                    }
                    if self.taskbar_hud_settings.enabled {
                        self.sync_taskbar_hud(true);
                    }
                    if self.widgets_settings.any_active() {
                        self.sync_widgets(true);
                    }
                    self.persist_status();
                    return Ok(self.snapshot(false));
                }
                self.clear_resource_restore();
                self.needs_rebuild = false;
                self.rebuild_at = None;
                self.recovery_attempts = 0;
                let topology = inspect_topology(true);
                if self.heal_current_config(&topology.outputs) {
                    self.persist_config();
                }
                self.apply_startup_auto_switch();
                self.generations.media_changed();
                self.generations.host += 1;
                self.generations.graphics += 1;
                self.session_snapshot(true);
                self.start_domain_with_options(Some(topology), false)?;
                self.record_recent();
                self.persist_status();
                Ok(self.snapshot(false))
            }
            "taskbar-config" => {
                let next = TaskbarSettings::parse(&command.payload)?;
                let _ = fileio::write_json(&self.directory.join("taskbar.json"), &next.json());
                self.taskbar_settings = next;
                self.taskbar.apply(&self.taskbar_settings);
                self.taskbar_last_eval = Some(Instant::now());
                self.taskbar_dirty = false;
                self.taskbar_dirty_at = None;
                let tb_sig = self.taskbar.status_signature();
                self.taskbar_status_sig = tb_sig;
                self.taskbar_recheck_until = if self.taskbar_status_sig.2 == 0 {
                    Some(Instant::now() + Duration::from_secs(20))
                } else {
                    None
                };
                self.attach_tray();
                if self.taskbar_hud_settings.enabled {
                    self.sync_taskbar_hud(false);
                }
                if self.state == "starting" {
                    self.state = "desktop-tools".into();
                }
                self.persist_status_throttled();
                Ok(self.snapshot(false))
            }
            "taskbar-restore" => {
                self.taskbar_settings.enabled = false;
                let _ = fileio::write_json(
                    &self.directory.join("taskbar.json"),
                    &self.taskbar_settings.json(),
                );
                self.taskbar.restore_live();
                self.taskbar_dirty = false;
                self.taskbar_dirty_at = None;
                self.taskbar_recheck_until = None;
                self.taskbar_status_sig = self.taskbar.status_signature();
                if self.taskbar_hud_settings.enabled {
                    self.sync_taskbar_hud(false);
                }
                self.persist_status();
                Ok(self.snapshot(false))
            }
            "taskbar-hud-config" => {
                let next = TaskbarHudSettings::parse(&command.payload)?;
                let _ = fileio::write_json(&self.directory.join("taskbar-hud.json"), &next.json());
                self.taskbar_hud_settings = next;
                self.sync_taskbar_hud(true);
                self.attach_tray();
                if self.state == "starting" {
                    self.state = "desktop-tools".into();
                }
                self.persist_status_throttled();
                Ok(self.snapshot(false))
            }
            "taskbar-hud-restore" => {
                self.taskbar_hud_settings = TaskbarHudSettings {
                    enabled: false,
                    ..TaskbarHudSettings::default()
                };
                let _ = fileio::write_json(
                    &self.directory.join("taskbar-hud.json"),
                    &self.taskbar_hud_settings.json(),
                );
                self.taskbar_hud.restore();
                self.taskbar_hud_dirty = false;
                self.persist_status();
                Ok(self.snapshot(false))
            }
            "widgets-config" => {
                let next = WidgetsSettings::parse(&command.payload)?;
                let _ = fileio::write_json(&self.directory.join("widgets.json"), &next.json());
                self.widgets_settings = next;
                self.sync_widgets(true);
                self.attach_tray();
                if self.state == "starting" {
                    self.state = "desktop-tools".into();
                }
                self.persist_status_throttled();
                Ok(self.snapshot(false))
            }
            "widgets-restore" => {
                self.widgets_settings.enabled = false;
                let _ = fileio::write_json(
                    &self.directory.join("widgets.json"),
                    &self.widgets_settings.json(),
                );
                self.widgets.restore();
                self.widgets_dirty = false;
                self.persist_status();
                Ok(self.snapshot(false))
            }
            "widgets-capture" => {
                let dir = command
                    .payload
                    .str_field("dir")
                    .filter(|s| !s.trim().is_empty())
                    .map(std::path::PathBuf::from)
                    .unwrap_or_else(|| self.directory.join("widget-captures"));
                let fps = self.current_wallpaper_fps();
                let poster = self.active_poster_path();
                let report = self.widgets.capture_all_widgets(
                    &dir,
                    &mut self.telemetry,
                    fps,
                    &self.state,
                    &poster,
                )?;
                Ok(report)
            }
            "start-menu-config" => {
                let next = StartMenuSettings::parse(&command.payload)?;
                let _ = fileio::write_json(&self.directory.join("start-menu.json"), &next.json());
                self.start_menu_settings = next;
                self.start_menu.apply(&self.start_menu_settings);
                self.start_menu_last_eval = Some(Instant::now());
                self.start_menu_dirty = false;
                let sm_sig = self.start_menu.status_signature();
                self.start_menu_status_sig = sm_sig;
                self.start_menu_recheck_until = if self.start_menu_status_sig.2 == 0 {
                    Some(Instant::now() + Duration::from_secs(15))
                } else {
                    None
                };
                self.attach_tray();
                if self.state == "starting" {
                    self.state = "desktop-tools".into();
                }
                self.persist_status_throttled();
                Ok(self.snapshot(false))
            }
            "start-menu-restore" => {
                self.start_menu_settings.enabled = false;
                let _ = fileio::write_json(
                    &self.directory.join("start-menu.json"),
                    &self.start_menu_settings.json(),
                );
                self.start_menu.restore_live();
                self.start_menu_dirty = false;
                self.start_menu_recheck_until = None;
                self.start_menu_status_sig = self.start_menu.status_signature();
                self.persist_status();
                Ok(self.snapshot(false))
            }
            "hotkey" => {
                let action = HotkeyAction::from_name(&command.path)
                    .or_else(|| HotkeyAction::from_id(command.direction.max(0) as usize));
                if let Some(action) = action {
                    self.handle_hotkey_action(action);
                    Ok(self.snapshot(false))
                } else {
                    Err(Error::new(format!(
                        "unknown hotkey action (direction={}, path={})",
                        command.direction, command.path
                    )))
                }
            }
            "playlist" | "next" | "previous" => {
                self.execute_rotation(&command)?;
                Ok(self.snapshot(false))
            }
            other => Err(Error::new(format!("unknown command {other}"))),
        }
    }

    pub(crate) fn execute_selection(&mut self, command: &Command, _restore: bool) -> Result<()> {
        let previous_poster = self.config.poster.clone();
        let previous_config = self.config.clone();
        let mut candidate = Config::default();
        candidate.kind = match command.verb.as_str() {
            "set-video" => "video".into(),
            "set-gif" => "gif".into(),
            "set-web" => "web".into(),
            "set-scene" => "scene".into(),
            _ => "image".into(),
        };
        candidate.fit = command.fit.clone();
        candidate.monitor_mode = if command.monitor_mode.is_empty() {
            self.config.monitor_mode.clone()
        } else {
            command.monitor_mode.clone()
        };
        let outputs = self.ensure_topology_outputs();
        let (resolved_monitor, _) =
            self.resolve_command_target(&outputs, &command.output, &command.identity);
        candidate.output = if candidate.monitor_mode != "per-monitor" || command.output.is_empty() {
            String::new()
        } else if !resolved_monitor.is_empty() {
            resolved_monitor
        } else {
            command.output.clone()
        };
        candidate.settings = command.settings.clone();
        let absolute = paths::absolute(std::path::Path::new(&command.path))?;
        if candidate.kind == "web" {
            require(
                !absolute.to_string_lossy().starts_with(r"\\"),
                "local asset file required",
            )?;
            frame_web::resolve_web_wallpaper_input(&absolute)
                .map_err(|e| Error::new(format!("web wallpaper: {e}")))?;
            candidate.path = absolute.to_string_lossy().to_string();
            // A web wallpaper has no still that stands in for it, so the
            // static fallback leaves the desktop wallpaper as it is.
            candidate.poster = String::new();
        } else if candidate.kind == "scene" {
            require(
                !absolute.to_string_lossy().starts_with(r"\\") && absolute.exists(),
                "local asset file required",
            )?;
            crate::scene::check_shader(&absolute)?;
            candidate.path = absolute.to_string_lossy().to_string();
            candidate.poster = String::new();
        } else {
        require(
            !absolute.to_string_lossy().starts_with(r"\\") && absolute.is_file(),
            "local asset file required",
        )?;
        candidate.path = absolute.to_string_lossy().to_string();
        if candidate.kind == "video" {
            let poster_source = paths::absolute(std::path::Path::new(&command.poster))?;
            imaging::validate_image(&poster_source)?;
            // Stage into the managed dir (deduped by content): re-Applying
            // the same wallpaper reuses the existing copy instead of
            // leaving a fresh GUID orphan in Pictures on every switch.
            candidate.poster = stage_managed_poster(&poster_source)?.to_string_lossy().to_string();
        } else {
            imaging::validate_image(&absolute)?;
            candidate.poster = candidate.path.clone();
        }
        }
        let can_hot_swap = self.media.is_some()
            && self.web.is_none()
            && self.scene.is_none()
            && candidate.kind != "web"
            && candidate.kind != "scene"
            && previous_config.kind != "web"
            && previous_config.kind != "scene"
            && candidate.monitor_mode == previous_config.monitor_mode
            && candidate.output == previous_config.output
            // only_output decides which outputs get a presenter at
            // domain build; a hot swap keeps the existing targets,
            // so a change here must rebuild or the other outputs
            // stay (measured: cold only=primary still showed 3).
            && candidate.settings.behavior.only_output
                == previous_config.settings.behavior.only_output;
        if std::env::var_os("RW_DEBUG").is_some() {
            eprintln!(
                "selection: can_hot_swap={can_hot_swap} media={} mode_eq={} output_eq={} mode={} -> {}",
                self.media.is_some(),
                candidate.monitor_mode == previous_config.monitor_mode,
                candidate.output == previous_config.output,
                previous_config.monitor_mode,
                candidate.monitor_mode
            );
        }
        if can_hot_swap {
            candidate.active = true;
            self.config = candidate.clone();
            if self.try_hot_swap_media() {
                // Answer the command now; the file writes (config.json, last-status.json,
                // recent.json — ~22 ms together) happen from the idle loop.
                self.sync_hotkeys();
                self.record_manual_auto_switch_slot();
                self.retire_previous_poster(&previous_poster);
                self.pending_config = true;
                self.pending_recent = true;
                self.pending_status = true;
                return Ok(());
            }
            self.config = previous_config;
        }
        self.stop_domain();
        self.clear_resource_restore();
        self.hibernated = false;
        self.hibernate_due_at = None;
        self.needs_rebuild = false;
        self.rebuild_at = None;
        self.recovery_attempts = 0;
        self.generations.media_changed();
        self.generations.host += 1;
        self.generations.graphics += 1;
        let _ = wallpaper::restore_managed_wallpapers(
            &candidate.output,
            candidate.output.is_empty(),
        );
        candidate.active = true;
        self.config = candidate;
        self.persist_config();
        self.sync_hotkeys();
        self.record_manual_auto_switch_slot();
        self.retire_previous_poster(&previous_poster);
        self.session_snapshot(true);
        self.publish_policy(false);
        self.start_domain()?;
        self.record_recent();
        self.persist_status();
        Ok(())
    }

    pub(crate) fn retire_previous_poster(&self, previous: &str) {
        if previous.is_empty() || previous == self.config.poster || previous == self.config.path {
            return;
        }
        if self
            .config
            .assignments
            .iter()
            .any(|assignment| assignment.poster == previous)
        {
            return;
        }
        let path = std::path::Path::new(previous);
        // Managed GUID copies in either dir (app-data now, Pictures legacy)
        // are ours to reclaim once unreferenced and not the live wallpaper.
        if is_in_managed_poster_dir(path)
            && is_guid_poster_name(path)
            && !wallpaper::poster_file_in_use(previous)
        {
            let _ = std::fs::remove_file(path);
        }
        // Plus a bounded orphan sweep of both dirs: GUID copies from failed
        // or killed switches that no config/assignment references. Only
        // poster-{...} files are touched; beta-*.png fallbacks and
        // anything referenced or in use stay.
        self.sweep_orphaned_posters();
    }

    /// Delete unreferenced managed GUID posters from the current and legacy
    /// dirs. Bounded to `poster-{...}` names; never deletes a path the
    /// config, any assignment, or the live Windows wallpaper references.
    pub(crate) fn sweep_orphaned_posters(&self) {
        let mut keep: Vec<String> = vec![self.config.poster.clone(), self.config.path.clone()];
        for assignment in &self.config.assignments {
            keep.push(assignment.poster.clone());
        }
        for dir in [
            paths::poster_directory(),
            paths::legacy_poster_directory(),
        ]
        .into_iter()
        .flatten()
        {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let candidate = entry.path();
                if !candidate.is_file() || !is_guid_poster_name(&candidate) {
                    continue;
                }
                let text = candidate.to_string_lossy().to_string();
                if keep.iter().any(|held| litewall_win::strings::eq_ignore_case(held, &text)) {
                    continue;
                }
                if wallpaper::poster_file_in_use(&text) {
                    continue;
                }
                let _ = std::fs::remove_file(&candidate);
            }
        }
    }

    pub(crate) fn execute_rotation(&mut self, command: &Command) -> Result<()> {
        let outputs = self.ensure_topology_outputs();
        self.heal_current_config(&outputs);
        let (resolved_monitor, _) =
            self.resolve_command_target(&outputs, &command.output, &command.identity);
        let mut assignments = self.active_assignments(&outputs);
        require(
            !assignments.is_empty(),
            "Apply a wallpaper before starting a playlist",
        )?;
        let lists = playlists::load_playlists()?;
        for assignment in &mut assignments {
            if !command.output.is_empty()
                && command.output != assignment.monitor
                && (resolved_monitor.is_empty() || resolved_monitor != assignment.monitor)
            {
                continue;
            }
            if command.verb == "playlist" {
                let playlist = lists
                    .iter()
                    .find(|playlist| playlist.id == command.playlist)
                    .cloned()
                    .ok_or_else(|| Error::new("Choose a nonempty playlist"))?;
                require(!playlist.items.is_empty(), "Choose a nonempty playlist")?;
                self.select_playlist_item(assignment, &playlist, 0)?;
                let mut cursor = PlaylistCursor::default();
                cursor.reset(&playlist, 0, &mut self.rng);
                self.rotations.insert(
                    assignment.monitor.clone(),
                    Rotation {
                        playlist,
                        cursor,
                        due: None,
                        eligible: false,
                    },
                );
            } else {
                let direction = if command.verb == "next" { 1 } else { -1 };
                if let Some(playlist_id) = self
                    .rotations
                    .get(&assignment.monitor)
                    .map(|rotation| rotation.playlist.id.clone())
                {
                    let playlist = lists
                        .iter()
                        .find(|playlist| playlist.id == playlist_id)
                        .cloned()
                        .ok_or_else(|| {
                            Error::new("Playlist was deleted; apply another wallpaper")
                        })?;
                    let mut chosen = None;
                    {
                        let rotation = self.rotations.get_mut(&assignment.monitor).unwrap();
                        if playlist.json().dump() != rotation.playlist.json().dump() {
                            rotation.playlist = playlist.clone();
                            let mut cursor = PlaylistCursor::default();
                            cursor.reset(&playlist, assignment.playlist_index, &mut self.rng);
                            rotation.cursor = cursor;
                        }
                        if let Some(index) = rotation.cursor.move_(&playlist, direction) {
                            rotation.eligible = false;
                            rotation.due = None;
                            chosen = Some(index);
                        } else {
                            rotation.playlist.seconds = 0;
                            rotation.due = None;
                        }
                    }
                    let Some(index) = chosen else {
                        continue;
                    };
                    self.select_playlist_item(assignment, &playlist, index)?;
                } else {
                    let library = Self::library_media_entries();
                    let (next_path, next_poster) =
                        Self::cycle_library_items(&library, &assignment.path, direction)
                            .ok_or_else(|| {
                                Error::new(
                                    "No playlist or additional library wallpaper on this output",
                                )
                            })?;
                    assignment.path = next_path;
                    assignment.poster = next_poster;
                    assignment.playlist.clear();
                    assignment.playlist_index = 0;
                    *assignment = self.validate_assignment(assignment.clone())?;
                }
            }
        }
        playlists::save_playlists(&lists)?;
        let mut assign = Command::default();
        assign.verb = "assign".into();
        assign.assignments = assignments;
        self.execute_inner(assign, None)?;
        Ok(())
    }

}

impl Drop for Controller {
    fn drop(&mut self) {
        SHUTDOWN_SIGNALED.store(true, Ordering::Release);
        {
            let mut box_q = inbox().lock().unwrap();
            box_q.hwnd = 0;
            box_q.msgs.clear();
            box_q.events.clear();
        }
        self.hotkeys.unregister();
        self.taskbar_hud.restore();
        self.widgets.restore();
        self.taskbar.restore();
        self.start_menu.restore();
        self.tray.remove();
        self.policy.set(STOPPING, true);
        self.stop_domain();
        for hook in &self.hooks {
            unsafe {
                let _ = UnhookWinEvent(*hook);
            }
        }
        self.hooks.clear();
        for notification in &self.power_notifications {
            unsafe {
                let _ = UnregisterPowerSettingNotification(*notification);
            }
        }
        self.power_notifications.clear();
        if self.wts {
            unsafe {
                let _ = WTSUnRegisterSessionNotification(self.window);
            }
        }
        if !self.window.0.is_null() && unsafe { IsWindow(Some(self.window)) }.as_bool() {
            let _ = unsafe { DestroyWindow(self.window) };
        }
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if message == WM_NCCREATE {
        return LRESULT(1);
    }
    if message == WM_NCDESTROY {
        return LRESULT(0);
    }
    if message == INBOX_WAKE_MESSAGE {
        return LRESULT(0);
    }
    let taskbar_msg = inbox().lock().unwrap().taskbar_message;
    let queued = if message == taskbar_msg && taskbar_msg != 0 {
        Some(QueuedMsg::TaskbarCreated)
    } else if message == HOST_DESTROYED_MESSAGE {
        Some(QueuedMsg::HostDestroyed { host: w.0 as u64 })
    } else if message == VIDEO_READY_MESSAGE {
        Some(QueuedMsg::VideoReady { host: w.0 as u64 })
    } else if message == VIDEO_FAILED_MESSAGE {
        Some(QueuedMsg::VideoFailed { host: w.0 as u64 })
    } else if message == VIDEO_WAITING_MESSAGE {
        Some(QueuedMsg::VideoWaiting)
    } else if message == VIDEO_RETIRED_MESSAGE {
        Some(QueuedMsg::VideoRetired)
    } else if message == VISIBILITY_MESSAGE {
        Some(QueuedMsg::Visibility)
    } else if message == COVERAGE_MESSAGE || message == STARTUP_HOUSEKEEPING_MESSAGE {
        Some(QueuedMsg::Coverage)
    } else if message == TRAY_CALLBACK {
        Some(QueuedMsg::TrayCallback { lparam: l.0 })
    } else if message == WM_COMMAND {
        let id = (w.0 as u32) & 0xFFFF;
        if (TrayAction::Open as u32..=TrayAction::ToggleTaskbar as u32).contains(&id) {
            Some(QueuedMsg::TrayCommand { id })
        } else {
            None
        }
    } else if message == WM_HOTKEY_MSG {
        Some(QueuedMsg::Hotkey { id: w.0 as i32 })
    } else if message == 0x001E {
        // WM_TIMECHANGE: re-evaluate schedule slot immediately on clock/timezone changes.
        Some(QueuedMsg::ThemeChanged)
    } else if message == WM_SETTINGCHANGE {
        let is_theme = if l.0 == 0 {
            true
        } else if (l.0 as usize) > 0x10000 {
            let mut len = 0usize;
            let ptr = l.0 as *const u16;
            unsafe {
                while len < 64 && *ptr.add(len) != 0 {
                    len += 1;
                }
                let text = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len));
                text.eq_ignore_ascii_case("ImmersiveColorSet")
                    || text.eq_ignore_ascii_case("WindowsThemeElement")
            }
        } else {
            false
        };
        is_theme.then_some(QueuedMsg::ThemeChanged)
    } else if message == WM_POWERBROADCAST {
        let power = match w.0 as u32 {
            PBT_APMSUSPEND => Some(QueuedPower::Suspend),
            PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND => Some(QueuedPower::Resume),
            PBT_POWERSETTINGCHANGE if l.0 != 0 => {
                let setting = unsafe { &*(l.0 as *const POWERBROADCAST_SETTING) };
                if setting.DataLength == 4 {
                    let value = unsafe {
                        std::ptr::read_unaligned(setting.Data.as_ptr() as *const u32)
                    };
                    Some(QueuedPower::Setting {
                        guid: setting.PowerSetting,
                        value,
                    })
                } else {
                    None
                }
            }
            _ => None,
        };
        power.map(QueuedMsg::Power)
    } else if message == WM_WTSSESSION_CHANGE {
        Some(QueuedMsg::WtsSessionChange)
    } else if message == WM_DISPLAYCHANGE || message == WM_DPICHANGED {
        Some(QueuedMsg::DisplayChange)
    } else if message == WM_DEVICECHANGE {
        Some(QueuedMsg::DeviceChange {
            event_type: w.0 as u32,
        })
    } else if message == WIDGETS_EVENT_MESSAGE {
        Some(QueuedMsg::WidgetsEvent)
    } else if message == WM_QUERYENDSESSION || message == WM_ENDSESSION || message == WM_CLOSE {
        SHUTDOWN_SIGNALED.store(true, Ordering::Release);
        Some(QueuedMsg::Shutdown)
    } else {
        None
    };

    if let Some(msg) = queued {
        let mut q = inbox().lock().unwrap();
        if q.msgs.len() < 1024 {
            q.msgs.push_back(msg);
        }
        return if message == WM_POWERBROADCAST || message == WM_QUERYENDSESSION {
            LRESULT(1)
        } else {
            LRESULT(0)
        };
    }
    unsafe { DefWindowProcW(hwnd, message, w, l) }
}

unsafe extern "system" fn event_proc(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    object: i32,
    child: i32,
    _thread: u32,
    _time: u32,
) {
    if SHUTDOWN_SIGNALED.load(Ordering::Acquire) {
        return;
    }
    if hwnd.0.is_null()
        || (event >= 0x8000 && (child != 0 || (object != 0 && !(event == 0x8004 && object == -4))))
    {
        return;
    }
    let wake_hwnd = {
        let mut q = inbox().lock().unwrap();
        if q.hwnd == 0 {
            return;
        }
        if q.events.len() < 4096 {
            q.events.push_back(QueuedWinEvent {
                event,
                hwnd: hwnd.0 as isize,
                object,
                child,
            });
        }
        if q.wake_posted {
            return;
        }
        q.wake_posted = true;
        q.hwnd
    };
    let _ = unsafe { PostMessageW(Some(HWND(wake_hwnd as *mut _)), INBOX_WAKE_MESSAGE, WPARAM(0), LPARAM(0)) };
}

fn is_control_ui_window(hwnd: HWND) -> bool {
    if hwnd.0.is_null() {
        return false;
    }
    let mut class = [0u16; 64];
    let len = unsafe { GetClassNameW(hwnd, &mut class) };
    if len <= 0 {
        return false;
    }
    strings::to_utf8_lossy(&class[..len as usize]) == CONTROL_CLASS
}

impl Controller {
    pub(crate) fn coverage_event(&mut self, event: u32, hwnd: HWND, object: i32, child: i32) {
        if self.shutdown {
            return;
        }
        let own_ui_hwnd = is_control_ui_window(hwnd);
        if self.taskbar_settings.enabled
            && !(own_ui_hwnd
                && matches!(
                    event,
                    litewall_win::event_hooks::EVENT_OBJECT_LOCATIONCHANGE
                        | litewall_win::event_hooks::EVENT_OBJECT_STATECHANGE
                        | litewall_win::event_hooks::EVENT_OBJECT_REORDER
                ))
            && (matches!(
                event,
                litewall_win::event_hooks::EVENT_SYSTEM_FOREGROUND
                    | litewall_win::event_hooks::EVENT_SYSTEM_MOVESIZEEND
                    | litewall_win::event_hooks::EVENT_SYSTEM_MINIMIZESTART
                    | litewall_win::event_hooks::EVENT_SYSTEM_MINIMIZEEND
                    | litewall_win::event_hooks::EVENT_OBJECT_DESTROY
            ) || (object == 0
                && (matches!(
                    event,
                    litewall_win::event_hooks::EVENT_OBJECT_LOCATIONCHANGE
                        | litewall_win::event_hooks::EVENT_OBJECT_SHOW
                        | litewall_win::event_hooks::EVENT_OBJECT_HIDE
                        | litewall_win::event_hooks::EVENT_OBJECT_CLOAKED
                        | litewall_win::event_hooks::EVENT_OBJECT_UNCLOAKED
                ) || (self.taskbar_settings.maximized_style != "same"
                    && matches!(
                        event,
                        litewall_win::event_hooks::EVENT_OBJECT_STATECHANGE
                            | litewall_win::event_hooks::EVENT_OBJECT_REORDER
                    )))))
        {
            self.taskbar_dirty_at
                .get_or_insert_with(|| Instant::now() + Duration::from_millis(80));
        }
        if self.start_menu_settings.enabled
            && event == litewall_win::event_hooks::EVENT_SYSTEM_FOREGROUND
        {
            self.start_menu_dirty = true;
        }
        if self.taskbar_hud_settings.enabled
            && matches!(
                event,
                litewall_win::event_hooks::EVENT_SYSTEM_FOREGROUND
                    | litewall_win::event_hooks::EVENT_SYSTEM_MINIMIZEEND
                    | litewall_win::event_hooks::EVENT_OBJECT_DESTROY
                    | litewall_win::event_hooks::EVENT_OBJECT_HIDE
                    | litewall_win::event_hooks::EVENT_OBJECT_CLOAKED
            )
        {
            self.taskbar_hud_dirty = true;
        }
        if self.widgets_settings.any_active()
            && !own_ui_hwnd
            && matches!(
                event,
                litewall_win::event_hooks::EVENT_SYSTEM_FOREGROUND
                    | litewall_win::event_hooks::EVENT_SYSTEM_MINIMIZEEND
                    | litewall_win::event_hooks::EVENT_OBJECT_DESTROY
            )
        {
            self.widgets_dirty = true;
        }
        if event == litewall_win::event_hooks::EVENT_SYSTEM_FOREGROUND {
            self.visibility_dirty = true;
            self.visibility_dirty_at = None;
        } else if !own_ui_hwnd
            && object == 0
            && (hwnd == self.foreground || hwnd == unsafe { GetForegroundWindow() })
        {
            self.visibility_dirty_at
                .get_or_insert_with(|| Instant::now() + Duration::from_millis(60));
        }
        if event == litewall_win::event_hooks::EVENT_OBJECT_DESTROY
            && (hwnd == self.topology.progman
                || hwnd == self.topology.defview
                || hwnd == self.topology.host_parent
                || hwnd == self.topology.wallpaper_window
                || hwnd == self.topology.icon_owner)
        {
            self.request_rebuild("Explorer/host invalidated");
            return;
        }
        if event == litewall_win::event_hooks::EVENT_OBJECT_REORDER
            && (hwnd == self.topology.progman
                || hwnd == self.topology.host_parent
                || hwnd == self.topology.defview)
        {
            self.ensure_hosts_attached();
        }
        let mut wake = false;
        // A parked still scene rests the classifier: no window change can pause or
        // repaint the frame already on screen (see `refresh_scene_coverage_rest`).
        if !self.scene_rest.resting() {
            let global = self.global_mask();
            for index in 0..self.targets.len() {
                if !self.targets[index].dynamic {
                    continue;
                }
                if !self.targets[index].certificate.positive
                    && (global | self.targets[index].local_mask) != 0
                {
                    continue;
                }
                let host = self.targets[index].host.window();
                let action = self.targets[index].classifier.event_action(
                    event,
                    hwnd,
                    object,
                    child,
                    &self.topology,
                    host,
                );
                match action {
                    litewall_core::coverage::EventAction::Revoke => {
                        self.invalidate_target(
                            index,
                            event == litewall_win::event_hooks::EVENT_SYSTEM_MOVESIZEEND,
                        );
                        wake = true;
                    }
                    litewall_core::coverage::EventAction::Discover => {
                        self.targets[index].coalescer.discover(now_us());
                        wake = true;
                    }
                    litewall_core::coverage::EventAction::Ignore => {}
                }
            }
        }
        if wake && !self.coverage_msg_posted {
            self.coverage_msg_posted = true;
            let _ =
                unsafe { PostMessageW(Some(self.window), COVERAGE_MESSAGE, WPARAM(0), LPARAM(0)) };
        }
    }
}

fn guid_string() -> String {
    let guid = unsafe { windows::Win32::System::Com::CoCreateGuid() }.unwrap_or_default();
    format!(
        "{{{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}}",
        guid.data1,
        guid.data2,
        guid.data3,
        guid.data4[0],
        guid.data4[1],
        guid.data4[2],
        guid.data4[3],
        guid.data4[4],
        guid.data4[5],
        guid.data4[6],
        guid.data4[7]
    )
}

/// True when `path` is byte-identical to `other` (size first, then content).
/// Used to reuse an already-staged managed poster instead of minting a fresh
/// GUID copy on every Apply.
fn files_identical(path: &std::path::Path, other: &std::path::Path) -> bool {
    fileio::file_size(path).ok() == fileio::file_size(other).ok()
        && fileio::file_size(path).is_ok()
        && std::fs::read(path).ok() == std::fs::read(other).ok()
}

/// Stage `poster_source` into the managed poster dir and return its path.
/// Reuses an existing managed copy with identical bytes (the previous
/// GUID-minting copy in the set-video path left an unreferenced orphan on
/// every failed or repeated switch); otherwise copies to a fresh GUID name.
/// Used by both assignment healing and set-video staging.
fn stage_managed_poster(poster_source: &std::path::Path) -> Result<std::path::PathBuf> {
    let poster_dir = paths::poster_directory()?;
    std::fs::create_dir_all(&poster_dir)
        .map_err(|error| Error::new(format!("poster directory: {error}")))?;
    let extension = poster_source
        .extension()
        .map(|value| value.to_string_lossy().to_string())
        .unwrap_or_default();
    if let Ok(entries) = std::fs::read_dir(&poster_dir) {
        for entry in entries.flatten() {
            let candidate = entry.path();
            let name = candidate
                .file_name()
                .map(|value| value.to_string_lossy().to_string())
                .unwrap_or_default();
            if candidate.extension().map(|value| value.to_string_lossy().to_string()) == Some(extension.clone())
                && name.starts_with("poster-{")
                && files_identical(&candidate, poster_source)
            {
                return Ok(candidate);
            }
        }
    }
    let target = poster_dir.join(format!("poster-{}.{}", guid_string(), extension));
    fileio::copy_file(poster_source, &target)?;
    Ok(target)
}

/// Is `path` inside one of the managed poster dirs (current or legacy)?
fn is_in_managed_poster_dir(path: &std::path::Path) -> bool {
    let Some(parent) = path.parent() else {
        return false;
    };
    let parent_text = parent.to_string_lossy();
    for dir in [
        paths::poster_directory(),
        paths::legacy_poster_directory(),
    ]
    .into_iter()
    .flatten()
    {
        if litewall_win::strings::eq_ignore_case(&parent_text, &dir.to_string_lossy()) {
            return true;
        }
    }
    false
}

/// A managed GUID poster name (`poster-{...}.<ext>`)? The 712K leak in
/// `Pictures\RustyWallpaper` was a file of exactly this shape.
fn is_guid_poster_name(path: &std::path::Path) -> bool {
    path.file_name()
        .map(|name| {
            let name = name.to_string_lossy();
            name.len() >= 46 && name.starts_with("poster-{")
        })
        .unwrap_or(false)
}

pub(crate) fn capability_message(error: &Error) -> String {
    litewall_media::capability::describe(error)
}

/// Human reason an output is held, from its effective gate bits plus
/// the global policy as fallback. First match wins, ordered by how
/// actionable each gate is to read in the studio.
pub(crate) fn pause_reason_for(output_gates: policy::GateBits, global_gates: policy::GateBits) -> String {
    let g = if output_gates != 0 { output_gates } else { global_gates };
    if g == 0 {
        return String::new();
    }
    let named = [
        (policy::PAUSED, "paused"),
        (policy::APP_RULE, "paused by app rule"),
        (policy::FULLSCREEN, "fullscreen on this display"),
        (policy::DESKTOP_COVERED, "covered on this display"),
        (policy::FOCUSED_APP, "focused app covering this display"),
        (policy::LOCKED, "session locked"),
        (policy::DISPLAY_OFF, "display off"),
        (policy::SAVER, "screen saver"),
        (policy::SUSPENDING, "system suspending"),
        (policy::REMOTE, "remote session"),
        (policy::RESOURCE_PRESSURE, "low memory"),
        (policy::INVALID_HOST, "host unavailable"),
        (policy::STOPPING, "stopping"),
    ];
    for (bit, label) in named {
        if g & bit != 0 {
            return label.to_string();
        }
    }
    "held".to_string()
}

fn accumulate_counters(totals: &mut Json, video: &Json) {
    let Some(counters) = video.get("counters") else {
        return;
    };
    for key in [
        "frame_demand",
        "presents",
        "decoded_samples",
        "dropped_stale",
        "late_frames",
        "decode_requests",
        "loops",
    ] {
        let previous = totals.num_field(key).unwrap_or(0.0);
        let add = counters.num_field(key).unwrap_or(0.0);
        totals.set(key, previous + add);
    }
}

trait BoundsRect {
    fn bounds_rect(&self) -> windows::Win32::Foundation::RECT;
}

impl BoundsRect for OutputMapping {
    fn bounds_rect(&self) -> windows::Win32::Foundation::RECT {
        windows::Win32::Foundation::RECT {
            left: self.bounds.left,
            top: self.bounds.top,
            right: self.bounds.right,
            bottom: self.bounds.bottom,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Controller;

    #[test]
    pub(crate) fn media_asset_exists_counts_files_and_scene_or_web_folders() {
        let root = std::env::temp_dir().join(format!(
            "rw-controller-asset-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("scene")).unwrap();
        std::fs::create_dir_all(root.join("web")).unwrap();
        std::fs::create_dir_all(root.join("empty")).unwrap();
        std::fs::write(
            root.join("scene/project.json"),
            r#"{"type":"scene","file":"scene.pkg"}"#,
        )
        .unwrap();
        std::fs::write(root.join("web/index.html"), "<html></html>").unwrap();
        std::fs::write(root.join("clip.mp4"), [0u8; 4]).unwrap();
        let path = |name: &str| root.join(name).to_string_lossy().into_owned();
        // Scene and web wallpapers are folders: the boot recovery must not
        // treat them as missing just because they are not files (issue #5).
        assert!(Controller::media_asset_exists(&path("scene")));
        assert!(Controller::media_asset_exists(&path("web")));
        assert!(Controller::media_asset_exists(&path("clip.mp4")));
        assert!(!Controller::media_asset_exists(&path("empty")));
        assert!(!Controller::media_asset_exists(&path("gone.mp4")));
        assert!(!Controller::media_asset_exists(""));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    pub(crate) fn gpu_recovery_backoff_caps_at_2s() {
        assert_eq!(Controller::recovery_backoff_ms(0), 250);
        assert_eq!(Controller::recovery_backoff_ms(1), 500);
        assert_eq!(Controller::recovery_backoff_ms(2), 1000);
        assert_eq!(Controller::recovery_backoff_ms(3), 2000);
        assert_eq!(Controller::recovery_backoff_ms(10), 2000);
    }

    #[test]
    pub(crate) fn resource_pressure_reason_detection_matches_memory_and_budget() {
        assert!(Controller::is_resource_pressure_reason(
            "system low-memory state; static poster required Win32=0"
        ));
        assert!(Controller::is_resource_pressure_reason(
            "graphics budget exceeded; static poster required"
        ));
        assert!(Controller::is_resource_pressure_reason(
            "Allocation Budget exceeded"
        ));
        assert!(Controller::is_resource_pressure_reason(
            "Windows memory pressure notification"
        ));
        assert!(!Controller::is_resource_pressure_reason(
            "video could not start"
        ));
        assert!(!Controller::is_resource_pressure_reason(
            "device removed HRESULT=0x887A0005"
        ));
    }

    #[test]
    pub(crate) fn resource_retry_backoff_caps_at_30s() {
        assert_eq!(Controller::resource_retry_backoff_secs(0), 10);
        assert_eq!(Controller::resource_retry_backoff_secs(1), 15);
        assert_eq!(Controller::resource_retry_backoff_secs(2), 30);
        assert_eq!(Controller::resource_retry_backoff_secs(10), 30);
    }

    #[test]
    pub(crate) fn transient_gpu_reason_detection_is_case_insensitive() {
        assert!(Controller::is_transient_gpu_reason("gpu driver reset"));
        assert!(Controller::is_transient_gpu_reason("Swapchain Timeout"));
        assert!(Controller::is_transient_gpu_reason(
            "D3D11 device removed"
        ));
        assert!(Controller::is_transient_gpu_reason("presenter capacity"));
        assert!(!Controller::is_transient_gpu_reason("unsupported codec"));
    }

    #[test]
    pub(crate) fn auto_recovery_delay_scales_and_caps_at_30s() {
        assert_eq!(Controller::auto_recovery_delay(0).as_millis(), 250);
        assert_eq!(Controller::auto_recovery_delay(1).as_millis(), 500);
        assert_eq!(Controller::auto_recovery_delay(2).as_millis(), 1_000);
        assert_eq!(Controller::auto_recovery_delay(3).as_millis(), 2_000);
        assert_eq!(Controller::auto_recovery_delay(4).as_millis(), 5_000);
        assert_eq!(Controller::auto_recovery_delay(5).as_millis(), 10_000);
        assert_eq!(Controller::auto_recovery_delay(6).as_millis(), 30_000);
        assert_eq!(Controller::auto_recovery_delay(20).as_millis(), 30_000);
    }

    #[test]
    pub(crate) fn terminal_media_reason_only_blocks_unrecoverable_errors() {
        assert!(Controller::is_terminal_media_reason(
            "Choose an existing local media file"
        ));
        assert!(Controller::is_terminal_media_reason(
            "HDR / 10-bit video is unsupported"
        ));
        assert!(Controller::is_terminal_media_reason(
            "Unsupported decoded format change"
        ));
        assert!(!Controller::is_terminal_media_reason(
            "visible media read timeout"
        ));
        assert!(!Controller::is_terminal_media_reason(
            "targeted poster/host attachment: host: mapped host behind icons"
        ));
        assert!(!Controller::is_terminal_media_reason(
            "bounded loop seek HRESULT=3221225477"
        ));
    }

    #[test]
    pub(crate) fn auto_switch_slot_name_handles_off_theme_and_wraparound_schedules() {
        let mut behavior = litewall_core::settings::BehaviorSettings::default();
        assert_eq!(Controller::auto_switch_slot_name(&behavior, true, 12), "");

        behavior.auto_switch_mode = "theme".into();
        assert_eq!(
            Controller::auto_switch_slot_name(&behavior, true, 12),
            "light"
        );
        assert_eq!(
            Controller::auto_switch_slot_name(&behavior, false, 12),
            "dark"
        );

        behavior.auto_switch_mode = "schedule".into();
        behavior.day_hour = 7;
        behavior.night_hour = 19;
        assert_eq!(
            Controller::auto_switch_slot_name(&behavior, false, 7),
            "day"
        );
        assert_eq!(
            Controller::auto_switch_slot_name(&behavior, true, 19),
            "night"
        );
        assert_eq!(
            Controller::auto_switch_slot_name(&behavior, true, 3),
            "night"
        );

        // Wrap-around window (e.g. Day starts 20:00, Night starts 06:00)
        behavior.day_hour = 20;
        behavior.night_hour = 6;
        assert_eq!(
            Controller::auto_switch_slot_name(&behavior, false, 22),
            "day"
        );
        assert_eq!(
            Controller::auto_switch_slot_name(&behavior, true, 2),
            "day"
        );
        assert_eq!(
            Controller::auto_switch_slot_name(&behavior, true, 10),
            "night"
        );
    }

    #[test]
    pub(crate) fn hibernation_respects_keep_for_fullscreen_and_covered() {
        let mut cfg = super::Config::default();
        cfg.settings.behavior.fullscreen = "pause".into();
        cfg.settings.behavior.covered = "pause".into();
        assert!(Controller::config_fullscreen_pauses(&cfg));
        assert!(Controller::config_covered_pauses(&cfg));

        cfg.settings.behavior.fullscreen = "keep".into();
        cfg.settings.behavior.covered = "keep".into();
        assert!(!Controller::config_fullscreen_pauses(&cfg));
        assert!(!Controller::config_covered_pauses(&cfg));

        let mut a_keep = super::OutputAssignment::default();
        a_keep.settings.behavior.fullscreen = "keep".into();
        a_keep.settings.behavior.covered = "keep".into();
        let mut a_pause = super::OutputAssignment::default();
        a_pause.settings.behavior.fullscreen = "pause".into();
        a_pause.settings.behavior.covered = "pause".into();

        // Assignments override root settings: any "keep" prevents pausing/hibernating all outputs.
        cfg.settings.behavior.fullscreen = "pause".into();
        cfg.settings.behavior.covered = "pause".into();
        cfg.assignments = vec![a_keep, a_pause.clone()];
        assert!(!Controller::config_fullscreen_pauses(&cfg));
        assert!(!Controller::config_covered_pauses(&cfg));

        cfg.assignments = vec![a_pause];
        assert!(Controller::config_fullscreen_pauses(&cfg));
        assert!(Controller::config_covered_pauses(&cfg));
    }

    #[test]
    pub(crate) fn host_fallback_reason_reports_unready_output_mapping_distinctly() {
        assert_eq!(
            Controller::host_fallback_reason(true, true, "detected Explorer host structure"),
            "display output mapping is not ready yet"
        );
        assert_eq!(
            Controller::host_fallback_reason(false, false, ""),
            "desktop host structure is not ready or unsupported"
        );
        assert_eq!(
            Controller::host_fallback_reason(
                false,
                false,
                "desktop icon layer does not cover virtual screen bounds"
            ),
            "desktop icon layer does not cover virtual screen bounds"
        );
    }

    #[test]
    pub(crate) fn cycle_library_items_wraps_forward_and_backward() {
        let entries = vec![
            ("C:/wall1.mp4".into(), "C:/p1.png".into()),
            ("C:/wall2.jpg".into(), "C:/wall2.jpg".into()),
            ("C:/wall3.gif".into(), "C:/wall3.gif".into()),
        ];
        assert_eq!(
            Controller::cycle_library_items(&entries, "c:/WALL1.mp4", 1),
            Some(("C:/wall2.jpg".into(), "C:/wall2.jpg".into()))
        );
        assert_eq!(
            Controller::cycle_library_items(&entries, "C:/wall3.gif", 1),
            Some(("C:/wall1.mp4".into(), "C:/p1.png".into()))
        );
        assert_eq!(
            Controller::cycle_library_items(&entries, "C:/wall1.mp4", -1),
            Some(("C:/wall3.gif".into(), "C:/wall3.gif".into()))
        );
        assert_eq!(
            Controller::cycle_library_items(&entries, "C:/missing.mp4", 1),
            Some(("C:/wall1.mp4".into(), "C:/p1.png".into()))
        );
        assert_eq!(
            Controller::cycle_library_items(&entries, "C:/missing.mp4", -1),
            Some(("C:/wall3.gif".into(), "C:/wall3.gif".into()))
        );
        assert!(Controller::cycle_library_items(&[], "C:/a.mp4", 1).is_none());
        assert!(Controller::cycle_library_items(&entries[..1], "C:/wall1.mp4", 1).is_none());
    }

    #[test]
    pub(crate) fn collect_preload_neighbors_selects_adjacent_unique_items() {
        let items = vec![
            "C:/a.mp4".into(),
            "C:/b.jpg".into(),
            "C:/c.gif".into(),
            "C:/d.png".into(),
        ];
        let neighbors = Controller::collect_preload_neighbors(&items, "c:/b.jpg");
        assert_eq!(
            neighbors,
            vec![
                ("C:/c.gif".into(), "gif".into()),
                ("C:/a.mp4".into(), "video".into()),
            ]
        );
        // Wrap-around on 2-item list yields only 1 unique neighbor (not self).
        let two = vec!["C:/x.mp4".into(), "C:/y.png".into()];
        assert_eq!(
            Controller::collect_preload_neighbors(&two, "C:/x.mp4"),
            vec![("C:/y.png".into(), "image".into())]
        );
        assert!(Controller::collect_preload_neighbors(&two[..1], "C:/x.mp4").is_empty());
    }

    #[test]
    pub(crate) fn effective_hud_refresh_scales_under_adaptive_profile() {
        let mut settings = super::TaskbarHudSettings::default();
        settings.refresh_ms = 1000;

        let modern_profile = super::compute_adaptive_profile(
            super::HardwareTier::Modern,
            super::AdaptiveMode::Auto,
            0,
            false,
        );
        assert_eq!(
            Controller::effective_hud_settings_for(&settings, &modern_profile).refresh_ms,
            1000
        );

        let standard_profile = super::compute_adaptive_profile(
            super::HardwareTier::Standard,
            super::AdaptiveMode::Auto,
            0,
            false,
        );
        assert_eq!(
            Controller::effective_hud_settings_for(&settings, &standard_profile).refresh_ms,
            3000
        );

        let legacy_profile = super::compute_adaptive_profile(
            super::HardwareTier::Legacy,
            super::AdaptiveMode::Auto,
            0,
            false,
        );
        assert_eq!(
            Controller::effective_hud_settings_for(&settings, &legacy_profile).refresh_ms,
            5000
        );

        let quality_legacy = super::compute_adaptive_profile(
            super::HardwareTier::Legacy,
            super::AdaptiveMode::Quality,
            0,
            false,
        );
        assert_eq!(
            Controller::effective_hud_settings_for(&settings, &quality_legacy).refresh_ms,
            1000
        );
    }

    #[test]
    pub(crate) fn adaptive_directive_reflects_profile_and_boot_boost() {
        let profile = super::compute_adaptive_profile(
            super::HardwareTier::Legacy,
            super::AdaptiveMode::Auto,
            2,
            false,
        );
        let d = Controller::build_adaptive_directive(&profile, true);
        assert_eq!(d.render_scale_pct, profile.render_scale_pct);
        assert_eq!(d.max_swapchain_size, (1280, 720));
        assert_eq!(d.adaptive_fps_cap, profile.adaptive_fps_cap);
        assert!(!d.allow_crossfade);
        assert!(d.media_eco_qos);
        assert!(d.boot_boost);
    }
}
