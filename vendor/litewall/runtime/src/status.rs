//! Controller diagnostics: the `--status` snapshot builder. Split
//! out of `controller.rs` so the 6.6k-line owner compiles in parallel
//! codegen units.

use crate::controller::*;
use crate::playlists;
use litewall_core::adaptive::{
    compute_adaptive_profile, is_effectively_covered, AdaptiveGovernor, AdaptiveMode,
    AdaptiveProfile, HardwareTier,
};
use litewall_core::blocker::{playback_blocker, BlockerInput};
use litewall_core::build;
use litewall_core::config::{infer_media_kind, Command, Config, OutputAssignment};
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
    BELOW_NORMAL_PRIORITY_CLASS, HIGH_PRIORITY_CLASS, PROCESS_QUERY_LIMITED_INFORMATION,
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

impl Controller {

    pub(crate) fn snapshot(&mut self, diagnostics: bool) -> Json {
        let mut value = Json::object();
        value
            .set("product", "RustyWallpaper")
            .set("control_protocol", 3)
            .set("schema", 1)
            .set("version", build::VERSION)
            .set("build", build::metadata())
            .set("pid", f64::from(unsafe { GetCurrentProcessId() }))
            .set("state", self.state.clone())
            .set("startup", startup_trace().json())
            .set("control_qos", self.qos.json());
        let mut tray = Json::object();
        tray.set("owner", "runtime")
            .set("registered", self.tray.registered())
            .set("registrations", f64::from(self.tray.registrations()));
        value.set("tray", tray);
        value
            .set(
                "executable",
                paths::executable()
                    .map(|path| path.to_string_lossy().to_string())
                    .unwrap_or_default(),
            )
            .set(
                "data_directory",
                self.directory.to_string_lossy().to_string(),
            )
            .set("configuration", self.config.json())
            .set("topology", self.topology.json())
            .set(
                "windows_build",
                f64::from(litewall_win::session::windows_build()),
            )
            .set("ac_dc_source", f64::from(self.ac_dc))
            .set("energy_saver_active", self.energy_saver_active)
            .set("battery_saver_active", self.saver_active)
            .set("elapsed_seconds", self.started.elapsed().as_secs_f64());
        if diagnostics {
            value.set("restore_store", fileio::restore_store(&self.directory));
        }
        let mut resources = Json::object();
        resources
            .set("api", "QueryMemoryResourceNotification")
            .set("low_memory", self.memory_low_active)
            .set("kernel_low_memory", self.kernel_memory_low)
            .set(
                "memory_load_pct",
                f64::from(self.last_memory_pressure.memory_load_pct),
            )
            .set(
                "avail_phys_mb",
                (self.last_memory_pressure.avail_phys_bytes / (1024 * 1024)) as f64,
            )
            .set(
                "avail_commit_mb",
                (self.last_memory_pressure.avail_commit_bytes / (1024 * 1024)) as f64,
            )
            .set("query_ok", self.memory_query_ok)
            .set("transitions", self.memory_transitions as f64)
            .set("auto_resume_pending", self.resource_restore);
        value.set("resource_state", resources);
        let mut mask = self.policy.gates;
        let mut eligible = false;
        let mut rows = Json::array();
        let mut position_reason = String::new();
        let mut hosts = 0u32;
        for index in 0..self.targets.len() {
            let target = &self.targets[index];
            let mut gates = target.media.admission.read(true, None).effective(now_us());
            if target.hidden {
                // Scenes and web pages pause in their own sessions, not through the gates.
                gates |= DESKTOP_COVERED;
            }
            mask |= gates;
            eligible |= target.dynamic && gates == 0;
            let mut row = Json::object();
            row.set("id", target.media.identity.id as f64)
                .set("incarnation", target.media.identity.incarnation as f64)
                .set("monitor", target.mapping.monitor.clone())
                .set("adapter", target.mapping.adapter.to_string())
                .set("topology_generation", target.topology_id as f64)
                .set("host_generation", target.media.generations.host as f64)
                .set(
                    "device_generation",
                    target.media.generations.graphics as f64,
                )
                .set("dynamic", target.dynamic)
                .set("poster_verified", target.poster_verified)
                .set("gates", f64::from(gates))
                .set("coverage", target.coalescer.state.name())
                .set("policy_released", target.released)
                .set("primary", target.mapping.primary)
                .set("target", target.mapping.monitor.clone())
                .set("stable_identity", target.mapping.stable_identity.clone())
                .set(
                    "power_reduced",
                    self.conserving() && target.assignment.settings.behavior.power == "reduce",
                )
                .set(
                    "effective_rate_milli",
                    f64::from(target.assignment.settings.effective_rate(self.conserving())),
                )
                .set("assignment", target.assignment.json())
                .set("ready", target.ready)
                .set("web", target.kind == "web")
                .set("scene", target.kind == "scene")
                .set(
                    "presenting",
                    target.dynamic
                        && target.ready
                        && target.mapping.bounds.right > target.mapping.bounds.left
                        && !target.host.window().0.is_null()
                        && unsafe { IsWindowVisible(target.host.window()) }.as_bool()
                        && target.media.presentation_recent(now_us()),
                )
                .set(
                    "last_useful_present_us",
                    target.media.last_useful_present_us() as f64,
                )
                .set("presentation_blocked", target.media.presentation_blocked())
                .set("waiting_desktop", false)
                .set(
                    "width",
                    f64::from(target.mapping.bounds.right - target.mapping.bounds.left),
                )
                .set(
                    "height",
                    f64::from(target.mapping.bounds.bottom - target.mapping.bounds.top),
                )
                .set("left", f64::from(target.mapping.bounds.left))
                .set("top", f64::from(target.mapping.bounds.top))
                .set(
                    "certificate_positive",
                    target.certificate.positive && now_us() < target.certificate.expires_at,
                )
                .set("certificate_serial", target.certificate.serial as f64)
                .set(
                    "expires_at_us",
                    if target.certificate.positive {
                        Json::Number(target.certificate.expires_at as f64)
                    } else {
                        Json::Null
                    },
                )
                .set(
                    "media_lease_misses",
                    target.media.admission.snapshot().misses as f64,
                )
                .set("ack_current", target.media.admission.current_ack(None));
            hosts += u32::from(
                !target.host.window().0.is_null()
                    && unsafe { IsWindow(Some(target.host.window())) }.as_bool(),
            );
            let mut why = BlockerInput {
                gates,
                dynamic: target.dynamic,
                waiting_desktop: false,
                unresolved_display: false,
                unsupported_display: !target.mapping.supported,
                poster_verified: target.poster_verified,
                failure: String::new(),
                wallpaper_position: String::new(),
            };
            if let Some(media) = &self.media {
                why.failure = media.output_error(target.media.identity);
            }
            if why.failure.is_empty() && !target.poster_error.is_empty() {
                why.failure = target.poster_error.clone();
            }
            if !target.dynamic {
                let mut reason = String::new();
                if !wallpaper::targeted_poster_allowed(&mut reason) {
                    why.wallpaper_position = reason.clone();
                    if position_reason.is_empty() {
                        position_reason = reason;
                    }
                }
                row.set(
                    "fallback_reason",
                    if (self.global_mask() & policy::RESOURCE_PRESSURE) != 0 {
                        "low memory".to_string()
                    } else if !why.failure.is_empty() {
                        why.failure.clone()
                    } else if !target.mapping.supported {
                        "unsupported display".to_string()
                    } else if !target.poster_error.is_empty() {
                        target.poster_error.clone()
                    } else {
                        String::new()
                    },
                );
            } else {
                row.set("fallback_reason", "");
            }
            let blocker = playback_blocker(&why);
            row.set("blocker", blocker.code)
                .set("blocker_text", blocker.text);
            if !why.wallpaper_position.is_empty() {
                row.set("wallpaper_position_blocked", why.wallpaper_position);
            }
            // Per-output pause scope (frame-rust FullscreenPauseScope):
            // name the holding gate for THIS output so a covered/fullscreen
            // monitor never reads as a global freeze. Empty = presenting.
            row.set("pause_reason", pause_reason_for(gates, self.policy.gates));
            rows.push(row);
        }
        value.set("outputs", rows);
        {
            let mut why = BlockerInput {
                gates: mask,
                dynamic: eligible,
                waiting_desktop: false,
                unresolved_display: false,
                unsupported_display: false,
                poster_verified: true,
                failure: self.error.clone(),
                wallpaper_position: position_reason,
            };
            if !eligible {
                why.dynamic = false;
                if self.policy.has(policy::RESOURCE_PRESSURE) {
                    why.gates |= policy::RESOURCE_PRESSURE;
                }
            }
            let blocker = playback_blocker(&why);
            if !eligible {
                value
                    .set("blocker", blocker.code)
                    .set("blocker_text", blocker.text);
            }
        }
        let unresolved_json = {
            let mut arr = Json::array();
            for item in &self.unresolved_outputs {
                arr.push(Json::String(item.clone()));
            }
            arr
        };
        let audio_muted = self
            .media
            .as_ref()
            .map(|m| m.audio_muted_effective())
            .unwrap_or(self.config.settings.audio.muted);
        // frame-rust spectrum port: 128-element WE-shaped array, present only
        // while analysis runs (silent snapshot otherwise) so status polling
        // stays cheap when audio is off.
        let audio_spectrum_json = {
            let snap = self
                .media
                .as_ref()
                .map(|m| m.audio_spectrum())
                .unwrap_or_default();
            let mut arr = Json::array();
            for v in snap.to_we_web_128() {
                let v = if v.is_finite() { v } else { 0.0 };
                arr.push(Json::Number(f64::from(v)));
            }
            arr
        };
        let agg_cover = if self.targets.is_empty()
            || self
                .targets
                .iter()
                .any(|t| t.dynamic && t.coalescer.state == CoverageState::Visible)
        {
            "VISIBLE"
        } else if self
            .targets
            .iter()
            .any(|t| t.dynamic && t.coalescer.state == CoverageState::Partial)
        {
            "PARTIAL"
        } else if self
            .targets
            .iter()
            .all(|t| !t.dynamic || t.coalescer.state == CoverageState::Covered)
        {
            "COVERED"
        } else {
            "UNKNOWN"
        };
        value
            .set("gates", f64::from(mask))
            .set("eligible", eligible)
            .set("own_host_count", f64::from(hosts))
            .set("retiring_host_count", 0)
            .set(
                "host_backend",
                if hosts > 0 {
                    match self.topology.backend {
                        litewall_core::host::HostBackend::RaisedProgman => "raised-progman",
                        litewall_core::host::HostBackend::ClassicWorkerW => "classic-workerw",
                        litewall_core::host::HostBackend::Unsupported => "static",
                    }
                } else {
                    "static"
                },
            )
            .set("error", self.error.clone())
            .set("last_recovery_reason", self.recovery_reason.clone())
            .set("recovery_count", self.recovery_count as f64)
            .set("monitor_mode", self.config.monitor_mode.clone())
            .set("fps_cap", f64::from(self.config.settings.fps_cap))
            .set("audio_muted", audio_muted)
            .set("audio_spectrum", audio_spectrum_json)
            .set(
                "web_audio_wants",
                self.web.as_ref().is_some_and(|w| w.wants_audio()),
            )
            .set("web_audio_active", self.web_audio.is_active())
            .set("audio_volume", f64::from(self.config.settings.audio.volume))
            .set("hotkeys_registered", self.hotkeys.active_count() as f64)
            .set("hotkeys", self.hotkeys.json())
            .set("foreground_app", self.foreground_app.clone())
            .set("paused_by_app_rule", self.paused_by_app_rule)
            .set("auto_switch_active_slot", self.auto_switch_slot.clone())
            .set("shipping_single_monitor_guard", false)
            .set("guarded_multimonitor_beta", true)
            .set("output_limit", 8)
            .set("unresolved_outputs", unresolved_json)
            .set("restoring", false);
        let mut cover = Json::object();
        cover
            .set("state", agg_cover)
            .set("reason", "")
            .set("desktop_covered_bit", 512)
            .set("enabled", !self.targets.is_empty())
            .set("hooks_ok", true)
            .set(
                "dirty",
                self.targets.iter().any(|target| target.coalescer.dirty),
            )
            .set("pending_work", 0)
            .set("recurring_timer", false)
            .set("renewal_lead_us", RENEWAL_LEAD_US as f64)
            .set("provisional_age_us", CERTIFICATE_AGE_US as f64)
            .set(
                "scope",
                "aggregate counters; proof and masks are per output",
            );
        value.set("coverage", cover);
        let video = match &self.media {
            Some(media) => media.snapshot(diagnostics),
            None => self.last_video.clone(),
        };
        let decoder_count = if self.media.is_some() {
            video.num_field("producer_count").unwrap_or(1.0)
        } else {
            0.0
        };
        let mut totals = Json::object();
        for key in [
            "frame_demand",
            "presents",
            "decoded_samples",
            "dropped_stale",
            "late_frames",
            "decode_requests",
            "loops",
        ] {
            let completed = self.completed_counters.num_field(key).unwrap_or(0.0);
            let current = video
                .get("counters")
                .and_then(|counters| counters.num_field(key))
                .unwrap_or(0.0);
            totals.set(key, completed + current);
        }
        value
            .set("video", video)
            .set("decoder_count", decoder_count)
            .set("lifetime_counters", totals);
        let memory = litewall_win::process::sample_current();
        if let Some(memory) = memory {
            value
                .set(
                    "gdi_objects",
                    f64::from(memory.gdi_objects),
                )
                .set(
                    "user_objects",
                    f64::from(memory.user_objects),
                )
                .set(
                    "handle_count",
                    f64::from(memory.handle_count),
                )
                .set(
                    "process_memory",
                    litewall_win::process::process_sample_json(&memory),
                );
        } else {
            value.set("process_memory", Json::Null);
        }
        let qos_json = self.qos.json();
        if let Some(t) = qos_json.num_field("transitions") {
            value.set("qos_transitions", t);
        }
        let mut attribution = Json::object();
        if self.media.is_some() {
            if let Some(video) = value.get("video") {
                for key in [
                    "gpu_memory",
                    "retained_distinct_frames",
                    "surface_budget",
                    "producer_count",
                    "adapter_domain_count",
                    "format",
                ] {
                    if let Some(item) = video.get(key) {
                        attribution.set(key, item.clone());
                    }
                }
            }
        }
        let mut swapchain_bytes = 0u64;
        let mut display_count = 0u32;
        for target in &self.targets {
            if !target.dynamic {
                continue;
            }
            let width =
                u64::from((target.mapping.bounds.right - target.mapping.bounds.left) as u32);
            let height =
                u64::from((target.mapping.bounds.bottom - target.mapping.bounds.top) as u32);
            if width != 0 && height != 0 {
                display_count += 1;
                swapchain_bytes += width * height * 4 * 2;
            }
        }
        attribution
            .set("process_counters", "see process_memory")
            .set("swapchain_buffers", 2)
            .set("swapchain_estimate_bytes", swapchain_bytes as f64)
            .set("display_count", f64::from(display_count))
            .set(
                "notes",
                "Runtime process only; the UI is separate. Integrated-GPU decoder surfaces are system memory and can appear in private working set; discrete-GPU surfaces live in VRAM. Swapchain bytes are arithmetic.",
            );
        value.set("memory_attribution", attribution);
        value.set(
            "limitations",
            "guarded beta: detected raised Progman or classic WorkerW, at most two unambiguous SDR outputs, <=4K pixel budget each, independent saved assignments; no cross-adapter surface sharing; physical multi-monitor qualification remains a release gate",
        );
        value.set("hibernated", self.hibernated);
        value.set("hibernated_count", self.hibernated_count as f64);
        value.set("notifications_sent", f64::from(self.notifications_sent));
        value.set("taskbar", self.taskbar.status_json());
        value.set("taskbar_hud", self.taskbar_hud.status_json());
        value.set("widgets", self.widgets.status_json());
        value.set("start_menu", self.start_menu.status_json());
        let mut adaptive = Json::object();
        adaptive
            .set("tier", self.adaptive_tier.as_str())
            .set("tier_verified", self.adaptive_tier_verified)
            .set(
                "mode",
                AdaptiveMode::parse(&self.config.settings.behavior.adaptive_mode).as_str(),
            )
            .set(
                "governor_level",
                f64::from(self.adaptive_governor.level()),
            )
            .set("last_cpu_pct", f64::from(self.adaptive_governor.last_cpu_pct()))
            .set(
                "render_scale_pct",
                f64::from(self.adaptive_profile.render_scale_pct),
            )
            .set(
                "max_swapchain_width",
                f64::from(self.adaptive_profile.max_swapchain_size.0),
            )
            .set(
                "max_swapchain_height",
                f64::from(self.adaptive_profile.max_swapchain_size.1),
            )
            .set(
                "adaptive_fps_cap",
                f64::from(self.adaptive_profile.adaptive_fps_cap),
            )
            .set("allow_crossfade", self.adaptive_profile.allow_crossfade)
            .set(
                "partial_occlusion_pct",
                f64::from(self.adaptive_profile.partial_occlusion_pct),
            )
            .set(
                "hud_min_refresh_ms",
                f64::from(self.adaptive_profile.hud_min_refresh_ms),
            )
            .set("media_eco_qos", self.adaptive_profile.media_eco_qos);
        value.set("adaptive", adaptive);
        let mut cpu_hist = Json::array();
        for v in self.cpu_history.iter() {
            cpu_hist.push(Json::Number(f64::from(*v)));
        }
        value
            .set(
                "cpu_pct_one_core",
                Json::Number(f64::from(self.cpu_history.back().copied().unwrap_or(0.0))),
            )
            .set("cpu_history", cpu_hist);
        if self.state == "video" && startup_trace().presented() {
            if let Some(startup) = value.get_mut("startup") {
                if let Some(object) = startup.as_object_mut() {
                    object.insert("phase".into(), Json::String("Playing".into()));
                }
            }
        }
        value
    }

    pub fn run(&mut self, pipe: &mut PipeServer) -> Result<i32> {
        // The wait below reports thread input; a timed wake has none, so a scene frame
        // does not pay for an empty message drain.
        let mut input_pending = true;
        while !self.shutdown || pipe.writing() {
            if input_pending {
                let mut message = MSG::default();
                let mut count = 0;
                while count < 64
                    && unsafe {
                        PeekMessageW(
                            &mut message,
                            None,
                            0,
                            0,
                            windows::Win32::UI::WindowsAndMessaging::PM_REMOVE,
                        )
                    }
                    .as_bool()
                {
                    unsafe {
                        let _ = TranslateMessage(&message);
                        DispatchMessageW(&message);
                    }
                    count += 1;
                }
                self.drain_inbox();
                input_pending = false;
            }
            if self.taskbar_dirty
                || self.taskbar_dirty_at.is_some_and(|at| Instant::now() >= at)
            {
                self.taskbar_dirty_at = None;
                self.sync_taskbar();
            }
            if self.start_menu_dirty {
                self.sync_start_menu();
            }
            if self.taskbar_hud_settings.enabled && self.taskbar_settings.enabled {
                let metrics_seq = self.taskbar.live_bar_bounds().0;
                if metrics_seq != self.last_taskbar_metrics_seq {
                    self.last_taskbar_metrics_seq = metrics_seq;
                    self.taskbar_hud_dirty = true;
                }
            }
            let session_blocked = self.policy.has(SUSPENDING | LOCKED | policy::DISPLAY_OFF);
            let effective_hud = self.effective_hud_settings();
            let hud_due = self
                .taskbar_hud
                .next_deadline(&effective_hud, session_blocked)
                .is_some_and(|at| Instant::now() >= at);
            if hud_due {
                self.sync_taskbar_hud(true);
            } else if self.taskbar_hud_dirty {
                self.sync_taskbar_hud(false);
            }
            let widgets_due = self
                .widgets
                .next_deadline(&self.widgets_settings, session_blocked)
                .is_some_and(|at| Instant::now() >= at);
            if widgets_due || self.widgets_dirty {
                self.sync_widgets(false);
            }
            self.reconcile_transient();
            self.check_terminate_gates();
            if self.needs_rebuild && self.rebuild_at.is_some_and(|at| Instant::now() >= at) {
                self.qos.set(QosMode::Deadline);
                self.needs_rebuild = false;
                self.rebuild_at = None;
                if let Err(error) = self.start_domain() {
                    let reason = capability_message(&error);
                    if Self::is_resource_pressure_reason(&reason) {
                        self.enter_resource_fallback(&reason);
                    } else {
                        self.fallback_internal(&reason);
                        let _ = self.schedule_auto_recovery("Automatic rebuild recovery", &reason);
                    }
                }
            }
            if self.visibility_dirty
                || self
                    .visibility_dirty_at
                    .is_some_and(|at| Instant::now() >= at)
            {
                self.visibility_dirty = false;
                self.visibility_dirty_at = None;
                self.publish_policy(false);
            }
            if self.gate_dirty {
                self.gate_dirty = false;
                self.publish_policy(false);
            }
            self.service_coverage();
            self.service_hibernation();
            self.service_rotations();
            self.service_auto_switch(AutoSwitchTrigger::Periodic);
            self.service_update_check();
            self.service_adaptive_governor();
            self.service_web_audio();
            self.service_web_media();
            self.service_web_mouse();
            self.service_web_dirs();
            self.service_scene();
            if self
                .run_deadline
                .is_some_and(|deadline| Instant::now() >= deadline)
                && !self.shutdown
            {
                let mut stop = Command::default();
                stop.verb = "stop".into();
                let _ = self.execute_inner(stop, None);
            }
            if self.shutdown && !pipe.writing() {
                break;
            }
            let mut waits = [HANDLE::default(); 3];
            let mut wait_count = 0usize;
            waits[wait_count] = pipe.event();
            wait_count += 1;
            let shell_index = if let Some(shell) = &self.shell_process {
                let idx = wait_count;
                waits[wait_count] = shell.get();
                wait_count += 1;
                Some(idx)
            } else {
                None
            };
            let memory_char = if self.kernel_memory_low || self.memory_low_active {
                self.memory_high.as_ref()
            } else {
                self.memory_low.as_ref()
            };
            let memory_index = if self.memory_query_ok {
                if let Some(memory_char) = memory_char {
                    let idx = wait_count;
                    waits[wait_count] = memory_char.get();
                    wait_count += 1;
                    Some(idx)
                } else {
                    None
                }
            } else {
                None
            };
            let mut deadline: Option<Instant> = None;
            if let Some(run) = self.run_deadline {
                deadline = Some(deadline.map_or(run, |value| value.min(run)));
            }
            if let Some(hib_at) = self.hibernate_due_at {
                deadline = Some(deadline.map_or(hib_at, |value| value.min(hib_at)));
            }
            if let Some(pipe_deadline) = pipe.deadline() {
                deadline = Some(deadline.map_or(pipe_deadline, |value| value.min(pipe_deadline)));
            }
            if let Some(rotation) = self.rotation_deadline() {
                deadline = Some(deadline.map_or(rotation, |value| value.min(rotation)));
            }
            if let Some(auto_switch) = self.auto_switch_deadline() {
                deadline = Some(deadline.map_or(auto_switch, |value| value.min(auto_switch)));
            }
            if let Some(rebuild) = self.rebuild_at {
                deadline = Some(deadline.map_or(rebuild, |value| value.min(rebuild)));
            }
            if let Some(retry_at) = self.resource_retry_at {
                deadline = Some(deadline.map_or(retry_at, |value| value.min(retry_at)));
            }
            if let Some(soft_at) = self.soft_memory_recheck_at {
                deadline = Some(deadline.map_or(soft_at, |value| value.min(soft_at)));
            }
            if let Some(web_due) = self.web_deadline() {
                deadline = Some(deadline.map_or(web_due, |value| value.min(web_due)));
            }
            if let Some(scene_due) = self.scene_deadline() {
                deadline = Some(deadline.map_or(scene_due, |value| value.min(scene_due)));
            }
            if let Some(vis_at) = self.visibility_dirty_at {
                deadline = Some(deadline.map_or(vis_at, |value| value.min(vis_at)));
            }
            let tap_fast_ms = if self.boot_boost_until.is_some() {
                20
            } else {
                50
            };
            if self.taskbar_settings.enabled {
                let circuit_paused = self.taskbar_recreate_times.len() >= 2
                    && self.taskbar_dirty_at.is_some_and(|at| Instant::now() < at);
                if let Some(tb_at) = self.taskbar_dirty_at {
                    deadline = Some(deadline.map_or(tb_at, |value| value.min(tb_at)));
                }
                let sig = self.taskbar.status_signature();
                let tap = sig.1;
                let fills = sig.2;
                if !circuit_paused && sig != self.taskbar_status_sig {
                    self.taskbar_dirty = true;
                } else if !circuit_paused
                    && (tap == TapStatus::Pending
                        || (tap == TapStatus::Attached
                            && fills == 0
                            && self.taskbar_recheck_until.is_some_and(|d| Instant::now() < d)))
                {
                    let tap_poll = self
                        .taskbar_last_eval
                        .unwrap_or_else(Instant::now)
                        + Duration::from_millis(tap_fast_ms);
                    if Instant::now() >= tap_poll {
                        self.taskbar_dirty = true;
                    } else {
                        deadline = Some(deadline.map_or(tap_poll, |value| value.min(tap_poll)));
                    }
                } else if !circuit_paused && self.taskbar.is_fullscreen_paused() {
                    let fs_poll = self
                        .taskbar_last_eval
                        .unwrap_or_else(Instant::now)
                        + Duration::from_millis(250);
                    if Instant::now() >= fs_poll {
                        self.taskbar_dirty = true;
                    } else {
                        deadline = Some(deadline.map_or(fs_poll, |value| value.min(fs_poll)));
                    }
                }
                if self.taskbar_dirty {
                    deadline = Some(Instant::now());
                }
            }
            if self.start_menu_settings.enabled {
                let sm_poll_ms = if self.boot_boost_until.is_some() {
                    20
                } else {
                    80
                };
                let sig = self.start_menu.status_signature();
                let tap = sig.1;
                let surfaces = sig.2;
                if sig != self.start_menu_status_sig {
                    self.start_menu_dirty = true;
                } else if tap == TapStatus::Pending
                    || (tap == TapStatus::Attached
                        && surfaces == 0
                        && self.start_menu_recheck_until.is_some_and(|d| Instant::now() < d))
                {
                    let tap_poll = self
                        .start_menu_last_eval
                        .unwrap_or_else(Instant::now)
                        + Duration::from_millis(sm_poll_ms);
                    if Instant::now() >= tap_poll {
                        self.start_menu_dirty = true;
                    } else {
                        deadline = Some(deadline.map_or(tap_poll, |value| value.min(tap_poll)));
                    }
                }
                if self.start_menu_dirty {
                    deadline = Some(Instant::now());
                }
            }
            if self.taskbar_hud_settings.enabled && self.taskbar_settings.enabled {
                let metrics_seq = self.taskbar.live_bar_bounds().0;
                if metrics_seq != self.last_taskbar_metrics_seq {
                    self.last_taskbar_metrics_seq = metrics_seq;
                    self.taskbar_hud_dirty = true;
                }
                if self.taskbar_hud_dirty {
                    deadline = Some(Instant::now());
                }
            }
            let session_blocked = self.policy.has(SUSPENDING | LOCKED | policy::DISPLAY_OFF);
            let effective_hud = self.effective_hud_settings();
            if let Some(hud_due) = self
                .taskbar_hud
                .next_deadline(&effective_hud, session_blocked)
            {
                deadline = Some(deadline.map_or(hud_due, |value| value.min(hud_due)));
            }
            if let Some(wgt_due) = self
                .widgets
                .next_deadline(&self.widgets_settings, session_blocked)
            {
                deadline = Some(deadline.map_or(wgt_due, |value| value.min(wgt_due)));
            }
            if !self.scene_rest.resting() {
                for target in &self.targets {
                    if target.dynamic {
                        if target.certificate.positive {
                            let due_us = target.certificate.expires_at - RENEWAL_LEAD_US;
                            let now = now_us();
                            let due = Instant::now()
                                + Duration::from_micros(due_us.saturating_sub(now).max(0) as u64);
                            deadline = Some(deadline.map_or(due, |value| value.min(due)));
                        }
                        if target.coalescer.dirty {
                            let due = Instant::now()
                                + Duration::from_micros(
                                    target.coalescer.deadline.saturating_sub(now_us()).max(0)
                                        as u64,
                                );
                            deadline = Some(deadline.map_or(due, |value| value.min(due)));
                        }
                    }
                }
            }
            let session_due = self.session_gate.next_check_us();
            if session_due != i64::MAX {
                let due = Instant::now()
                    + Duration::from_micros(session_due.saturating_sub(now_us()).max(0) as u64);
                deadline = Some(deadline.map_or(due, |value| value.min(due)));
            }
            let resource_due = self.resource_gate.next_check_us();
            if resource_due != i64::MAX {
                let due = Instant::now()
                    + Duration::from_micros(resource_due.saturating_sub(now_us()).max(0) as u64);
                deadline = Some(deadline.map_or(due, |value| value.min(due)));
            }
            if self.governor_sampling_active() {
                let gov_due = self
                    .last_gov_sample_at
                    .map_or_else(Instant::now, |at| at + Duration::from_secs(4));
                deadline = Some(deadline.map_or(gov_due, |value| value.min(gov_due)));
            }
            let timeout = deadline
                .map(|deadline| {
                    // Rounded up: waking a fraction of a millisecond early would run the whole
                    // loop twice for every deadline.
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    let millis = remaining.as_nanos().div_ceil(1_000_000).max(1);
                    u32::try_from(millis).unwrap_or(u32::MAX)
                })
                .unwrap_or(u32::MAX);
            // Controller stays on EcoQoS when settled, boosting temporarily only during active
            // rebuilds or early boot/startup initialization until taskbar + wallpaper are live.
            let taskbar_settled = !self.taskbar_settings.enabled
                || self.taskbar_status_sig.2 > 0
                || self.taskbar_recheck_until.is_none();
            let start_menu_settled = !self.start_menu_settings.enabled
                || self.start_menu_status_sig.1 != TapStatus::Pending
                || self.start_menu_recheck_until.is_none();
            let wallpaper_settled = !self.config.active
                || !litewall_core::config::is_media_kind(&self.config.kind)
                || (!self.targets.is_empty()
                    && self
                        .targets
                        .iter()
                        .all(|t| !t.dynamic || t.ready || t.released));
            let boot_boost_active = if let Some(until) = self.boot_boost_until {
                if (taskbar_settled && start_menu_settled && wallpaper_settled)
                    || Instant::now() >= until
                {
                    self.boot_boost_until = None;
                    // The wallpaper is settled: below normal keeps it out of the way of
                    // the app in front, as frame-tools does after its first frame.
                    unsafe {
                        let _ = SetPriorityClass(GetCurrentProcess(), BELOW_NORMAL_PRIORITY_CLASS);
                    }
                    if self.taskbar_hud_settings.enabled {
                        self.taskbar_hud_dirty = true;
                    }
                    if self.widgets_settings.any_active() {
                        self.widgets_dirty = true;
                    }
                    litewall_win::process::trim_working_set();
                    self.recompute_adaptive_profile(true);
                    false
                } else {
                    true
                }
            } else {
                false
            };
            self.qos.set(if self.needs_rebuild || boot_boost_active {
                QosMode::Deadline
            } else {
                QosMode::Eco
            });
            let result = unsafe {
                MsgWaitForMultipleObjectsEx(
                    Some(&waits[..wait_count]),
                    timeout,
                    QS_ALLINPUT,
                    windows::Win32::UI::WindowsAndMessaging::MWMO_INPUTAVAILABLE,
                )
            };
            let index = result.0 as usize;
            let base = WAIT_OBJECT_0.0 as usize;
            input_pending = wait_reported_input(index, base, wait_count);
            if index == base {
                if let Some(raw) = pipe.service() {
                    let t_ipc = std::time::Instant::now();
                    let response = match Command::parse(&raw) {
                        Ok(command) => {
                            let verb = command.verb.clone();
                            let mut response = self.execute(command, None);
                            if response.bool_field("ok").is_none() {
                                response.set("ok", true);
                            }
                            if std::env::var_os("RW_DEBUG").is_some() {
                                eprintln!("ipc: {verb} handled in {}ms", t_ipc.elapsed().as_millis());
                            }
                            response
                        }
                        Err(error) => {
                            let mut response = Json::object();
                            response.set("ok", false).set("error", error.to_string());
                            response
                        }
                    };
                    pipe.respond(&litewall_core::ipc::bounded_reply(response));
                }
            } else if Some(index) == shell_index.map(|value| base + value) {
                self.shell_process = None;
                self.invalidate_all_coverage();
                self.policy.set(INVALID_HOST, true);
                self.publish_policy(false);
                self.request_rebuild("Explorer/host invalidated");
            } else if Some(index) == memory_index.map(|value| base + value) {
                self.resource_snapshot(true);
            }
            pipe.expire();
            self.flush_pending_persist();
        }
        self.stop_domain();
        self.taskbar_hud.restore();
        self.widgets.restore();
        self.taskbar.restore();
        self.start_menu.restore();
        self.state = "stopped".into();
        self.persist_status();
        Ok(0)
    }

    fn drain_inbox(&mut self) {
        let (msgs, events) = {
            let mut q = inbox().lock().unwrap();
            q.wake_posted = false;
            (
                q.msgs.drain(..).collect::<Vec<_>>(),
                q.events.drain(..).collect::<Vec<_>>(),
            )
        };
        for msg in msgs {
            self.handle_queued_msg(msg);
        }
        for ev in events {
            self.coverage_event(ev.event, HWND(ev.hwnd as *mut _), ev.object, ev.child);
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn recovery_backoff_ms(attempt: u32) -> u64 {
        (250u64 << attempt.min(3)).min(2_000)
    }

    fn display_topology_changed(&self) -> bool {
        let probe = inspect_topology(false);
        if probe.outputs.len() != self.topology.outputs.len() {
            return true;
        }
        for (a, b) in probe.outputs.iter().zip(self.topology.outputs.iter()) {
            if a.monitor != b.monitor || a.bounds != b.bounds || a.adapter != b.adapter {
                return true;
            }
        }
        false
    }

    fn handle_queued_msg(&mut self, msg: QueuedMsg) {
        match msg {
            QueuedMsg::TaskbarCreated => {
                if self.tray.registered() {
                    self.tray.recreate();
                } else {
                    self.attach_tray();
                }
                let now = Instant::now();
                self.taskbar_recreate_times.push_back(now);
                while self
                    .taskbar_recreate_times
                    .front()
                    .is_some_and(|t| now.saturating_duration_since(*t) > Duration::from_secs(45))
                {
                    self.taskbar_recreate_times.pop_front();
                }
                if self.taskbar_settings.enabled {
                    self.taskbar.reset_tap_retries();
                    self.taskbar.mark_force_reapply();
                    self.taskbar_recheck_until = Some(now + Duration::from_secs(15));
                    if self.taskbar_recreate_times.len() >= 3 {
                        if self.taskbar_settings.style != "clear" || self.taskbar_settings.floating {
                            self.taskbar_settings.style = "clear".into();
                            self.taskbar_settings.floating = false;
                            let _ = fileio::write_json(
                                &self.directory.join("taskbar.json"),
                                &self.taskbar_settings.json(),
                            );
                            self.error = "Recovered taskbar to Clear after Explorer restarts.".into();
                        } else {
                            self.taskbar_settings.enabled = false;
                            self.taskbar.restore_live();
                            self.error =
                                "Paused taskbar customization after repeated Explorer restarts."
                                    .into();
                        }
                        self.persist_status();
                        if self.taskbar_settings.enabled {
                            self.taskbar_dirty_at = Some(now + Duration::from_secs(8));
                        }
                    } else if self.taskbar_recreate_times.len() == 2 {
                        self.taskbar_dirty_at = Some(now + Duration::from_secs(3));
                    } else {
                        self.taskbar_dirty = true;
                    }
                }
                if self.start_menu_settings.enabled {
                    self.start_menu.reset_tap_retries();
                    self.start_menu.mark_force_reapply();
                    self.start_menu_recheck_until = Some(now + Duration::from_secs(15));
                    self.start_menu_dirty = true;
                }
                if self.taskbar_hud_settings.enabled {
                    self.taskbar_hud_dirty = true;
                }
                if self.widgets_settings.any_active() {
                    self.widgets_dirty = true;
                }
                self.invalidate_all_coverage();
                self.request_rebuild("Deskband/Taskbar recreated");
            }
            QueuedMsg::HostDestroyed { host } => {
                if self
                    .targets
                    .iter()
                    .any(|target| target.media.generations.host == host)
                {
                    self.request_rebuild("Explorer/host invalidated");
                }
            }
            QueuedMsg::VideoReady { host } => {
                if let Some(target) = self
                    .targets
                    .iter_mut()
                    .find(|target| target.media.generations.host == host)
                {
                    target.ready = true;
                    unsafe {
                        let _ = ShowWindow(target.host.window(), SW_SHOWNOACTIVATE);
                    }
                    self.state = if self.config.kind == "image" {
                        "static-gpu"
                    } else if self.media.is_none() && self.web.is_some() {
                        "web"
                    } else if self.policy.eligible() {
                        "video"
                    } else {
                        "quiescent-retained"
                    }
                    .into();
                    self.error.clear();
                    self.recovery_attempts = 0;
                    self.clear_resource_restore();
                    self.last_ready_at = Some(Instant::now());
                    self.recompute_adaptive_profile(true);
                    self.notify_ui();
                }
            }
            QueuedMsg::VideoFailed { host } => {
                let Some(target_idx) = self
                    .targets
                    .iter()
                    .position(|target| target.media.generations.host == host && target.dynamic)
                else {
                    return;
                };
                let Some(media) = &self.media else {
                    return;
                };
                let output = self.targets[target_idx].media.identity;
                let output_err = media.output_error(output);
                let reason = if !output_err.is_empty() {
                    output_err
                } else {
                    media.error()
                };
                let reason = if reason.is_empty() {
                    "video could not start".to_string()
                } else {
                    reason
                };
                self.targets[target_idx].dynamic = false;
                if Self::is_resource_pressure_reason(&reason) {
                    self.enter_resource_fallback(&reason);
                } else if !self.schedule_auto_recovery("Automatic GPU/decoder recovery", &reason) {
                    self.fallback_internal(&reason);
                }
            }
            QueuedMsg::VideoWaiting => {
                self.notify_ui();
            }
            QueuedMsg::VideoRetired => {}
            QueuedMsg::Visibility => {
                self.visibility_dirty = true;
            }
            QueuedMsg::Coverage => {
                self.coverage_msg_posted = false;
                self.service_coverage();
            }
            QueuedMsg::TrayCallback { lparam } => {
                let l = LPARAM(lparam);
                if litewall_win::tray::is_open_event(l) {
                    let _ = self.open_ui();
                } else if litewall_win::tray::is_menu_event(l) {
                    let muted = self
                        .media
                        .as_ref()
                        .map(|m| m.audio_muted_effective())
                        .unwrap_or(self.config.settings.audio.muted);
                    let update_ver = self
                        .available_update
                        .as_ref()
                        .map(|u| litewall_core::updates::short_version(&u.version));
                    let action = self.tray.menu_with_options(
                        self.policy.has(PAUSED),
                        muted,
                        !self.rotations.is_empty(),
                        self.hotkeys.active_count() > 0,
                        update_ver.as_deref(),
                    );
                    if action != 0 {
                        self.tray_action(action);
                    }
                } else if litewall_win::tray::is_balloon_click_event(l) {
                    self.open_update_url();
                }
            }
            QueuedMsg::TrayCommand { id } => {
                self.tray_action(id);
            }
            QueuedMsg::Hotkey { id } => {
                if let Some(action) = HotkeyAction::from_id(id.max(0) as usize) {
                    self.handle_hotkey_action(action);
                }
            }
            QueuedMsg::ThemeChanged => {
                if self.taskbar_settings.enabled {
                    self.taskbar.reset_tap_retries();
                    self.taskbar.mark_force_reapply();
                    self.taskbar_recheck_until = Some(Instant::now() + Duration::from_secs(15));
                    self.taskbar_dirty = true;
                }
                if self.start_menu_settings.enabled {
                    self.start_menu.reset_tap_retries();
                    self.start_menu.mark_force_reapply();
                    self.start_menu_recheck_until = Some(Instant::now() + Duration::from_secs(15));
                    self.start_menu_dirty = true;
                }
                if self.taskbar_hud_settings.enabled {
                    self.taskbar_hud_dirty = true;
                }
                if self.widgets_settings.any_active() {
                    self.widgets_dirty = true;
                }
                self.service_auto_switch(AutoSwitchTrigger::SystemEvent);
            }
            QueuedMsg::Power(pwr) => match pwr {
                QueuedPower::Suspend => {
                    let active = self.media.is_some() || self.web.is_some();
                    let is_media = litewall_core::config::is_media_kind(&self.config.kind);
                    self.suspended_restore |= active && self.config.active && is_media;
                    self.policy.set(SUSPENDING, true);
                    self.taskbar_hud.restore();
                    self.widgets.restore();
                    self.publish_policy(false);
                }
                QueuedPower::Resume => {
                    self.policy.set(SUSPENDING, false);
                    if self.taskbar_settings.enabled {
                        self.taskbar.mark_force_reapply();
                        self.taskbar_dirty = true;
                    }
                    if self.start_menu_settings.enabled {
                        self.start_menu.mark_force_reapply();
                        self.start_menu_dirty = true;
                    }
                    if self.taskbar_hud_settings.enabled {
                        self.taskbar_hud_dirty = true;
                    }
                    if self.widgets_settings.any_active() {
                        self.widgets.invalidate_hardware_caches();
                        self.widgets_dirty = true;
                    }
                    self.session_snapshot(true);
                    self.publish_policy(false);
                    if let Some(media) = &self.media {
                        media.presentation_changed();
                    }
                    self.ensure_hosts_attached();
                    self.service_auto_switch(AutoSwitchTrigger::SystemEvent);
                }
                QueuedPower::Setting { guid, value } => {
                    let mut display_restored = false;
                    if guid == GUID_CONSOLE_DISPLAY_STATE {
                        self.policy.set(policy::DISPLAY_OFF, value == 0);
                        display_restored = value != 0;
                        if value == 0 {
                            self.taskbar_hud.restore();
                            self.widgets.restore();
                        } else {
                            if self.taskbar_hud_settings.enabled {
                                self.taskbar_hud_dirty = true;
                            }
                            if self.widgets_settings.any_active() {
                                self.widgets_dirty = true;
                            }
                        }
                    } else if guid == GUID_POWER_SAVING_STATUS {
                        self.saver_active = value != 0;
                        self.energy_saver_active = self.saver_active;
                        if self.widgets_settings.any_active() {
                            self.widgets.invalidate_hardware_caches();
                            self.widgets_dirty = true;
                        }
                    } else if guid == GUID_ACDC_POWER_SOURCE {
                        self.ac_dc = value as u8;
                        if self.widgets_settings.any_active() {
                            self.widgets.invalidate_hardware_caches();
                            self.widgets_dirty = true;
                        }
                    }
                    self.resource_snapshot(true);
                    self.power_policy();
                    self.invalidate_all_coverage();
                    self.publish_policy(false);
                    if display_restored {
                        if let Some(media) = &self.media {
                            media.presentation_changed();
                        }
                        self.ensure_hosts_attached();
                    }
                }
            },
            QueuedMsg::WtsSessionChange => {
                self.session_snapshot(true);
                if !self.policy.has(LOCKED) {
                    self.boot_boost_until = Some(Instant::now() + Duration::from_secs(3));
                    unsafe {
                        let _ = SetPriorityClass(GetCurrentProcess(), HIGH_PRIORITY_CLASS);
                    }
                }
                self.recompute_adaptive_profile(true);
                if self.taskbar_settings.enabled {
                    self.taskbar.reset_tap_retries();
                    self.taskbar.mark_force_reapply();
                    self.taskbar_recheck_until = Some(Instant::now() + Duration::from_secs(15));
                    self.taskbar_dirty = true;
                }
                if self.start_menu_settings.enabled {
                    self.start_menu.reset_tap_retries();
                    self.start_menu.mark_force_reapply();
                    self.start_menu_recheck_until = Some(Instant::now() + Duration::from_secs(15));
                    self.start_menu_dirty = true;
                }
                self.invalidate_all_coverage();
                self.session_snapshot(true);
                if self.taskbar_hud_settings.enabled {
                    self.taskbar_hud_dirty = true;
                }
                if self.widgets_settings.any_active() {
                    self.widgets.invalidate_hardware_caches();
                    self.widgets_dirty = true;
                }
                self.publish_policy(false);
                if let Some(media) = &self.media {
                    media.presentation_changed();
                }
                self.ensure_hosts_attached();
            }
            QueuedMsg::DisplayChange => {
                if self.taskbar_settings.enabled {
                    self.taskbar.reset_tap_retries();
                    self.taskbar.mark_force_reapply();
                    self.taskbar_recheck_until = Some(Instant::now() + Duration::from_secs(15));
                    self.taskbar_dirty = true;
                }
                if self.start_menu_settings.enabled {
                    self.start_menu.reset_tap_retries();
                    self.start_menu.mark_force_reapply();
                    self.start_menu_recheck_until = Some(Instant::now() + Duration::from_secs(15));
                    self.start_menu_dirty = true;
                }
                if self.taskbar_hud_settings.enabled {
                    self.taskbar_hud_dirty = true;
                }
                if self.widgets_settings.any_active() {
                    self.widgets.invalidate_hardware_caches();
                    self.widgets_dirty = true;
                }
                self.request_rebuild("display topology changed");
            }
            QueuedMsg::DeviceChange { event_type } => {
                // Filter out non-display USB/storage device storms (0x0007 = DBT_DEVNODES_CHANGED).
                if event_type == 0x0007 && self.widgets_settings.any_active() {
                    self.widgets.invalidate_hardware_caches();
                    self.widgets_dirty = true;
                }
                if event_type == 0x0007 && self.display_topology_changed() {
                    if self.taskbar_settings.enabled {
                        self.taskbar.mark_force_reapply();
                        self.taskbar_dirty = true;
                    }
                    if self.taskbar_hud_settings.enabled {
                        self.taskbar_hud_dirty = true;
                    }
                    self.request_rebuild("display topology changed");
                }
            }
            QueuedMsg::WidgetsEvent => {
                if self.widgets_settings.any_active() {
                    self.widgets_dirty = true;
                }
            }
            QueuedMsg::UpdateCheckDone { info } => {
                self.update_check_in_flight = false;
                self.available_update = info.clone();
                if let Some(ref update) = info {
                    let mut st = litewall_win::updates::load_state();
                    if st.last_notified_version != update.version && self.tray.registered() {
                        let short = litewall_core::updates::short_version(&update.version);
                        self.tray
                            .notify_update(&short, &update.notes, &update.details);
                        st.last_notified_version = update.version.clone();
                        litewall_win::updates::save_state(&st);
                    }
                }
            }
            QueuedMsg::Shutdown => {
                self.policy.set(STOPPING, true);
                self.publish_policy(false);
                self.shutdown = true;
            }
        }
    }

    pub(crate) fn tray_action(&mut self, action: u32) {
        match action {
            x if x == TrayAction::Open as u32 => {
                let _ = self.open_ui();
            }
            x if x == TrayAction::PauseResume as u32 => {
                let mut command = Command::default();
                command.verb = if self.policy.has(PAUSED) {
                    "resume".into()
                } else {
                    "pause".into()
                };
                let _ = self.execute_inner(command, None);
                self.tray.tooltip(self.policy.has(PAUSED));
            }
            x if x == TrayAction::MuteToggle as u32 => {
                let mut next_settings = self.config.settings.clone();
                next_settings.audio.muted = !next_settings.audio.muted;
                let mut command = Command::default();
                command.verb = "settings".into();
                command.settings = next_settings;
                let _ = self.execute_inner(command, None);
            }
            x if x == TrayAction::Next as u32 || x == TrayAction::Previous as u32 => {
                let target_monitor = self.rotations.keys().next().cloned().or_else(|| {
                    self.config.active.then(|| {
                        self.targets
                            .iter()
                            .find(|t| t.dynamic && t.mapping.primary)
                            .or_else(|| self.targets.iter().find(|t| t.dynamic))
                            .map(|t| t.mapping.monitor.clone())
                            .unwrap_or_default()
                    })
                });
                if let Some(monitor) = target_monitor {
                    let mut command = Command::default();
                    command.verb = if x == TrayAction::Next as u32 {
                        "next".into()
                    } else {
                        "previous".into()
                    };
                    command.output = monitor;
                    let _ = self.execute_inner(command, None);
                }
            }
            x if x == TrayAction::Restore as u32 || x == TrayAction::Exit as u32 => {
                let mut command = Command::default();
                command.verb = "restore".into();
                let _ = self.execute_inner(command, None);
            }
            x if x == TrayAction::OpenUpdate as u32 => {
                self.open_update_url();
            }
            x if x == TrayAction::OpenWheel as u32 => {}
            x if x == TrayAction::ToggleTaskbar as u32 => {
                self.taskbar_settings.enabled = !self.taskbar_settings.enabled;
                let _ = fileio::write_json(
                    &self.directory.join("taskbar.json"),
                    &self.taskbar_settings.json(),
                );
                if self.taskbar_settings.enabled {
                    self.sync_taskbar();
                } else {
                    self.taskbar.restore_live();
                }
                if self.taskbar_hud_settings.enabled {
                    self.sync_taskbar_hud(false);
                }
                self.notify_ui();
            }
            _ => {}
        }
    }

    fn open_update_url(&self) {
        if let Some(ref info) = self.available_update {
            let _ = litewall_win::updates::open_https_url(Some(self.window), &info.url);
        }
    }

    fn service_update_check(&mut self) {
        if self.shutdown || self.update_check_in_flight {
            return;
        }
        let now = Instant::now();
        let has_override = std::env::var_os("LITEWALLPAPER_UPDATE_URL").is_some();
        let due = match self.last_update_spawn {
            None => has_override || now.duration_since(self.started) >= Duration::from_secs(6),
            Some(prev) => {
                now.duration_since(prev)
                    >= Duration::from_secs(litewall_core::updates::CHECK_INTERVAL_SECS)
            }
        };
        if !due {
            return;
        }
        self.update_check_in_flight = true;
        self.last_update_spawn = Some(now);
        std::thread::spawn(|| {
            let info = litewall_win::updates::check_for_update(false);
            if SHUTDOWN_SIGNALED.load(Ordering::Acquire) {
                return;
            }
            let wake = {
                let mut q = inbox().lock().unwrap();
                if q.hwnd == 0 {
                    return;
                }
                q.msgs.push_back(QueuedMsg::UpdateCheckDone { info });
                q.hwnd
            };
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(wake as *mut _)),
                    INBOX_WAKE_MESSAGE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        });
    }
}

/// True only when a `MsgWaitForMultipleObjectsEx` return reports thread input
/// (`WAIT_OBJECT_0 + nCount`); timed and handle wakes have no messages to pump.
fn wait_reported_input(index: usize, base: usize, wait_count: usize) -> bool {
    index == base + wait_count
}

#[cfg(test)]
mod tests {
    use super::wait_reported_input;

    #[test]
    fn only_an_input_wake_asks_for_a_message_drain() {
        assert!(wait_reported_input(3, 0, 3));
        assert!(!wait_reported_input(0, 0, 3));
        assert!(!wait_reported_input(2, 0, 3));
        assert!(!wait_reported_input(258, 0, 3));
    }
}
