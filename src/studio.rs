//! RustyWallpaper studio — the window the user opens to pick a wallpaper.
//!
//! Built on the same stack as rustyfiles' own windows (gpui-kit 1.0 + gpui-component 1.0 on
//! gelenmedya's GPUI fork), so the palette, the title bar and the controls match what
//! rustyfiles draws. It never draws the wallpaper itself: it starts
//! `rustywallpaper-engine.exe` (beside it) with `--apply`, and lists the videos in
//! `%LOCALAPPDATA%\RustyWallpaper\library`.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![recursion_limit = "4096"]

mod app_icon;
mod brand;
mod diagnostics;
mod engine;
#[allow(dead_code)]
mod fit;
mod glass;
mod hotkey;
mod i18n;
mod instance;
mod layout;
mod look_file;
mod motion;
#[allow(dead_code)]
mod social_links;
mod media_jobs;
mod palette;
mod resident;
#[allow(dead_code)]
mod state;
mod tray;
mod tray_menu;
mod ui;
mod ui_font;
mod updater;
mod we_library;

/// frame-rust single-instance guard, set once in `main()` before the GPUI
/// run; the Studio constructor's watcher waits on its activation event.
static SINGLE_INSTANCE: std::sync::OnceLock<instance::SingleInstanceGuard> =
    std::sync::OnceLock::new();

/// `--selector` at launch: open the picker right after first paint.
static SELECTOR_AT_BOOT: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

fn single_instance_guard() -> Option<&'static instance::SingleInstanceGuard> {
    SINGLE_INSTANCE.get()
}

// Studio state moved to `state` (library/settings/playlists); re-exported so the
// remaining studio code keeps its short names during the split.
use state::{engine_settings, entry_name, file_name, library_dir, load_playlists, load_settings, open_folder, poster_for, poster_path, poster_path_for, recent_paths, save_playlists, save_settings, scan_library, this_secs, PlaylistDoc, Settings};

use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant as StdInstant};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Theme, ThemeMode, TitleBar, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use fit::Fit;
use glass::{Glass, Poll};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui::ClipboardItem;
use gpui_kit::component::scroll::{Scrollbar, ScrollbarMode};
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState, SliderValue};
use palette::Palette;

const FITS: [Fit; 4] = [Fit::Fill, Fit::Fit, Fit::Stretch, Fit::Center];
/// Lighter copies ON: how long the user must stay on one wallpaper before
/// the background copy starts, so flipping through the library does not
/// launch a burst of encodes.
const LIGHTEN_SETTLE_MS: u64 = 1800;


/// A Segoe icon glyph at `size` px from the font this Windows ships (Fluent Icons on
/// Windows 11, MDL2 Assets on Windows 10; crisp at every size, no asset loading — the
/// same zero-I/O approach rustyfiles uses for its symbols).
fn glyph(code: char, size: f32, color: gpui::Hsla) -> AnyElement {
    div()
        .flex()
        .items_center()
        .justify_center()
        .font_family(crate::ui_font::icon_family())
        .text_size(px(size))
        .text_color(color)
        .child(code.to_string())
        .into_any_element()
}


/// Writes the playlist form fields (interval/shuffle/loop) into the selected playlist.
fn playlist_save_form(this: &mut Studio) {
    if let Some(idx) = this.playlist_sel {
        if let Some(pl) = this.playlists.get_mut(idx) {
            pl.seconds = this.playlist_secs;
            pl.shuffle = this.playlist_shuffle;
            pl.looped = this.playlist_looped;
            let lists = this.playlists.clone();
            save_playlists(&lists);
        }
    }
}


/// The selection marker shared by every list: a short rounded accent bar on the left edge
/// of a selected row (3 px wide, 8 px insets), over the row's quiet neutral fill — so the
/// selected state never relies on colour alone. The row must be `relative()`.
fn selection_pill(accent: gpui::Hsla) -> AnyElement {
    div()
        .absolute()
        .left(px(2.))
        .top(px(8.))
        .bottom(px(8.))
        .w(px(3.))
        .rounded(px(1.5))
        .bg(accent)
        .into_any_element()
}


/// How the window looks: rustyfiles' palette, the material behind it and, when its backdrop
/// is `glass`, the HyperGlass look numbers its settings carry.
#[derive(Clone)]
struct Look {
    palette: Palette,
    material: WindowBackgroundAppearance,
    glass: bool,
    hg: [u8; 5],
    hg_freeze: bool,
    surface: u8,
    /// The user's accent base (0xRRGGBB); drives the brand mark recolor.
    accent_base: u32,
    /// The resolved UI font family + base text size (px).
    font_family: String,
    text_px: f32,
}



/// How long the Undo button on a destructive toast stays live.
pub(crate) const UNDO_WINDOW_MS: Duration = Duration::from_millis(6000);

/// What an Undo puts back.
#[derive(Clone)]
pub(crate) enum UndoAction {
    /// The settings replaced by "Reset defaults".
    Settings(crate::state::Settings),
    /// The playlist list before a delete / clear / item removal.
    Playlists(Vec<crate::state::PlaylistDoc>),
}

/// The live Undo behind the toast of the last destructive action.
pub(crate) struct UndoToast {
    pub(crate) label: String,
    pub(crate) at: StdInstant,
    pub(crate) action: UndoAction,
}

pub(crate) struct Studio {
    look: Look,
    /// rustyfiles' `look.json` (when there is one), watched while the studio runs.
    look_watch: crate::look_file::Watch,
    settings: Settings,
    /// set by the tray's Quit: the window close is then allowed to go through
    quitting: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// focus for the wallpaper selector's key handling
    focus: FocusHandle,
    /// This window's handle, kept so a field commit can clear its own box
    /// (e.g. the pause-app entry) without needing the event's `Window`.
    win_handle: gpui::AnyWindowHandle,
    /// Window-activation observer: a blur (or the tray-hide) closes the
    /// selector and palette overlays, like Windows' own pop-ups/Esc.
    _activation_sub: Subscription,
    /// the selector overlay is up (hotkey or picker)
    selector: bool,
    /// Launcher query shown in the selector header; typing refines the grid.
    selector_query: String,
    /// Kept in the selector window state enum: the pre-selector window state
    /// (hidden/minimized/normal) is restored on close/apply — the app
    /// "stays as it is" after the shortcut. `None` = selector hidden.
    selector_prev: Option<WinState>,
    /// Selector hotkey field (Preferences, Enter commits).
    pub(crate) selector_hotkey_state: Entity<InputState>,
    _selector_hotkey_sub: Subscription,
    /// highlighted tile in the selector
    cursor: usize,
    p: Palette,
    glass: Glass,
    glass_started: bool,
    glass_shown: bool,
    videos: Vec<PathBuf>,
    selected: Option<usize>,
    fit: Fit,
    playing: Option<engine::Now>,
    note: Option<String>,
    /// The inspector tab: INSPECTOR_TAB_PLAYBACK or INSPECTOR_TAB_ADJUST
    inspector_tab: i32,
    /// Current page: PAGE_WALLPAPER or PAGE_PREFERENCES (the rest stay disabled)
    page: i32,
    /// Library search text (the sidebar search field)
    search_state: Entity<InputState>,
    _search_sub: Subscription,
    /// Library sort: 0 manual (folder order), 1 name, 2 size (largest first)
    sort_mode: i32,
    /// Library filter pill: 0 All, 1 Favorites (user stars), 2 Recent
    /// (engine `recent.json`), 3 Now playing
    filter_mode: i32,
    /// Paths seen in `recent.json` (the Recent pill's data)
    recent_paths: Vec<PathBuf>,
    /// User-starred favorites (`favorites.json`): the star toggle + the
    /// Favorites pill/filter. Studio-side only.
    pub(crate) favorites: Vec<PathBuf>,
    /// Frame-rust Filter Results drawer state: shown-only checkboxes.
    pub(crate) filter_audio_only: bool,
    pub(crate) filter_media_only: bool,
    pub(crate) filter_custom_only: bool,
    /// Tile context menu (right-click): the library index it targets +
    /// the window point it opened at. `None` = closed.
    pub(crate) ctx_menu: Option<(usize, Point<Pixels>)>,
    /// Day/night slot picker menu (Preferences): which slot is open
    /// (Some(true)=day / Some(false)=night). `None` = closed.
    pub(crate) slot_menu: Option<bool>,
    /// Header transport overflow menu (`…` on the right of the tabs row).
    pub(crate) hdr_menu: bool,
    /// Two-click arm for the context menu's Remove row (same idx).
    pub(crate) ctx_armed: Option<usize>,
    /// Drag-over import overlay (frame-rust's drop overlay): true while
    /// files hover the window. GPUI has no drag-enter event, so this is
    /// driven by `on_drag_move` on the root (any drag in flight shows it).
    pub(crate) drag_hover: bool,
    /// Displays page: monitor device name under a wallpaper drag (a tile
    /// dragged from Installed). `None` = no monitor lit.
    pub(crate) drop_target: Option<String>,
    /// Hover-animated tile preview: the library index currently hovered
    /// past the 140ms dwell (frame-rust). `None` = all static posters.
    pub(crate) hover_anim_idx: Option<usize>,
    /// Dwell arm for the hover animation (idx, armed-at, generation).
    /// Generation invalidates stale timers: only the latest move for a
    /// tile may start generation, and only one thumb job runs at a time.
    pub(crate) hover_arm: Option<(usize, StdInstant, u64)>,
    /// Monotonic counter for hover-dwell generations (see hover_arm).
    pub(crate) hover_gen: u64,
    /// A thumbnail generation job is currently running (single-flight).
    pub(crate) hover_busy: bool,
    /// Preferences page: the pause-apps text field
    pause_app_state: Entity<InputState>,
    /// Accent custom-hex field (Preferences > Appearance).
    accent_state: Entity<InputState>,
    _accent_sub: Subscription,
    _pause_app_sub: Subscription,
    /// Playlists page: all playlists from `playlists.json` (the engine's file) + selection
    playlists: Vec<PlaylistDoc>,
    playlist_sel: Option<usize>,
    /// Playlists page: interval (seconds) + shuffle + loop toggles for the edit form
    playlist_secs: u32,
    playlist_shuffle: bool,
    playlist_looped: bool,
    /// Performance page: presents at the previous poll (for the presents/s readout)
    perf_prev_presents: u64,
    perf_prev_at: std::time::Instant,
    /// Performance trend history: newest-last (fps/s, private MB) pairs,
    /// capped at 60 samples (~72 s at the 1.2 s poll). Render must never
    /// compute; the poll samples, the page just draws the last N bars.
    perf_hist: std::collections::VecDeque<(f32, f32)>,
    perf_last_fps: f32,
    /// Performance: raw stat groups collapsed behind the details
    /// toggle (normal users get the health card; detail-seekers open it).
    perf_details_open: bool,
    /// Inspector: scroll offset state for Playback/Adjust (content is taller than the panel)
    inspector_scroll: ScrollHandle,
    /// Library list + selector grid scroll state (same contract as the inspector:
    /// handle in the view, overlay scrollbar as a sibling, never a child).
    library_scroll: ScrollHandle,
    selector_scroll: ScrollHandle,
    /// Last viewport width seen by render_selector; move_cursor needs
    /// the same column count the grid is drawing with.
    selector_cols_est: f32,
    /// Page scroll panes (Preferences / Playlists editor + rotation /
    /// Performance stats + engine actions) — same contract, one handle each.
    pub(crate) preferences_scroll: ScrollHandle,
    pub(crate) playlists_scroll: ScrollHandle,
    pub(crate) rotation_scroll: ScrollHandle,
    pub(crate) performance_scroll: ScrollHandle,
    pub(crate) engine_scroll: ScrollHandle,
    /// Widgets page middle pane: scroll handle for the board / fitted
    /// preview (the old pane had none, so a native-size image pushed
    /// Delete off the bottom of the window).
    pub(crate) widget_preview_scroll: ScrollHandle,
    /// Widget editor (right pane) scroll — its OWN handle (sharing the
    /// preview pane's froze both panes; they fought over one offset).
    pub(crate) widget_editor_scroll: ScrollHandle,
    /// Desktop/Widgets page scroll panes (same contract).
    pub(crate) desktop_scroll: ScrollHandle,
    pub(crate) widgets_scroll: ScrollHandle,
    /// Desktop page tab: 0 Taskbar, 1 Live Stats (HUD), 2 Start Menu.
    pub(crate) desktop_tab: i32,
    /// Widget position fields (X / Y px of the selected instance).
    pub(crate) widget_x_state: Entity<InputState>,
    pub(crate) widget_y_state: Entity<InputState>,
    pub(crate) _widget_pos_sub: Vec<Subscription>,
    /// Rendered preview PNGs keyed by uid (selected),
    /// regenerated when the selected instance is edited.
    pub(crate) widget_previews: std::collections::HashMap<String, std::path::PathBuf>,
    /// Widgets page: file and pixel size of each catalogue preview (slug -> both), filled the
    /// first time the page is drawn.
    pub(crate) catalog_previews:
        std::collections::HashMap<&'static str, (std::path::PathBuf, Option<(u32, u32)>)>,
    /// Preview generation stamp for the selected instance (`uid` + the
    /// fields the preview reflects), so re-renders only happen on change.
    pub(crate) widget_preview_stamps: std::collections::HashMap<String, String>,
    /// Inspector sliders: speed (0.25-2.0, step 0.05) + the five Adjust values (-100..100, step 5).
    /// SliderState's `set_value` notifies, so renders here stay in sync with drags.
    speed_slider: Entity<SliderState>,
    /// Visual sliders, index-aligned with Settings::visual (brightness..sharpness).
    visual_sliders: Vec<Entity<SliderState>>,
    /// Focus handles for the liquid sliders (one per slider id, created on
    /// first use): the arrow keys move the focused one. A cache, hence the
    /// interior mutability — page builders render with `&self`.
    liquid_focus: std::cell::RefCell<std::collections::HashMap<usize, FocusHandle>>,
    /// Preferences: audio volume slider (0..100, persisted to Settings::audio_volume).
    pub(crate) volume_slider: Entity<SliderState>,
    /// Preferences > Lighter copies: CRF sliders for H.264, HEVC and AV1
    /// (each keeps its own value; the active codec's one is shown).
    pub(crate) lighten_crf_sliders: Vec<Entity<SliderState>>,
    /// Preferences: the four hotkey binding fields (Enter commits, empty clears),
    /// indexed pause/mute/next/prev.
    pub(crate) hotkey_states: Vec<Entity<InputState>>,
    _hotkey_subs: Vec<Subscription>,
    /// Preferences: auto-switch day/night path fields (Enter commits).
    pub(crate) day_path_state: Entity<InputState>,
    pub(crate) night_path_state: Entity<InputState>,
    _auto_path_subs: Vec<Subscription>,
    /// Desktop page (Taskbar/Start Menu/Radial): the engine's own settings
    /// structs, loaded from the engine's JSON files on first open; every
    /// control edits these in memory and sends the whole document.
    pub(crate) taskbar_cfg: Option<litewall_core::taskbar::TaskbarSettings>,
    pub(crate) start_menu_cfg: Option<litewall_core::start_menu::StartMenuSettings>,
    pub(crate) radial_cfg: Option<litewall_core::radial::RadialSettings>,
    /// Live Stats (HUD) tab config, same load/send shape as the others.
    pub(crate) hud_cfg: Option<litewall_core::taskbar_hud::TaskbarHudSettings>,
    /// Desktop page sliders: taskbar opacity (0..100) + corner radius (0..24),
    /// start-menu opacity (0..100) + corner radius (0..28), radial dwell /
    /// radius dip / glass opacity. Rebuilt value-wise on load.
    pub(crate) tb_opacity_slider: Entity<SliderState>,
    pub(crate) tb_radius_slider: Entity<SliderState>,
    pub(crate) sm_opacity_slider: Entity<SliderState>,
    pub(crate) sm_radius_slider: Entity<SliderState>,
    pub(crate) radial_dwell_slider: Entity<SliderState>,
    pub(crate) radial_radius_slider: Entity<SliderState>,
    pub(crate) radial_glass_slider: Entity<SliderState>,
    /// Desktop page: radial items editor fields (label/target/args for the
    /// selected item) + the selected item index.
    pub(crate) radial_label_state: Entity<InputState>,
    pub(crate) radial_target_state: Entity<InputState>,
    pub(crate) radial_args_state: Entity<InputState>,
    pub(crate) radial_sel: Option<usize>,
    _radial_field_subs: Vec<Subscription>,
    /// Widgets page: the engine's WidgetsSettings for the layout being
    /// edited (edited in memory, sent whole when that layout is live).
    pub(crate) widgets_cfg: Option<litewall_core::widgets::WidgetsSettings>,
    /// Studio-owned widget layouts: one General document plus optional
    /// per-wallpaper documents (`widget-profiles.json`). The engine's
    /// `widgets.json` stays its live document; these are the switch source.
    pub(crate) widget_profiles: WidgetProfiles,
    /// Which layout `widgets_cfg` currently edits.
    pub(crate) widget_edit: WidgetLayoutKey,
    /// Last widgets document known to match the engine's `widgets.json`
    /// (what we sent, or adopted). A differing file means an engine-side
    /// change (desktop drag) to adopt into the active layout.
    pub(crate) last_engine_doc: Option<litewall_core::widgets::WidgetsSettings>,
    /// Next adoption poll only re-baselines (set right after a wallpaper
    /// switch / apply, while the engine may still hold the old document).
    pub(crate) widget_baseline_pending: bool,
    /// Adopted (old x, old y, new x, new y) awaiting the render-time input
    /// sync; set_value needs a Window, which the poll loop does not have.
    pub(crate) widget_field_sync: Option<(i32, i32, i32, i32)>,
    /// Preferences search box; `ui::preferences_nav` has the index it reads.
    pub(crate) pref_query: Entity<InputState>,
    /// Preferences rail category being shown (index into `preferences_nav::CATS`).
    pub(crate) pref_cat: usize,
    /// Page open inside that category; `None` = the category's list of pages.
    pub(crate) pref_page: Option<usize>,
    /// Card index on `pref_page` to highlight after a search jump.
    pub(crate) pref_flash: Option<usize>,
    /// Startup-task state as last answered by the engine (`None` = unknown).
    pub(crate) startup_known: Option<bool>,
    /// Day/night edits set this; `render_preferences` drains it into
    /// an immediate engine settings send (the slot logic is
    /// engine-side, so Apply-only would leave the buttons inert).
    pub(crate) send_engine_settings_pending: bool,
    /// Page transition: the page shown before the last switch and when it
    /// switched; the entering page animates in over this window.
    pub(crate) page_anim_from: i32,
    pub(crate) page_anim_at: std::time::Instant,
    /// Toasts (bottom-right): (text, shown-at) notifications for actions
    /// that used to only set a transient note.
    pub(crate) toasts: Vec<(String, std::time::Instant)>,
    /// The last destructive action, undoable for a few seconds from its
    /// toast (deleted playlist, reset preferences, ...).
    pub(crate) undo: Option<UndoToast>,
    /// Widgets page: uid whose delete button is armed (first click arms,
    /// second confirms) — same two-click pattern as the library context
    /// menu's Remove, so a stray click never wipes a widget.
    pub(crate) widget_delete_armed: Option<String>,
    /// Widgets page: "Clear all" was clicked once and waits for the second
    /// click. A bulk wipe of every widget is never one stray click; the
    /// stamp expires so an old arm cannot fire later.
    pub(crate) widget_clear_armed: Option<std::time::Instant>,
    /// World-clock city menu open slot (editor), None = closed.
    pub(crate) widget_wx_menu: Option<usize>,
    /// World-clock city picker search field (the list filters as you type).
    pub(crate) widget_city_query: Entity<InputState>,
    /// UI font picker search field.
    pub(crate) font_query_state: Entity<InputState>,
    _query_subs: Vec<Subscription>,
    /// Segment picks in the widget editor set this (their pick closure
    /// has no `cx`); the status poll flushes it with a live `cx`.
    pub(crate) widget_send_pending: bool,
    /// Apply shimmer/pending feedback: the id of the command in flight.
    pub(crate) busy: Option<&'static str>,
    /// Lighten progress: percent while a lighter copy is encoding, `None` idle.
    pub(crate) light_pct: Option<u32>,
    /// The encode's progress counter; the ticker copies it into light_pct.
    pub(crate) light_atom: Arc<std::sync::atomic::AtomicU32>,
    /// Preferences > Lighter copies: source metadata for the size/time
    /// estimate (one ffprobe per video); asked = already probed or in flight.
    pub(crate) lighten_meta: std::cell::RefCell<
        std::collections::HashMap<PathBuf, crate::state::LightMeta>,
    >,
    pub(crate) lighten_meta_asked: std::cell::RefCell<std::collections::HashSet<PathBuf>>,
    /// Lighter copies ON: the wallpaper waiting for a quiet beat before its
    /// copy is encoded, and the instant that beat ends. Re-targeting (the
    /// user flipping through wallpapers) replaces both, so only the
    /// wallpaper the user settles on gets encoded.
    pub(crate) lighten_pending: Option<PathBuf>,
    pub(crate) lighten_due: Option<std::time::Instant>,
    /// Advanced encode controls expanded.
    pub(crate) lighten_advanced_open: bool,
    /// The confirmation shown before Lighter copies is switched on: the first
    /// turn-on explains what a copy is and what it costs before any encode runs.
    pub(crate) light_confirm: bool,
    /// Lighter copies with "Ask before making a copy" on: the wallpaper waiting for the
    /// user's yes before its automatic copy is made. None = nothing waiting.
    pub(crate) light_ask_for: Option<PathBuf>,
    /// A preset click changed the CRF values; render pushes them to the sliders.
    pub(crate) lighten_sliders_sync: bool,
    /// Preferences > Updates: a check is running off the UI thread.
    /// Displays page: a per-monitor fit changed since the last assign
    /// send; sync_monitor_assignments must send even when the monitor ->
    /// path map already matches the live assignments.
    pub(crate) monitor_fits_dirty: bool,
    /// Per-wallpaper look (fit/speed/visual) keyed by canonical path:
    /// `wallpaper-props.json`. Loaded when the selected wallpaper changes,
    /// stored on Apply, removed by Reset properties.
    pub(crate) wallpaper_props: std::collections::BTreeMap<String, crate::state::WallpaperProps>,
    /// Selection index the per-wallpaper props were last loaded for.
    pub(crate) wp_props_seen: Option<usize>,
    /// Bumped on every recorded window-frame change; a 700 ms debounce
    /// only saves when the generation still matches (one write per drag).
    pub(crate) window_bounds_gen: u64,
    /// Per-wallpaper props loaded: the speed/visual sliders need a Window
    /// to be re-pointed, so the render pass drains this flag.
    pub(crate) props_slider_sync: bool,
    pub(crate) update_checking: bool,
    /// Last update check result (None = not checked this session).
    pub(crate) update_result: Option<crate::updater::UpdateCheck>,
    /// Command palette (Ctrl+K / Ctrl+Shift+P / F1): overlay up + query + highlight.
    pub(crate) palette_open: bool,
    pub(crate) palette_query: String,
    pub(crate) palette_cursor: usize,
    /// Palette query input (rustyfiles owns an `InputState`): the text
    /// field is the source of truth; `palette_query` mirrors it for the
    /// pure filter. Kept in sync on every `InputEvent::Change`.
    pub(crate) palette_input: Entity<InputState>,
    pub(crate) _palette_input_sub: Subscription,
    /// Selector cursor glide: the accent ring glides between tiles
    /// (same `Glide` as the library list).
    // sel_glide removed: the selector ring now lives on the tiles
    // themselves (per-tile borders); no overlay glide to drive.
    /// Gliding selection capsule for the library list: index it sits on,
    /// its glide state, and the scroll offset it was last drawn against
    /// (a scroll changes the list's coordinates under it).
    pub(crate) lib_glide: Option<motion::Glide>,
    pub(crate) lib_glide_idx: Option<usize>,
    pub(crate) lib_glide_scroll: f32,
    /// The user picked a layout by hand this session (the editor no
    /// longer auto-follows the playing wallpaper's layout).
    pub(crate) widget_edit_manual: bool,
    /// Playing path seen by the last widget poll (change = re-resolve).
    pub(crate) widget_prev_playing_path: String,
    /// Widgets sliders: selected instance scale (70..180) + opacity (0..100).
    pub(crate) widget_scale_slider: Entity<SliderState>,
    pub(crate) widget_opacity_slider: Entity<SliderState>,
    /// Widgets: selected instance uid + its param text field.
    pub(crate) widget_sel: Option<String>,
    /// Widget spawn animation generations: uid -> generation counter.
    /// Bumped when a widget is created (catalog add / duplicate /
    /// starter pack) so its row/board card animates in (fade+rise)
    /// instead of popping. Entries are pruned once every live widget
    /// has its current generation (render entry keeps the map tiny).
    pub(crate) widget_births: std::collections::HashMap<String, u64>,
    pub(crate) widget_birth_gen: u64,
    /// Widgets mid-exit-animation: uid -> (birth gen, exit gen, when).
    /// A delete keeps the row/card mounted ~180 ms fading+dropping
    /// while the engine window is already gone.
    pub(crate) widget_dying: std::collections::HashMap<String, (u64, usize, StdInstant)>,
    /// Widget editor: drag of the middle preview in flight:
    /// (start desktop x, start desktop y, start mouse x, start mouse y,
    /// desktop px per preview px).
    pub(crate) widget_preview_drag: Option<(i32, i32, f32, f32, f32)>,
    /// Widget editor: last painted bounds of the preview image (for the
    /// drag scale).
    pub(crate) widget_preview_bounds:
        std::rc::Rc<std::cell::RefCell<Option<gpui::Bounds<gpui::Pixels>>>>,
    pub(crate) widget_param_state: Entity<InputState>,
    /// Widget editor "Name" field: writes the studio-only label map.
    pub(crate) widget_label_state: Entity<InputState>,
    pub(crate) widget_accent_state: Entity<InputState>,
    /// Web and scene wallpaper user-property overrides (web-props.json),
    /// keyed by canonical project folder path.
    pub(crate) web_props: std::collections::BTreeMap<
        String,
        serde_json::Map<String, serde_json::Value>,
    >,
    /// Inspector > Properties: the single inline value field and the
    /// property name it is editing.
    pub(crate) web_prop_state: Entity<InputState>,
    pub(crate) web_prop_editing: Option<String>,
    /// Web property changed via a segment pick (whose pick closure has no
    /// context); render sends it to the engine on the next frame.
    pub(crate) web_prop_send: Option<PathBuf>,
    _web_prop_sub: Subscription,
    _widget_param_sub: Subscription,
    _widget_label_sub: Subscription,
    /// Window move/resize observer; dropping the Subscription unsubscribes,
    /// so it lives on the Studio like the other field subscriptions.
    _bounds_sub: Subscription,
    _widget_accent_sub: Subscription,
}

/// Loads a desktop-tool settings struct from the engine's JSON file in the
/// shared data dir (the same file the runtime reads at startup). Missing or
/// unparsable → the engine's own default.
pub(crate) fn load_tool_json<T: Default>(
    file: &str,
    parse: impl Fn(&litewall_core::Json) -> Result<T, litewall_core::Error>,
) -> T {
    let path = state::dir().join(file);
    let Ok(text) = std::fs::read_to_string(&path) else {
        return T::default();
    };
    let Ok(json) = litewall_core::Json::parse(&text) else {
        return T::default();
    };
    parse(&json).unwrap_or_default()
}

/// Which widget layout is being edited / is live: the single General
/// layout, or the layout belonging to one wallpaper (canonical path key).
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) enum WidgetLayoutKey {
    General,
    Wallpaper(String),
}

/// All widget layouts: General plus per-wallpaper documents, keyed by
/// canonical wallpaper path (`canon_wallpaper_key`).
#[derive(Clone, Default)]
pub(crate) struct WidgetProfiles {
    pub general: litewall_core::widgets::WidgetsSettings,
    pub wallpapers: std::collections::BTreeMap<String, litewall_core::widgets::WidgetsSettings>,
    /// Studio-only display names for widget instances, keyed by uid. The
    /// engine's WidgetInstance has a fixed key set (strict parse), so the
    /// name lives here and never enters widgets.json.
    pub labels: std::collections::BTreeMap<String, String>,
}

/// Canonical key for a wallpaper path: `\\?\` stripped, backslashes,
/// lowercased, so the studio, the selector and the engine's status path
/// all key the same layout.
pub(crate) fn canon_wallpaper_key(path: &str) -> String {
    // A light copy keys as its source: both play the same wallpaper's layout.
    let p = crate::state::light_source(Path::new(path));
    let c = std::fs::canonicalize(&p).unwrap_or(p);
    let s = c.to_string_lossy();
    let s = s.strip_prefix(r"\\?\").unwrap_or(&s);
    s.replace('/', "\\").to_ascii_lowercase()
}

/// Parses a `widget-profiles.json` document (`general` + `wallpapers` map).
pub(crate) fn parse_widget_profiles(doc: &litewall_core::Json) -> WidgetProfiles {
    let mut out = WidgetProfiles::default();
    if let Some(g) = doc.get("general") {
        if let Ok(s) = litewall_core::widgets::WidgetsSettings::parse(g) {
            out.general = s;
        }
    }
    if let Some(wm) = doc.get("wallpapers").and_then(|w| w.as_object()) {
        for (k, v) in wm {
            if let Ok(s) = litewall_core::widgets::WidgetsSettings::parse(v) {
                out.wallpapers.insert(k.clone(), s);
            }
        }
    }
    if let Some(lm) = doc.get("labels").and_then(|l| l.as_object()) {
        for (k, v) in lm {
            if let Some(s) = v.as_str() {
                if !s.is_empty() {
                    out.labels.insert(k.clone(), s.to_string());
                }
            }
        }
    }
    out
}

/// Loads the studio's widget layouts; first run migrates the engine's
/// current `widgets.json` into General so nothing already placed is lost.
pub(crate) fn load_widget_profiles() -> WidgetProfiles {
    let migrate = || {
        load_tool_json(
            "widgets.json",
            litewall_core::widgets::WidgetsSettings::parse,
        )
    };
    let path = state::dir().join("widget-profiles.json");
    let Ok(text) = std::fs::read_to_string(&path) else {
        return WidgetProfiles {
            general: migrate(),
            wallpapers: Default::default(),
            labels: Default::default(),
        };
    };
    let Ok(doc) = litewall_core::Json::parse(&text) else {
        return WidgetProfiles {
            general: migrate(),
            wallpapers: Default::default(),
            labels: Default::default(),
        };
    };
    let mut out = parse_widget_profiles(&doc);
    if doc.get("general").is_none() {
        out.general = migrate();
    }
    out
}

/// Persists all layouts (the studio's source for switching).
pub(crate) fn save_widget_profiles(p: &WidgetProfiles) {
    let mut doc = litewall_core::Json::object();
    doc.set("schema", 1);
    doc.set("general", p.general.json());
    let mut wm = litewall_core::Json::object();
    for (k, v) in &p.wallpapers {
        wm.set(k.clone(), v.json());
    }
    doc.set("wallpapers", wm);
    let mut lm = litewall_core::Json::object();
    for (k, v) in &p.labels {
        lm.set(k.clone(), litewall_core::Json::String(v.clone()));
    }
    doc.set("labels", lm);
    let dir = state::dir();
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(dir.join("widget-profiles.json"), doc.dump());
}

/// Inspector drawer popup: a borderless little window on the studio window's monitor
/// (mirrors rustyfiles' select_box: click-away and focus-loss dismiss it; a picked
/// value lands in the shared cell and the studio's poll consumes it).
/// A library wallpaper dragged from its Installed tile; a monitor on the
/// Displays map accepts it (`on_drop`), and the map lights up under the
/// pointer (`drop_target`).
#[derive(Clone)]
pub(crate) struct WallpaperDrag {
    pub path: std::path::PathBuf,
    pub label: String,
}

/// What rides under the pointer while a wallpaper tile is dragged.
pub(crate) struct WallpaperGhost {
    pub(crate) label: String,
}

impl Render for WallpaperGhost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(8.))
            .py(px(5.))
            .rounded(px(6.))
            .bg(gpui_kit::hsla(0., 0., 0.12, 0.92))
            .text_xs()
            .text_color(gpui_kit::hsla(0., 0., 1., 0.95))
            .child(self.label.clone())
    }
}

impl Studio {
    fn new(look: Look, look_watch: crate::look_file::Watch, window: &mut Window, cx: &mut Context<Self>) -> Self {
        // frame-rust single-instance: a second launch signals our activation
        // event; this watcher brings the window forward instead of a second
        // Studio opening. Event handle comes from the guard stashed in main().
        if let Some(guard) = single_instance_guard() {
            // `HANDLE` is a raw pointer (not `Send`); move the integer and
            // reconstruct inside the worker — the guard owns the handle
            // for the process lifetime, so the wait is always valid.
            let event_raw = guard.activate_event().0 as isize;
            let selector_raw = guard.selector_event().0 as isize;
            // The resident signals this when Win+T fires while we are
            // already up: open the selector in this process.
            cx.spawn(async move |this, cx| {
                loop {
                    let waited = cx
                        .background_executor()
                        .spawn(async move {
                            use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
                            use windows::Win32::System::Threading::WaitForSingleObject;
                            let event = HANDLE(selector_raw as *mut std::ffi::c_void);
                            // SAFETY: `event` is owned by the process-lifetime guard in main().
                            (unsafe { WaitForSingleObject(event, u32::MAX) }) == WAIT_OBJECT_0
                        })
                        .await;
                    if !waited {
                        break;
                    }
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.open_selector(window, cx);
                    });
                }
            })
            .detach();
            cx.spawn(async move |this, cx| {
                loop {
                    let waited = cx
                        .background_executor()
                        .spawn(async move {
                            use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
                            use windows::Win32::System::Threading::WaitForSingleObject;
                            let event =
                                HANDLE(event_raw as *mut std::ffi::c_void);
                            // SAFETY: `event` is owned by the process-lifetime guard in main().
                            (unsafe { WaitForSingleObject(event, u32::MAX) }) == WAIT_OBJECT_0
                        })
                        .await;
                    if !waited {
                        break;
                    }
                    let _ = this.update_in(cx, |this, window, cx| {
                        show_window(window);
                        this.toast(crate::i18n::t("Studio already open"), cx);
                        cx.notify();
                    });
                }
            })
            .detach();
        }
        // the accent the window/tray icons wear from the first frame
        crate::app_icon::set_app_icon(look.accent_base);
        crate::app_icon::apply_to_windows(look.accent_base);
        let settings0 = load_settings();
        let speed_slider = cx.new(|_| {
            SliderState::new()
                .min(0.25)
                .max(2.0)
                .step(0.05)
                .default_value(SliderValue::Single(settings0.speed as f32))
        });
        let visual_sliders: Vec<Entity<SliderState>> = settings0
            .visual
            .iter()
            .map(|&v| {
                cx.new(|_| {
                    SliderState::new()
                        .min(-100.0)
                        .max(100.0)
                        .step(5.0)
                        .default_value(SliderValue::Single(v as f32))
                })
            })
            .collect::<Vec<_>>();
        // Preferences: audio volume slider.
        let volume_slider = cx.new(|_| {
            SliderState::new()
                .min(0.0)
                .max(100.0)
                .step(1.0)
                .default_value(SliderValue::Single(settings0.audio_volume as f32))
        });
        // Preferences > Lighter copies: one CRF slider per codec (H.264,
        // HEVC, AV1), so switching codec keeps the tuned value behind it.
        let lighten_crf_sliders: Vec<Entity<SliderState>> = [
            (14.0_f32, 32.0_f32, settings0.lighten_crf_h264),
            (16.0, 36.0, settings0.lighten_crf_hevc),
            (20.0, 50.0, settings0.lighten_crf_av1),
        ]
        .iter()
        .map(|&(lo, hi, crf)| {
            cx.new(|_| {
                SliderState::new()
                    .min(lo)
                    .max(hi)
                    .step(1.0)
                    .default_value(SliderValue::Single(crf as f32))
            })
        })
        .collect();
        // Preferences: hotkey binding fields (pause/mute/next/prev).
        let hotkey_values = [
            settings0.hotkey_pause.clone(),
            settings0.hotkey_mute.clone(),
            settings0.hotkey_next.clone(),
            settings0.hotkey_prev.clone(),
        ];
        let hotkey_states: Vec<Entity<InputState>> = hotkey_values
            .iter()
            .map(|v| {
                cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder(crate::i18n::t("e.g. Ctrl+Alt+M"))
                        .default_value(v.clone())
                })
            })
            .collect();
        let mut hotkey_subs: Vec<Subscription> = Vec::new();
        for st in hotkey_states.iter() {
            hotkey_subs.push(cx.subscribe(st, |this, input, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    this.commit_state(&input, cx);
                }
            }));
        }
        // Preferences: auto-switch day/night paths.
        let day_path_state = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(crate::i18n::t("Day wallpaper path"))
                .default_value(settings0.day_path.clone())
        });
        let night_path_state = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(crate::i18n::t("Night wallpaper path"))
                .default_value(settings0.night_path.clone())
        });
        let mut auto_path_subs: Vec<Subscription> = Vec::new();
        for state_ent in [&day_path_state, &night_path_state] {
            auto_path_subs.push(cx.subscribe(state_ent, |this, input, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    this.commit_state(&input, cx);
                }
            }));
        }
        // Desktop tools: load the engine's own JSON docs (same files the
        // runtime reads at startup) so the page opens on what's live.
        let taskbar_cfg: litewall_core::taskbar::TaskbarSettings =
            load_tool_json("taskbar.json", litewall_core::taskbar::TaskbarSettings::parse);
        let start_menu_cfg: litewall_core::start_menu::StartMenuSettings =
            load_tool_json("start-menu.json", litewall_core::start_menu::StartMenuSettings::parse);
        let radial_cfg: litewall_core::radial::RadialSettings = load_tool_json(
            "radial-wheel.json",
            litewall_core::radial::RadialSettings::parse,
        );
        let widget_profiles = load_widget_profiles();
        let widgets_cfg = widget_profiles.general.clone();
        let hud_cfg: litewall_core::taskbar_hud::TaskbarHudSettings =
            load_tool_json("taskbar-hud.json", litewall_core::taskbar_hud::TaskbarHudSettings::parse);
        let tb_opacity_slider = cx.new(|_| {
            SliderState::new()
                .min(0.0)
                .max(100.0)
                .step(1.0)
                .default_value(SliderValue::Single(taskbar_cfg.opacity as f32))
        });
        let tb_radius_slider = cx.new(|_| {
            SliderState::new()
                .min(0.0)
                .max(24.0)
                .step(1.0)
                .default_value(SliderValue::Single(taskbar_cfg.corner_radius as f32))
        });
        let sm_opacity_slider = cx.new(|_| {
            SliderState::new()
                .min(0.0)
                .max(100.0)
                .step(1.0)
                .default_value(SliderValue::Single(start_menu_cfg.opacity as f32))
        });
        let sm_radius_slider = cx.new(|_| {
            SliderState::new()
                .min(0.0)
                .max(28.0)
                .step(1.0)
                .default_value(SliderValue::Single(start_menu_cfg.corner_radius as f32))
        });
        let radial_dwell_slider = cx.new(|_| {
            SliderState::new()
                .min(80.0)
                .max(600.0)
                .step(10.0)
                .default_value(SliderValue::Single(radial_cfg.dwell_ms as f32))
        });
        let radial_radius_slider = cx.new(|_| {
            SliderState::new()
                .min(105.0)
                .max(190.0)
                .step(1.0)
                .default_value(SliderValue::Single(radial_cfg.radius_dip as f32))
        });
        let radial_glass_slider = cx.new(|_| {
            SliderState::new()
                .min(55.0)
                .max(100.0)
                .step(1.0)
                .default_value(SliderValue::Single(radial_cfg.glass_opacity as f32))
        });
        let radial_label_state = cx.new(|cx| InputState::new(window, cx).placeholder(crate::i18n::t("Label")));
        let radial_target_state = cx.new(|cx| InputState::new(window, cx).placeholder(crate::i18n::t("Target")));
        let radial_args_state = cx.new(|cx| InputState::new(window, cx).placeholder(crate::i18n::t("Args (optional)")));
        let first_item = radial_cfg.items.first().cloned();
        if let Some(it) = &first_item {
            radial_label_state.update(cx, |st, cx| st.set_value(&it.label, window, cx));
            radial_target_state.update(cx, |st, cx| st.set_value(&it.target, window, cx));
            radial_args_state.update(cx, |st, cx| st.set_value(&it.args, window, cx));
        }
        let mut radial_field_subs: Vec<Subscription> = Vec::new();
        for state_ent in [
            &radial_label_state,
            &radial_target_state,
            &radial_args_state,
        ] {
            radial_field_subs.push(cx.subscribe(state_ent, |this, input, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    this.commit_state(&input, cx);
                }
            }));
        }
        let widget_scale_slider = cx.new(|_| {
            SliderState::new()
                .min(70.0)
                .max(180.0)
                .step(5.0)
                .default_value(SliderValue::Single(100.0))
        });
        let widget_opacity_slider = cx.new(|_| {
            SliderState::new()
                .min(0.0)
                .max(100.0)
                .step(1.0)
                .default_value(SliderValue::Single(85.0))
        });
        let palette_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(crate::i18n::t("Type a command…")));
        let palette_input_sub = cx.subscribe(
            &palette_input,
            |this, input, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change | InputEvent::PressEnter { .. }) {
                    this.palette_query = input.read(cx).value().trim().to_string();
                    this.palette_cursor = 0;
                    cx.notify();
                }
            },
        );
        let widget_param_state =
            cx.new(|cx| InputState::new(window, cx).placeholder(crate::i18n::t("Widget option")));
        let widget_label_state =
            cx.new(|cx| InputState::new(window, cx).placeholder(crate::i18n::t("Widget name")));
        let widget_city_query =
            cx.new(|cx| InputState::new(window, cx).placeholder(crate::i18n::t("Search city…")));
        let font_query_state =
            cx.new(|cx| InputState::new(window, cx).placeholder(crate::i18n::t("Search font…")));
        let pref_query =
            cx.new(|cx| InputState::new(window, cx).placeholder(crate::i18n::t("Search…")));
        let query_subs: Vec<Subscription> = [&widget_city_query, &font_query_state, &pref_query]
            .into_iter()
            .map(|st| {
                cx.subscribe(st, |_, _, ev: &InputEvent, cx| {
                    if matches!(ev, InputEvent::Change) {
                        cx.notify();
                    }
                })
            })
            .collect();
        let widget_accent_state =
            cx.new(|cx| InputState::new(window, cx).placeholder("#RRGGBB"));
        let widget_x_state =
            cx.new(|cx| InputState::new(window, cx).placeholder(crate::i18n::t("X px")));
        let widget_y_state =
            cx.new(|cx| InputState::new(window, cx).placeholder(crate::i18n::t("Y px")));
        let widget_pos_subs: Vec<Subscription> = [&widget_x_state, &widget_y_state]
            .into_iter()
            .map(|state_ent| {
                cx.subscribe(state_ent, |this, input, ev: &InputEvent, cx| {
                    if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                        this.commit_state(&input, cx);
                    }
                })
            })
            .collect();
        let widget_pos_sub = widget_pos_subs;
        let widget_accent_sub = cx.subscribe(
            &widget_accent_state,
            |this, input, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    this.commit_state(&input, cx);
                }
            },
        );
        let radial_has_items = !radial_cfg.items.is_empty();
        let widget_param_sub = cx.subscribe(
            &widget_param_state,
            |this, input, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    this.commit_state(&input, cx);
                }
            },
        );
        let widget_label_sub = cx.subscribe(
            &widget_label_state,
            |this, input, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    this.commit_state(&input, cx);
                }
            },
        );
        let web_prop_state =
            cx.new(|cx| InputState::new(window, cx).placeholder(crate::i18n::t("Property value")));
        let web_prop_sub = cx.subscribe(
            &web_prop_state,
            |this, input, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    this.commit_state(&input, cx);
                }
            },
        );
        // library.json sync off the boot path (first paint already
        // listed the names): stat every video in the background.
        cx.spawn(async move |this, cx| {
            let _ = cx
                .background_executor()
                .spawn(async { crate::state::scan_library() })
                .await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
        // the status poll: state.json is written by the engine, not by this process
        cx.spawn(async move |this, cx| {
            let mut lib_stamp: Option<std::time::SystemTime> = None;
            loop {
                cx.background_executor().timer(Duration::from_millis(1200)).await;
                let now = cx.background_executor().spawn(async { engine::status() }).await;
                // rustyfiles rewrites look.json on every look change; follow it while we run
                let look_text = this.update(cx, |this, _| this.look_watch.poll()).unwrap_or(None);
                if let Some(text) = look_text {
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.apply_look_text(text, window, cx);
                    });
                }
                // folder watch, poll-style: library dir mtime changed -> rescan
                let stamp = std::fs::metadata(library_dir())
                    .and_then(|m| m.modified())
                    .ok();
                let changed = stamp.is_some() && stamp != lib_stamp;
                if changed {
                    lib_stamp = stamp;
                }
                let alive = this.update(cx, |this, cx| {
                    let pruned = this.prune_toasts();
                    this.apply_motion_gate(cx);
                    if pruned {
                        cx.notify();
                    }
                    if this.playing != now {
                        // Sample the trend history here (the page's
                        // render must stay pure): presents delta over
                        // real elapsed time + current private MB.
                        let at = StdInstant::now();
                        if let Some(n) = &now {
                            let dt = at.saturating_duration_since(this.perf_prev_at).as_secs_f32().max(0.001);
                            let fps = if n.presents >= this.perf_prev_presents {
                                (n.presents - this.perf_prev_presents) as f32 / dt
                            } else { 0.0 };
                            // First sample after boot: perf_prev was 0 at
                            // engine-uptime ~0; skip the lifetime average.
                            if this.perf_prev_presents > 0 && n.uptime_s > 2.0 {
                                this.perf_last_fps = fps;
                                this.perf_hist.push_back((fps, n.private_mb as f32));
                                while this.perf_hist.len() > 60 { this.perf_hist.pop_front(); }
                            }
                            this.perf_prev_presents = n.presents;
                            this.perf_prev_at = at;
                        } else {
                            this.perf_hist.clear();
                            this.perf_last_fps = 0.0;
                            this.perf_prev_presents = 0;
                            this.perf_prev_at = at;
                        }
                        let repaint = this.status_draws_differently(now.as_ref());
                        this.playing = now;
                        if repaint {
                            cx.notify();
                        }
                    }
                    this.widget_on_poll(cx);
                    this.lighten_on_poll(cx);
                    if changed {
                        this.refresh(cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();

        // Closing the window quits for real now: the resident stub
        // (spawned in main) owns the tray icon and the selector
        // hotkey, and relaunches us on demand. Hiding used to strand
        // the whole GPUI process in the tray at full memory.
        let quitting = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        {
            let q = quitting.clone();
            window.on_window_should_close(cx, move |_window, _| {
                let _ = q.load(std::sync::atomic::Ordering::Relaxed);
                true
            });
        }

        // Blur closes transient overlays: the selector and command
        // palette are only up while this window is the active one
        // (rustyfiles' popup `observe_lost` pattern, minus the
        // capture-overlay hold: ours are full-window views, and a
        // screenshot tool taking the foreground is the user's intent
        // to leave, not a hold case). Tray-hide removes activation
        // too, so hiding via close behaves the same.
        let activation_sub = cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                let was_up = this.selector || this.palette_open;
                this.selector = false;
                if this.selector_prev.is_some() {
                    this.restore_win_state(window);
                }
                this.palette_open = false;
                if was_up {
                    cx.notify();
                }
            }
        });

        // First paint must not stat every video + rewrite
        // library.json synchronously: list names now, sync off-thread.
        let videos = crate::state::scan_library_fast();
        let playlists = load_playlists();
        let playlist_sel = (!playlists.is_empty()).then_some(0);
        let (playlist_secs, playlist_shuffle, playlist_looped) = playlists
            .first()
            .map(|pl| (pl.seconds, pl.shuffle, pl.looped))
            .unwrap_or((60, false, true));
        let selected = (!videos.is_empty()).then_some(0);
        // Library search field: every keystroke re-filters the list.
        let search_state = cx.new(|cx| InputState::new(window, cx).placeholder(crate::i18n::t("Search…")));
        let search_sub = cx.subscribe(
            &search_state,
            |_, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            },
        );
        // Preferences: the pause-apps field (Enter adds the app).
        let selector_hotkey_state = cx.new(|cx| {
            let cur = if settings0.hotkey_selector.trim().is_empty() {
                crate::hotkey::DEFAULT_LABEL.to_string()
            } else {
                settings0.hotkey_selector.clone()
            };
            InputState::new(window, cx)
                .placeholder(crate::i18n::t("e.g. Ctrl+Alt+W"))
                .default_value(cur)
        });
        let selector_hotkey_sub = cx.subscribe(
            &selector_hotkey_state,
            |this, input, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    this.commit_state(&input, cx);
                }
            },
        );
        let pause_app_state =
            cx.new(|cx| InputState::new(window, cx).placeholder("app.exe"));
        let pause_app_sub = cx.subscribe(
            &pause_app_state,
            |this, input, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    this.commit_state(&input, cx);
                }
            },
        );
        // Preferences: the accent custom-hex field (Enter applies).
        let accent_state = cx.new(|cx| {
            let cur = load_settings().accent_color;
            InputState::new(window, cx).placeholder("#2DD4BF").default_value(cur)
        });
        let accent_sub = cx.subscribe(
            &accent_state,
            |this, input, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    this.commit_state(&input, cx);
                }
            },
        );
        // Inspector sliders: drag anywhere on the track (components) drives settings.
        cx.subscribe(&speed_slider, |this, _, ev: &SliderEvent, cx| match ev {
            &SliderEvent::Change(SliderValue::Single(v)) => {
                this.settings.speed = v as f64;
                cx.notify();
            }
            &SliderEvent::Release(SliderValue::Single(v)) => {
                this.settings.speed = v as f64;
                save_settings(&this.settings);
                cx.notify();
            }
            _ => {}
        })
        .detach();
        for (i, st) in visual_sliders.iter().enumerate() {
            cx.subscribe(st, move |this, _, ev: &SliderEvent, cx| match ev {
                &SliderEvent::Change(SliderValue::Single(v)) => {
                    this.settings.visual[i] = v as f64;
                    cx.notify();
                }
                &SliderEvent::Release(SliderValue::Single(v)) => {
                    this.settings.visual[i] = v as f64;
                    save_settings(&this.settings);
                    cx.notify();
                }
                _ => {}
            })
            .detach();
        }
        // Preferences: volume drag writes settings.json on release.
        cx.subscribe(&volume_slider, |this, _, ev: &SliderEvent, cx| match ev {
            &SliderEvent::Change(SliderValue::Single(v)) => {
                this.settings.audio_volume = v.round() as i32;
                cx.notify();
            }
            &SliderEvent::Release(SliderValue::Single(v)) => {
                this.settings.audio_volume = v.round() as i32;
                save_settings(&this.settings);
                cx.notify();
            }
            _ => {}
        })
        .detach();
        // Preferences > Lighter copies: CRF drag writes the active codec's
        // value; release persists it.
        for (i, st) in lighten_crf_sliders.iter().enumerate() {
            cx.subscribe(st, move |this, _, ev: &SliderEvent, cx| match ev {
                &SliderEvent::Change(SliderValue::Single(v)) => {
                    this.set_lighten_crf(i, v.round() as u32);
                    cx.notify();
                }
                &SliderEvent::Release(SliderValue::Single(v)) => {
                    this.set_lighten_crf(i, v.round() as u32);
                    save_settings(&this.settings);
                    cx.notify();
                }
                _ => {}
            })
            .detach();
        }
        // Desktop tools sliders: live-update the in-memory cfg while dragging;
        // the Release sends the whole document to the engine.
        macro_rules! tool_slider {
            ($st:expr, $verb:literal, $apply:expr) => {{
                let apply: fn(&mut Self, &mut Context<Self>, f32) = $apply;
                cx.subscribe(&$st, move |this, _, ev: &SliderEvent, cx| match ev {
                    &SliderEvent::Change(SliderValue::Single(v)) => {
                        apply(this, cx, v);
                        cx.notify();
                    }
                    &SliderEvent::Release(SliderValue::Single(v)) => {
                        apply(this, cx, v);
                        this.send_tool_config($verb, cx);
                        cx.notify();
                    }
                    _ => {}
                })
                .detach();
            }};
        }
        tool_slider!(tb_opacity_slider, "taskbar-config", |this: &mut Self, _: &mut Context<Self>, v: f32| {
            if let Some(c) = this.taskbar_cfg.as_mut() { c.opacity = v.round().clamp(0.0, 100.0) as u8; }
        });
        tool_slider!(tb_radius_slider, "taskbar-config", |this: &mut Self, _: &mut Context<Self>, v: f32| {
            if let Some(c) = this.taskbar_cfg.as_mut() { c.corner_radius = v.round().clamp(0.0, 24.0) as u16; }
        });
        tool_slider!(sm_opacity_slider, "start-menu-config", |this: &mut Self, _: &mut Context<Self>, v: f32| {
            if let Some(c) = this.start_menu_cfg.as_mut() { c.opacity = v.round().clamp(0.0, 100.0) as u8; }
        });
        tool_slider!(sm_radius_slider, "start-menu-config", |this: &mut Self, _: &mut Context<Self>, v: f32| {
            if let Some(c) = this.start_menu_cfg.as_mut() { c.corner_radius = v.round().clamp(0.0, 28.0) as u16; }
        });
        tool_slider!(radial_dwell_slider, "radial-config", |this: &mut Self, _: &mut Context<Self>, v: f32| {
            if let Some(c) = this.radial_cfg.as_mut() { c.dwell_ms = v.round().clamp(80.0, 600.0) as u16; }
        });
        tool_slider!(radial_radius_slider, "radial-config", |this: &mut Self, _: &mut Context<Self>, v: f32| {
            if let Some(c) = this.radial_cfg.as_mut() { c.radius_dip = v.round().clamp(105.0, 190.0) as u16; }
        });
        tool_slider!(radial_glass_slider, "radial-config", |this: &mut Self, _: &mut Context<Self>, v: f32| {
            if let Some(c) = this.radial_cfg.as_mut() { c.glass_opacity = v.round().clamp(55.0, 100.0) as u8; }
        });
        // Widgets sliders edit the selected instance; Release sends widgets-config.
        macro_rules! widget_slider {
            ($st:expr, $apply:expr) => {{
                let apply: fn(&mut Self, f32) = $apply;
                cx.subscribe(&$st, move |this, _, ev: &SliderEvent, cx| match ev {
                    &SliderEvent::Change(SliderValue::Single(v)) => {
                        apply(this, v);
                        cx.notify();
                    }
                    &SliderEvent::Release(SliderValue::Single(v)) => {
                        apply(this, v);
                        this.send_widgets_config(cx);
                        cx.notify();
                    }
                    _ => {}
                })
                .detach();
            }};
        }
        widget_slider!(widget_scale_slider, |this: &mut Self, v: f32| {
            if let (Some(uid), Some(cfg)) = (this.widget_sel.clone(), this.widget_cfg_mut()) {
                if let Some(w) = cfg.widgets.iter_mut().find(|w| w.uid == uid) {
                    w.scale_pct = v.round().clamp(70.0, 180.0) as u16;
                }
            }
        });
        widget_slider!(widget_opacity_slider, |this: &mut Self, v: f32| {
            if let (Some(uid), Some(cfg)) = (this.widget_sel.clone(), this.widget_cfg_mut()) {
                if let Some(w) = cfg.widgets.iter_mut().find(|w| w.uid == uid) {
                    w.opacity_pct = v.round().clamp(0.0, 100.0) as u8;
                }
            }
        });
        let start_palette = look.palette.clone();
        let this = Studio {
            look,
            look_watch,
            settings: settings0,
            quitting,
            focus: cx.focus_handle(),
            win_handle: window.window_handle(),
            _activation_sub: activation_sub,
            selector: false,
            selector_query: String::new(),
            selector_prev: None,
            selector_hotkey_state,
            _selector_hotkey_sub: selector_hotkey_sub,
            cursor: 0,
            p: start_palette,
            glass: Glass::default(),
            glass_started: false,
            glass_shown: false,
            videos,
            selected,
            fit: Fit::Fill,
            // Not queried here: with no engine running, status() spawns one and polls
            // for its pipe (up to ~6 s) — on the UI thread that froze the window after
            // first paint. The 1.2 s poller above fills this in on its first tick.
            playing: None,
            note: None,
            inspector_tab: layout::INSPECTOR_TAB_PLAYBACK,
            // RW_PAGE lets tests/screenshots open a page directly (0 wallpaper,
            // 1 playlists, 2 preferences, 3 performance); unset = wallpaper.
            page: std::env::var("RW_PAGE")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(layout::PAGE_WALLPAPER),
            search_state,
            _search_sub: search_sub,
            sort_mode: 0,
            filter_mode: 0,
            recent_paths: recent_paths(),
            favorites: state::favorite_paths(),
            filter_audio_only: false,
            filter_media_only: false,
            filter_custom_only: false,
            ctx_menu: None,
            slot_menu: None,
            hdr_menu: false,
            ctx_armed: None,
            drag_hover: false,
            drop_target: None,
            hover_anim_idx: None,
            hover_arm: None,
            hover_gen: 0,
            hover_busy: false,
            pause_app_state,
            _pause_app_sub: pause_app_sub,
            accent_state,
            _accent_sub: accent_sub,
            playlists,
            // first playlist selected up front so the page opens populated
            playlist_sel,
            playlist_secs,
            playlist_shuffle,
            playlist_looped,
            perf_prev_presents: 0,
            perf_prev_at: std::time::Instant::now(),
            perf_hist: std::collections::VecDeque::new(),
            perf_last_fps: 0.0,
            perf_details_open: false,
            inspector_scroll: ScrollHandle::new(),
            library_scroll: ScrollHandle::new(),
            selector_scroll: ScrollHandle::new(),
            selector_cols_est: 1200.0,
            preferences_scroll: ScrollHandle::new(),
            playlists_scroll: ScrollHandle::new(),
            rotation_scroll: ScrollHandle::new(),
            performance_scroll: ScrollHandle::new(),
            engine_scroll: ScrollHandle::new(),
            widget_preview_scroll: ScrollHandle::new(),
            widget_editor_scroll: ScrollHandle::new(),
            desktop_scroll: ScrollHandle::new(),
            widgets_scroll: ScrollHandle::new(),
            desktop_tab: 0,
            widget_x_state,
            widget_y_state,
            _widget_pos_sub: widget_pos_sub,
            widget_previews: std::collections::HashMap::new(),
            catalog_previews: std::collections::HashMap::new(),
            widget_preview_stamps: std::collections::HashMap::new(),
            speed_slider,
            visual_sliders,
            liquid_focus: std::cell::RefCell::new(std::collections::HashMap::new()),
            volume_slider,
            lighten_crf_sliders,
            hotkey_states,
            _hotkey_subs: hotkey_subs,
            day_path_state,
            night_path_state,
            _auto_path_subs: auto_path_subs,
            taskbar_cfg: Some(taskbar_cfg),
            start_menu_cfg: Some(start_menu_cfg),
            radial_cfg: Some(radial_cfg),
            hud_cfg: Some(hud_cfg),
            tb_opacity_slider,
            tb_radius_slider,
            sm_opacity_slider,
            sm_radius_slider,
            radial_dwell_slider,
            radial_radius_slider,
            radial_glass_slider,
            radial_label_state,
            radial_target_state,
            radial_args_state,
            radial_sel: radial_has_items.then_some(0),
            _radial_field_subs: radial_field_subs,
            widgets_cfg: Some(widgets_cfg),
            widget_profiles,
            widget_edit: WidgetLayoutKey::General,
            last_engine_doc: None,
            widget_baseline_pending: false,
            widget_field_sync: None,
            pref_query,
            pref_cat: 0,
            pref_page: None,
            pref_flash: None,
            startup_known: None,
            send_engine_settings_pending: false,
            page_anim_from: layout::PAGE_WALLPAPER,
            page_anim_at: std::time::Instant::now() - Duration::from_secs(10),
            toasts: Vec::new(),
            undo: None,
            widget_delete_armed: None,
            widget_clear_armed: None,
            widget_wx_menu: None,
            widget_city_query,
            font_query_state,
            _query_subs: query_subs,
            widget_send_pending: false,
            busy: None,
            light_pct: None,
            light_atom: Arc::new(std::sync::atomic::AtomicU32::new(0)),
            lighten_meta: std::cell::RefCell::new(std::collections::HashMap::new()),
            lighten_meta_asked: std::cell::RefCell::new(std::collections::HashSet::new()),
            lighten_pending: None,
            light_confirm: false,
            light_ask_for: None,
            lighten_due: None,
            lighten_advanced_open: false,
            lighten_sliders_sync: false,
            monitor_fits_dirty: false,
            wallpaper_props: crate::state::load_wallpaper_props(),
            wp_props_seen: None,
            props_slider_sync: false,
            window_bounds_gen: 0,
            update_checking: false,
            update_result: None,
            palette_open: false,
            palette_query: String::new(),
            palette_cursor: 0,
            palette_input,
            _palette_input_sub: palette_input_sub,
            lib_glide: None,
            lib_glide_idx: None,
            lib_glide_scroll: 0.0,
            widget_edit_manual: false,
            widget_prev_playing_path: String::new(),
            widget_scale_slider,
            widget_opacity_slider,
            widget_sel: None,
            widget_births: std::collections::HashMap::new(),
            widget_birth_gen: 0,
            widget_dying: std::collections::HashMap::new(),
            widget_param_state,
            widget_label_state,
            widget_preview_drag: None,
            widget_preview_bounds: Default::default(),
            widget_accent_state,
            web_props: crate::state::load_web_props(),
            web_prop_state,
            web_prop_editing: None,
            web_prop_send: None,
            _web_prop_sub: web_prop_sub,
            _widget_param_sub: widget_param_sub,
            _widget_label_sub: widget_label_sub,
            _bounds_sub: cx.observe_window_bounds(window, move |this, window, cx| {
                if Self::record_frame(this, window) {
                    this.window_bounds_gen = this.window_bounds_gen.wrapping_add(1);
                    let g = this.window_bounds_gen;
                    cx.spawn(async move |this, cx| {
                        cx.background_executor()
                            .timer(std::time::Duration::from_millis(700))
                            .await;
                        let _ = this.update(cx, |this, _cx| {
                            if this.settings.window_set && this.window_bounds_gen == g {
                                save_settings(&this.settings);
                            }
                        });
                    })
                    .detach();
                }
            }),
            _widget_accent_sub: widget_accent_sub,
        };
        let mut this = this;
        // Remember the opening frame straight away: the bounds observer only
        // fires on a later move/resize, so a clean close without resizing
        // would otherwise forget the frame entirely.
        if Self::record_frame(&mut this, window) {
            this.window_bounds_gen = this.window_bounds_gen.wrapping_add(1);
            save_settings(&this.settings);
        }
        cx.on_release(|this, _cx| {
            if this.settings.window_set {
                save_settings(&this.settings);
            }
        })
        .detach();
        // Boot reconcile: the visibility switches must reach the live
        // desktop even when the studio starts after they were set.
        this.apply_desktop_visibility(cx);
        // `--selector` launch (resident hotkey/tray): the picker is
        // the whole point of this launch — open it after first paint.
        if SELECTOR_AT_BOOT.load(std::sync::atomic::Ordering::Relaxed) {
            // `this` is fully built; open_selector needs the window,
            // which is still in scope here (the watcher closure has
            // none — it uses update_in instead).
            this.open_selector(window, cx);
        }
        this
    }



    /// Sends the current in-memory desktop-tool cfg for `verb` to the engine
    /// (background pipe call; status refreshed after). Payload-less verbs
    /// (restore/open/toggle) call `engine::send_config` directly instead.
    pub(crate) fn send_tool_config(&self, verb: &str, cx: &mut Context<Self>) {
        let payload: Option<serde_json::Value> = match verb {
            "taskbar-config" => self
                .taskbar_cfg
                .as_ref()
                .and_then(|c| serde_json::from_str(&c.json().dump()).ok()),
            "taskbar-hud-config" => self
                .hud_cfg
                .as_ref()
                .and_then(|c| serde_json::from_str(&c.json().dump()).ok()),
            "start-menu-config" => self
                .start_menu_cfg
                .as_ref()
                .and_then(|c| serde_json::from_str(&c.json().dump()).ok()),
            "radial-config" => self
                .radial_cfg
                .as_ref()
                .and_then(|c| serde_json::from_str(&c.json().dump()).ok()),
            // Real sends go through send_widgets_config (which knows
            // whether the edited layout is the live one); this arm only
            // snapshots the edited document for the restore path below.
            "widgets-config" => self
                .widgets_cfg
                .as_ref()
                .and_then(|c| serde_json::from_str(&c.json().dump()).ok()),
            _ => None,
        };
        let verb = verb.to_string();
        cx.spawn(async move |this, cx| {
            let _ = cx
                .background_executor()
                .spawn(async move { engine::send_config(&verb, payload.as_ref()) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.playing = engine::status();
                cx.notify();
            });
        })
        .detach();
    }

    // ---- widget layouts (General + per-wallpaper) ----

    /// The layout that must be live for the currently playing wallpaper:
    /// its specific one if it exists, otherwise General.
    fn live_layout_key(&self, playing_path: &str) -> WidgetLayoutKey {
        if playing_path.is_empty() {
            return WidgetLayoutKey::General;
        }
        let key = canon_wallpaper_key(playing_path);
        if self.widget_profiles.wallpapers.contains_key(&key) {
            WidgetLayoutKey::Wallpaper(key)
        } else {
            WidgetLayoutKey::General
        }
    }

    /// Mutable access to the layout being edited, re-pointing the cached
    /// `widgets_cfg` at the same document so existing edit sites keep working.
    /// Mutable access to the layout being edited (the working copy;
    /// `send_widgets_config` / layout switches sync it into its profile).
    pub(crate) fn widget_cfg_mut(
        &mut self,
    ) -> Option<&mut litewall_core::widgets::WidgetsSettings> {
        self.widgets_cfg.as_mut()
    }

    /// The stored document for a layout key (General fallback if a
    /// specific layout vanished).
    fn widget_doc_for(
        &self,
        key: &WidgetLayoutKey,
    ) -> litewall_core::widgets::WidgetsSettings {
        match key {
            WidgetLayoutKey::General => self.widget_profiles.general.clone(),
            WidgetLayoutKey::Wallpaper(k) => self
                .widget_profiles
                .wallpapers
                .get(k)
                .cloned()
                .unwrap_or_else(|| self.widget_profiles.general.clone()),
        }
    }

    /// Copies the working copy into its profile slot and persists profiles.
    fn widget_sync_to_profile(&mut self) {
        let Some(doc) = self.widgets_cfg.clone() else {
            return;
        };
        match &self.widget_edit {
            WidgetLayoutKey::General => self.widget_profiles.general = doc,
            WidgetLayoutKey::Wallpaper(k) => {
                self.widget_profiles.wallpapers.insert(k.clone(), doc);
            }
        }
        save_widget_profiles(&self.widget_profiles);
    }

    /// Points the editor at another layout: the current working copy is
    /// saved to its own slot first, so edits never leak across layouts.
    fn widget_switch_edit(&mut self, key: WidgetLayoutKey, manual: bool, cx: &mut Context<Self>) {
        if self.widget_edit_manual || manual {
            self.widget_edit_manual = true;
        }
        if key == self.widget_edit {
            cx.notify();
            return;
        }
        self.widget_sync_to_profile();
        self.widget_edit = key;
        self.widgets_cfg = Some(self.widget_doc_for(&self.widget_edit.clone()));
        self.widget_sel = None;
        self.widget_field_sync = None;
        cx.notify();
    }

    /// Sends the layout that must be live for the playing wallpaper to
    /// the engine (specific if one exists, else General). No-op while
    /// nothing is playing — a send would boot the engine for no reason.
    fn widget_send_live_doc(&mut self, cx: &mut Context<Self>) {
        let active = self.playing.as_ref().map(|n| n.active()).unwrap_or(false);
        if !active {
            return;
        }
        let path = self
            .playing
            .as_ref()
            .map(|n| n.path.clone())
            .unwrap_or_default();
        let live = self.live_layout_key(&path);
        let doc = self.widget_doc_for(&live);
        self.last_engine_doc = Some(doc.clone());
        self.widget_baseline_pending = true;
        let Some(payload) = serde_json::from_str::<serde_json::Value>(&doc.json().dump()).ok()
        else {
            return;
        };
        let verb = "widgets-config".to_string();
        cx.spawn(async move |this, cx| {
            let _ = cx
                .background_executor()
                .spawn(async move { engine::send_config(&verb, Some(&payload)) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.playing = engine::status();
                cx.notify();
            });
        })
        .detach();
    }

    /// Saves the edited layout to its profile and, only when that layout
    /// is the live one, sends it to the engine. Editing a layout for a
    /// wallpaper that is not playing never forces it live.
    pub(crate) fn send_widgets_config(&mut self, cx: &mut Context<Self>) {
        // The send below ships the edited layout whole; the baseline flag
        // stops the poll from adopting the engine's pre-send document
        // (which would clobber this edit) on the next tick.
        self.widget_sync_to_profile();
        let path = self
            .playing
            .as_ref()
            .map(|n| n.path.clone())
            .unwrap_or_default();
        if self.widget_edit != self.live_layout_key(&path) {
            cx.notify();
            return;
        }
        let Some(doc) = self.widgets_cfg.clone() else {
            return;
        };
        self.last_engine_doc = Some(doc.clone());
        self.widget_baseline_pending = true;
        let payload: Option<serde_json::Value> =
            serde_json::from_str(&doc.json().dump()).ok();
        let verb = "widgets-config".to_string();
        cx.spawn(async move |this, cx| {
            let _ = cx
                .background_executor()
                .spawn(async move { engine::send_config(&verb, payload.as_ref()) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.playing = engine::status();
                cx.notify();
            });
        })
        .detach();
    }

    /// Restore (widgets off) for the edited layout; the engine verb only
    /// fires when that layout is the live one.
    pub(crate) fn send_widgets_restore(&mut self, cx: &mut Context<Self>) {
        if let Some(c) = self.widgets_cfg.as_mut() {
            c.enabled = false;
        }
        self.widget_sync_to_profile();
        let path = self
            .playing
            .as_ref()
            .map(|n| n.path.clone())
            .unwrap_or_default();
        if self.widget_edit == self.live_layout_key(&path) {
            if let Some(d) = self.widgets_cfg.clone() {
                self.last_engine_doc = Some(d);
            }
            self.widget_baseline_pending = true;
            self.send_tool_config("widgets-restore", cx);
        }
        cx.notify();
    }

    /// The studio's text inputs, for focus tests (typing guard, Enter commit).
    fn input_entities(&self) -> Vec<Entity<InputState>> {
        let mut all = vec![
            self.search_state.clone(),
            self.accent_state.clone(),
            self.pause_app_state.clone(),
            self.selector_hotkey_state.clone(),
            self.day_path_state.clone(),
            self.night_path_state.clone(),
            self.radial_label_state.clone(),
            self.radial_target_state.clone(),
            self.radial_args_state.clone(),
            self.widget_x_state.clone(),
            self.widget_y_state.clone(),
            self.widget_accent_state.clone(),
            self.widget_param_state.clone(),
            self.widget_label_state.clone(),
            self.widget_city_query.clone(),
            self.font_query_state.clone(),
            self.palette_input.clone(),
        ];
        all.extend(self.hotkey_states.iter().cloned());
        all
    }

    /// The text input that owns keyboard focus right now, if any.
    pub(crate) fn focused_input(&self, window: &Window, cx: &App) -> Option<Entity<InputState>> {
        self.input_entities()
            .into_iter()
            .find(|ent| ent.read(cx).focus_handle(cx).is_focused(window))
    }

    /// One commit path for every text field: Enter and click-away (Blur)
    /// both end here, and the window's keyboard fallback for Enter calls it
    /// too. Idempotent — a field whose text already equals the stored value
    /// does nothing, so two triggers for one press never double-save.
    pub(crate) fn commit_state(&mut self, input: &Entity<InputState>, cx: &mut Context<Self>) {
        let id = input.entity_id();
        let raw = input.read(cx).value().to_string();
        let typed = raw.trim().to_string();
        if let Some(i) = self.hotkey_states.iter().position(|s| s.entity_id() == id) {
            let cur = match i {
                0 => &self.settings.hotkey_pause,
                1 => &self.settings.hotkey_mute,
                2 => &self.settings.hotkey_next,
                _ => &self.settings.hotkey_prev,
            };
            if typed == *cur {
                return;
            }
            match i {
                0 => self.settings.hotkey_pause = typed,
                1 => self.settings.hotkey_mute = typed,
                2 => self.settings.hotkey_next = typed,
                _ => self.settings.hotkey_prev = typed,
            }
            save_settings(&self.settings);
            cx.notify();
            return;
        }
        if id == self.selector_hotkey_state.entity_id() {
            let eff = if typed.is_empty() {
                crate::hotkey::DEFAULT_LABEL.to_string()
            } else {
                typed
            };
            let new_val = if eff == crate::hotkey::DEFAULT_LABEL {
                String::new()
            } else {
                eff.clone()
            };
            if self.settings.hotkey_selector == new_val {
                return;
            }
            self.settings.hotkey_selector = new_val;
            // The resident watches settings.json mtime and re-registers
            // within ~250 ms; no in-process call.
            save_settings(&self.settings);
            if crate::hotkey::parse(&eff).is_none() {
                self.toast(
                    &crate::i18n::tf(
                        "Couldn't read that shortcut. Still using {key}.",
                        &[("key", crate::hotkey::LABEL.to_string())],
                    ),
                    cx,
                );
            } else if eff != crate::hotkey::DEFAULT_LABEL {
                self.toast(&crate::i18n::tf("Selector shortcut set to {eff}", &[("eff", format!("{}", eff))]), cx);
            }
            cx.notify();
            return;
        }
        if id == self.day_path_state.entity_id() || id == self.night_path_state.entity_id() {
            let is_day = id == self.day_path_state.entity_id();
            let cur = if is_day {
                self.settings.day_path.clone()
            } else {
                self.settings.night_path.clone()
            };
            if typed == cur {
                return;
            }
            if is_day {
                self.settings.day_path = typed;
            } else {
                self.settings.night_path = typed;
            }
            save_settings(&self.settings);
            // Engine-side slot logic: send now, not on Apply.
            self.send_engine_settings_pending = true;
            cx.notify();
            return;
        }
        if id == self.accent_state.entity_id() {
            if let Some(rgb) = crate::state::parse_hex_color(&raw) {
                if crate::state::to_hex_color(rgb).eq_ignore_ascii_case(&self.settings.accent_color)
                {
                    return;
                }
                self.set_accent_color(rgb, cx);
            }
            return;
        }
        if id == self.pause_app_state.entity_id() {
            if !typed.is_empty() && !self.settings.pause_apps.contains(&typed) {
                self.settings.pause_apps.push(typed);
                save_settings(&self.settings);
                cx.notify();
            }
            if !raw.is_empty() {
                let input = input.clone();
                let win = self.win_handle;
                let _ = win.update(cx, |_, window, cx| {
                    input.update(cx, |st, cx| st.set_value("", window, cx));
                });
            }
            return;
        }
        if id == self.radial_label_state.entity_id()
            || id == self.radial_target_state.entity_id()
            || id == self.radial_args_state.entity_id()
        {
            let kind: usize = if id == self.radial_label_state.entity_id() {
                0
            } else if id == self.radial_target_state.entity_id() {
                1
            } else {
                2
            };
            if let (Some(sel), Some(cfg)) = (self.radial_sel, self.radial_cfg.clone()) {
                let cur_val = cfg.items.get(sel).map(|it| match kind {
                    0 => it.label.clone(),
                    1 => it.target.clone(),
                    _ => it.args.clone(),
                });
                if cur_val.as_deref() == Some(typed.as_str()) {
                    return;
                }
                let mut next = cfg;
                if let Some(item) = next.items.get_mut(sel) {
                    match kind {
                        0 => item.label = typed,
                        1 => item.target = typed,
                        _ => item.args = typed,
                    }
                }
                self.radial_cfg = Some(next.clone());
                let payload = serde_json::from_str::<serde_json::Value>(&next.json().dump()).ok();
                if let Some(p) = payload {
                    cx.spawn(async move |this, cx| {
                        let _ = cx
                            .background_executor()
                            .spawn(async move { engine::send_config("radial-config", Some(&p)) })
                            .await;
                        let _ = this.update(cx, |this, cx| {
                            this.playing = engine::status();
                            cx.notify();
                        });
                    })
                    .detach();
                }
                cx.notify();
            }
            return;
        }
        if id == self.widget_x_state.entity_id() || id == self.widget_y_state.entity_id() {
            let is_x = id == self.widget_x_state.entity_id();
            if let Ok(v) = typed.parse::<i32>() {
                let already = self
                    .widget_sel
                    .as_ref()
                    .and_then(|_| self.widgets_cfg.as_ref())
                    .and_then(|c| {
                        c.widgets
                            .iter()
                            .find(|w| Some(&w.uid) == self.widget_sel.as_ref())
                    })
                    .map(|w| if is_x { w.x } else { w.y });
                if already == Some(v) {
                    return;
                }
                if let (Some(uid), Some(cfg)) = (self.widget_sel.clone(), self.widget_cfg_mut()) {
                    if let Some(w) = cfg.widgets.iter_mut().find(|w| w.uid == uid) {
                        if is_x {
                            w.x = v;
                        } else {
                            w.y = v;
                        }
                    }
                }
                self.send_widgets_config(cx);
            }
            return;
        }
        if id == self.widget_accent_state.entity_id() {
            let hex = typed.trim_start_matches('#').to_string();
            if hex.len() == 6 {
                if let Ok(v) = u32::from_str_radix(&hex, 16) {
                    let mut changed = false;
                    if let (Some(uid), Some(cfg)) = (self.widget_sel.clone(), self.widget_cfg_mut())
                    {
                        if let Some(w) = cfg.widgets.iter_mut().find(|w| w.uid == uid) {
                            if w.accent_rgb != v {
                                w.accent_rgb = v;
                                changed = true;
                            }
                        }
                    }
                    if changed {
                        self.send_widgets_config(cx);
                    }
                }
            }
            return;
        }
        if id == self.widget_label_state.entity_id() {
            let Some(uid) = self.widget_sel.clone() else { return };
            let cur = self.widget_profiles.labels.get(&uid).cloned().unwrap_or_default();
            if typed == cur {
                return;
            }
            if typed.is_empty() {
                self.widget_profiles.labels.remove(&uid);
            } else {
                self.widget_profiles.labels.insert(uid, typed);
            }
            save_widget_profiles(&self.widget_profiles);
            cx.notify();
            return;
        }
        if id == self.widget_param_state.entity_id() {
            let sel = self.widget_sel.clone();
            let mut changed = false;
            if let (Some(uid), Some(cfg)) = (sel, self.widget_cfg_mut()) {
                if let Some(w) = cfg.widgets.iter_mut().find(|w| w.uid == uid) {
                    if w.param != typed {
                        w.param = typed;
                        changed = true;
                    }
                }
            }
            if changed {
                self.toast(crate::i18n::t("Widget option saved"), cx);
                self.send_widgets_config(cx);
                cx.notify();
            }
            return;
        }
        if id == self.web_prop_state.entity_id() {
            self.commit_web_prop(&typed, cx);
            return;
        }
    }

    /// Saves the inline property edit for the selected web or scene
    /// wallpaper into `web-props.json` and pushes the full property map to
    /// the running session.
    pub(crate) fn commit_web_prop(&mut self, typed: &str, cx: &mut Context<Self>) {
        let Some(name) = self.web_prop_editing.clone() else {
            return;
        };
        let Some(dir) = self.selected.and_then(|i| self.videos.get(i)).cloned() else {
            return;
        };
        if !dir.is_dir() {
            return;
        }
        let key = std::fs::canonicalize(&dir)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| dir.to_string_lossy().into_owned());
        let def = crate::state::web_property_defs(&dir)
            .into_iter()
            .find(|(n, _)| *n == name)
            .map(|(_, d)| d);
        let kind = def
            .as_ref()
            .and_then(|d| d.get("type"))
            .and_then(|t| t.as_str())
            .unwrap_or("");
        let value = match kind {
            "bool" => serde_json::Value::Bool(matches!(
                typed.to_ascii_lowercase().as_str(),
                "true" | "1" | "yes" | "on"
            )),
            "slider" => {
                let v = typed.parse::<f64>().unwrap_or(0.0);
                let min = def
                    .as_ref()
                    .and_then(|d| d.get("min"))
                    .and_then(|m| m.as_f64())
                    .unwrap_or(f64::MIN);
                let max = def
                    .as_ref()
                    .and_then(|d| d.get("max"))
                    .and_then(|m| m.as_f64())
                    .unwrap_or(f64::MAX);
                serde_json::json!(v.clamp(min, max))
            }
            _ => serde_json::Value::String(typed.to_string()),
        };
        self.web_props.entry(key).or_default().insert(name, value);
        crate::state::save_web_props(&self.web_props);
        self.web_prop_editing = None;
        self.send_web_props(&dir, cx);
        if crate::state::media_kind(&dir) == "scene" {
            self.toast(crate::i18n::t("Scene property saved"), cx);
        } else {
            self.toast(crate::i18n::t("Web property saved"), cx);
        }
        cx.notify();
    }

    /// Sends the selected web or scene wallpaper's property map (project
    /// defaults overlaid with the user's edits) to the engine's session.
    pub(crate) fn send_web_props(&mut self, dir: &Path, cx: &mut Context<Self>) {
        let key = std::fs::canonicalize(dir)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| dir.to_string_lossy().into_owned());
        let mut map = crate::state::web_property_defaults(dir);
        if let Some(over) = self.web_props.get(&key) {
            for (k, v) in over {
                map.insert(k.clone(), v.clone());
            }
        }
        if map.is_empty() {
            return;
        }
        let payload = serde_json::Value::Object(map);
        // `directory` properties point at folders: bind them in the engine
        // so the page gets directoryFiles for the folder.
        let mut dirs = serde_json::Map::new();
        let overrides_map = self.web_props.get(&key).cloned().unwrap_or_default();
        for (name, def) in crate::state::web_property_defs(dir) {
            let kind = def.get("type").and_then(|t| t.as_str()).unwrap_or("");
            if kind != "directory" {
                continue;
            }
            let value = overrides_map
                .get(&name)
                .or_else(|| def.get("value"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if value.is_empty() {
                continue;
            }
            let p = Path::new(value);
            let resolved = if p.is_absolute() {
                p.to_path_buf()
            } else {
                dir.join(p)
            };
            if resolved.is_dir() {
                dirs.insert(
                    name,
                    serde_json::Value::String(resolved.to_string_lossy().into_owned()),
                );
            }
        }
        // Scenes apply user properties at renderer load: no directory binding.
        let is_scene = crate::state::media_kind(dir) == "scene";
        let verb = if is_scene {
            "scene-properties".to_string()
        } else {
            "web-properties".to_string()
        };
        let dirs_payload = if is_scene || dirs.is_empty() {
            None
        } else {
            Some(serde_json::Value::Object(dirs))
        };
        let fail_text = if is_scene {
            crate::i18n::t("Scene properties failed")
        } else {
            crate::i18n::t("Web properties failed")
        };
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    engine::send_config(&verb, Some(&payload))?;
                    if let Some(dirs) = dirs_payload {
                        engine::send_config("web-directories", Some(&dirs))?;
                    }
                    Ok::<(), String>(())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Err(e) = res {
                    this.note = Some(format!("{fail_text}: {e}"));
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Wallpaper changed: the new live layout goes to the engine, and the
    /// editor follows it unless the user picked a layout by hand.
    fn widget_resolve_live(&mut self, cx: &mut Context<Self>) {
        self.widget_send_live_doc(cx);
        let path = self
            .playing
            .as_ref()
            .map(|n| n.path.clone())
            .unwrap_or_default();
        let live = self.live_layout_key(&path);
        if !self.widget_edit_manual && self.widget_edit != live {
            self.widget_switch_edit(live, false, cx);
        }
    }

    /// Adopts engine-side changes (desktop drags) from `widgets.json`
    /// into the active layout. Conservative: positions merge for known
    /// uids; params merge only when the param field is not mid-edit, so
    /// unsaved typing is never clobbered.
    fn widget_adopt_engine_doc(&mut self, cx: &mut Context<Self>) {
        if self.widget_baseline_pending {
            // The engine may still hold the pre-send document; re-baseline
            // next tick instead of adopting a stale position.
            self.widget_baseline_pending = false;
            return;
        }
        let path = self
            .playing
            .as_ref()
            .map(|n| n.path.clone())
            .unwrap_or_default();
        if self.widget_edit != self.live_layout_key(&path) {
            return;
        }
        let Ok(text) = std::fs::read_to_string(state::dir().join("widgets.json")) else {
            return;
        };
        let Ok(json) = litewall_core::Json::parse(&text) else {
            return;
        };
        let Ok(doc) = litewall_core::widgets::WidgetsSettings::parse(&json) else {
            return;
        };
        if self.last_engine_doc.as_ref() == Some(&doc) {
            return;
        }
        let Some(cur) = self.widgets_cfg.clone() else {
            self.last_engine_doc = Some(doc);
            return;
        };
        let sel_uid = self.widget_sel.clone();
        let mut new_cfg = cur.clone();
        let mut changed = false;
        for w in new_cfg.widgets.iter_mut() {
            let Some(ew) = doc.widgets.iter().find(|e| e.uid == w.uid) else {
                continue;
            };
            if (w.x, w.y) != (ew.x, ew.y) {
                if sel_uid.as_deref() == Some(w.uid.as_str()) {
                    self.widget_field_sync = Some((w.x, w.y, ew.x, ew.y));
                }
                w.x = ew.x;
                w.y = ew.y;
                changed = true;
            }
            // Params are never adopted from the engine: a saved edit can
            // read back identical here while the engine still holds the
            // pre-edit doc, and adopting it reverted the fresh save.
        }
        self.last_engine_doc = Some(doc);
        if changed {
            self.widgets_cfg = Some(new_cfg);
            self.widget_sync_to_profile();
            cx.notify();
        }
    }

    /// Copies the live window frame into the settings. Returns false for
    /// fullscreen or absurdly small frames (a minimized window), which must
    /// not overwrite the remembered frame.
    fn record_frame(this: &mut Self, window: &Window) -> bool {
        let (wb, maximized) = match window.window_bounds() {
            WindowBounds::Windowed(b) => (b, false),
            WindowBounds::Maximized(b) => (b, true),
            WindowBounds::Fullscreen(_) => return false,
        };
        if f32::from(wb.size.width) < 400.0 || f32::from(wb.size.height) < 300.0 {
            return false;
        }
        this.settings.window_set = true;
        this.settings.window_max = maximized;
        this.settings.window_x = f32::from(wb.origin.x);
        this.settings.window_y = f32::from(wb.origin.y);
        this.settings.window_w = f32::from(wb.size.width);
        this.settings.window_h = f32::from(wb.size.height);
        true
    }

    /// Canonical key of the selected wallpaper, when one is selected.
    fn props_key_for_selection(&self) -> Option<String> {
        let i = self.selected?;
        let v = self.videos.get(i)?;
        Some(canon_wallpaper_key(&v.to_string_lossy()))
    }

    /// Loads the stored look for the selected wallpaper (fit, speed,
    /// visual). `initial` keeps the session values when there is no entry
    /// yet, so boot still honours settings.json; later switches to a
    /// wallpaper without an entry start from the defaults.
    fn load_props_for_selection(&mut self, initial: bool) {
        let Some(key) = self.props_key_for_selection() else { return };
        if let Some(p) = self.wallpaper_props.get(&key).cloned() {
            if let Some(f) = p.fit.as_deref().and_then(Fit::parse) {
                self.fit = f;
            }
            if let Some(s) = p.speed {
                self.settings.speed = s;
            }
            if let Some(v) = p.visual {
                self.settings.visual = v;
            }
        } else if !initial {
            self.fit = Fit::Fill;
            self.settings.speed = 1.0;
            self.settings.visual = [0.0; 5];
        }
        self.props_slider_sync = true;
    }

    /// Stores the current look under the selected wallpaper's key.
    fn store_props_for_selection(&mut self) {
        let Some(key) = self.props_key_for_selection() else { return };
        self.wallpaper_props.insert(
            key,
            crate::state::WallpaperProps {
                fit: Some(self.fit.name().to_string()),
                speed: Some(self.settings.speed),
                visual: Some(self.settings.visual),
            },
        );
        crate::state::save_wallpaper_props(&self.wallpaper_props);
    }

    /// Poll hook: a playing-path change re-resolves the live layout;
    /// otherwise engine-side drags are adopted into the active layout.
    fn widget_on_poll(&mut self, cx: &mut Context<Self>) {
        if self.wp_props_seen != self.selected {
            let initial = self.wp_props_seen.is_none();
            self.wp_props_seen = self.selected;
            self.load_props_for_selection(initial);
        }
        let dying_before = self.widget_dying.len();
        self.prune_widget_deaths();
        if self.widget_dying.len() != dying_before {
            cx.notify();
        }
        if self.widget_send_pending {
            self.widget_send_pending = false;
            self.send_widgets_config(cx);
            // Playback picks (Performance segments) ride the same
            // deferred flag: segment closures have no cx, so the
            // send waits for this poll tick. Settings always ride
            // along with the widget config send, which is harmless.
            self.send_engine_settings(cx);
        }
        let path = self
            .playing
            .as_ref()
            .map(|n| n.path.clone())
            .unwrap_or_default();
        if path != self.widget_prev_playing_path {
            self.widget_prev_playing_path = path;
            self.widget_resolve_live(cx);
            return;
        }
        self.widget_adopt_engine_doc(cx);
    }

    /// Applies the Desktop-visibility switches: hides/shows each desktop
    /// surface by flipping its engine document's `enabled` and sending it.
    /// Called from Preferences when a switch changes.
    pub(crate) fn apply_desktop_visibility(&mut self, cx: &mut Context<Self>) {
        let s = self.settings.clone();
        if let Some(c) = self.taskbar_cfg.as_mut() {
            c.enabled = s.show_taskbar;
        }
        if let Some(c) = self.start_menu_cfg.as_mut() {
            c.enabled = s.show_start_menu;
        }
        if let Some(c) = self.radial_cfg.as_mut() {
            c.enabled = s.show_radial;
        }
        if let Some(c) = self.hud_cfg.as_mut() {
            c.enabled = s.show_hud;
        }
        self.send_tool_config("taskbar-config", cx);
        self.send_tool_config("start-menu-config", cx);
        self.send_tool_config("radial-config", cx);
        self.send_tool_config("taskbar-hud-config", cx);
        // Widgets go through send_widgets_config (which syncs the profile
        // and only sends when the edited layout is live). The master flag
        // has ONE truth — settings.show_widgets — applied to the edited
        // layout both ways; the old one-way `if !show { enabled=false }`
        // left the Widgets-switch flipping a layout flag nothing read
        // back, so the surface came up "on" with the switch off.
        if let Some(c) = self.widgets_cfg.as_mut() {
            c.enabled = s.show_widgets;
        }
        self.send_widgets_config(cx);
        // Desktop icons/files live in Explorer, not the engine docs:
        // reconcile against the live visibility and toggle Explorer's
        // own 0x7402 command only on mismatch (the DESK widget shares
        // the same switch, so never assume).
        if litewall_win::widget_providers::are_desktop_icons_visible() != s.show_desktop_icons {
            if litewall_win::widget_providers::rustyfiles_owns_desktop() {
                // RustyFiles ignores Explorer's command; set its switches
                // to the switch's own value (never toggle blind).
                litewall_win::widget_providers::set_rustyfiles_desktop_icons(s.show_desktop_icons);
            } else {
                litewall_win::widget_providers::toggle_desktop_icons();
            }
        }
    }

    fn start_glass(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        Glass::set_look(self.look.hg, self.look.hg_freeze);
        if !self.glass.start(hwnd_of(window), self.p.dark) {
            eprintln!(
                "HyperGlass did not start: {}",
                self.glass.failure().unwrap_or_default()
            );
            return;
        }
        let generation = self.glass.generation();
        cx.spawn_in(window, async move |this, cx| loop {
            let Ok(shown) = this.update(cx, |this, _| this.glass.shown()) else {
                break;
            };
            let ms = if shown { 500 } else { 50 };
            cx.background_executor()
                .timer(Duration::from_millis(ms))
                .await;
            let Ok(go_on) = this.update_in(cx, |this, window, cx| match this.glass.poll(generation) {
                Poll::Stop => false,
                Poll::Starting => true,
                Poll::Running { first } => {
                    if first {
                        this.set_glass_shown(true, window, cx);
                    }
                    true
                }
                Poll::Failed => {
                    this.set_glass_shown(false, window, cx);
                    false
                }
            }) else {
                break;
            };
            if !go_on {
                break;
            }
        })
        .detach();
    }

    /// The glass is drawn: the window goes transparent and the washes become the veil over the
    /// live screen at rustyfiles' "surface wash" strength; without glass the palette and the
    /// material go back to what the settings ask for.
    fn set_glass_shown(&mut self, shown: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.glass_shown == shown {
            return;
        }
        self.glass_shown = shown;
        // The controls follow the glass: over HyperGlass they are drawn the
        // liquid way (rustyfiles' `glass::liquid(hwnd)`), over Mica classic.
        self.p.liquid = shown;
        if shown {
            self.glass_washes_into_palette();
            window.set_background_appearance(WindowBackgroundAppearance::Transparent);
        } else {
            self.p = self.look.palette;
            window.set_background_appearance(self.look.material);
        }
        sync_kit_theme(cx, &self.p);
        cx.notify();
    }

    /// The washes over HyperGlass, the way rustyfiles lays them (`theme.rs`, glass shown):
    /// the window and content veils thin to the surface-wash strength, the sidebar and title
    /// bar go clear, and cards keep their own fill. The look file's `card` is opaque in
    /// rustyfiles, so text on a card stays readable over a moving picture; washing the card
    /// down with the content veil left every label on it dim.
    fn glass_washes_into_palette(&mut self) {
        let (w, c) = glass_washes(self.p.dark, self.look.surface);
        self.p.window_bg.a = w;
        self.p.content_bg.a = c;
        self.p.sidebar_bg.a = 0.0;
        self.p.titlebar_bg.a = 0.0;
    }

    /// The fill of the top tab strip: over the glass it is the card colour with at least
    /// `glass_bar_wash` opacity (rustyfiles' `bar_bg`), so the tab labels stay readable.
    fn chrome_bar_bg(&self) -> Hsla {
        if self.glass_shown {
            Hsla { a: glass_bar_wash(self.look.surface), ..self.p.card_bg }
        } else {
            self.p.window_bg
        }
    }

    fn tray_action(&mut self, action: tray::Action, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            tray::Action::Selector => self.open_selector(window, cx),
            tray::Action::Studio => {
                self.selector = false;
                self.selector_prev = None;
                show_window(window);
                cx.notify();
            }
            tray::Action::Stop => self.stop(cx),
            tray::Action::Quit => {
                self.quitting
                    .store(true, std::sync::atomic::Ordering::Relaxed);
                cx.quit();
            }
        }
    }

    /// The WP-wide animation gate (rustyfiles `settings::animations()`):
    /// the AnimPref setting resolved against Windows' Animation effects.
    pub(crate) fn animations(&self) -> bool {
        motion::AnimPref::parse(&self.settings.animations).allows()
    }

    /// Whether the page on screen looks different with this status. The counters in it move on
    /// every poll, but only Performance and Desktop draw them. The timed bits (a toast fading
    /// out, the armed "Clear all") have no clock of their own and follow the poll.
    fn status_draws_differently(&self, now: Option<&engine::Now>) -> bool {
        let timed = !self.toasts.is_empty()
            || self.undo.is_some()
            || self.widget_clear_armed.is_some_and(|at| at.elapsed() < Duration::from_secs(6));
        timed
            || matches!(self.page, layout::PAGE_PERFORMANCE | layout::PAGE_DESKTOP)
            || match (&self.playing, now) {
                (Some(old), Some(new)) => !old.same_apart_from_counters(new),
                _ => true,
            }
    }

    /// Pushes the gate into GPUI so every `with_animation` renders its end
    /// state instantly when animations are off (rustyfiles:
    /// `cx.set_reduce_motion(!animate)`).
    pub(crate) fn apply_motion_gate(&self, cx: &mut App) {
        cx.set_reduce_motion(!self.animations());
    }

    /// A rewritten (or removed) `look.json`: follow it now. The file wins over the studio's own
    /// accent/font/text settings while it is there; without it the studio returns to them.
    fn apply_look_text(&mut self, text: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let build = litewall_win::session::windows_build();
        let resolved = text
            .as_deref()
            .and_then(|t| serde_json::from_str::<crate::look_file::LookFile>(t).ok())
            .map(|f| crate::look_file::resolve(&f, build))
            .unwrap_or_else(|| {
                let system_dark = matches!(
                    window.appearance(),
                    gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
                );
                // No look file: a RustyFiles older than look.json still has its settings.toml.
                crate::look_file::legacy_resolved(system_dark, build)
                    .unwrap_or_else(|| crate::look_file::fallback(None, system_dark, &self.settings, build))
            });
        self.apply_resolved_look(resolved, window, cx);
    }

    /// Puts a resolved look on the live window: palette, theme, font, text size, material and
    /// HyperGlass. The same path the startup goes through.
    fn apply_resolved_look(
        &mut self,
        r: crate::look_file::Resolved,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        crate::i18n::set_look_language(r.language.as_deref());
        let want = r
            .font_family
            .clone()
            .unwrap_or_else(|| self.settings.font_family.clone());
        crate::ui_font::prepare(&want, cx);
        let family = crate::ui_font::font(cx, &want).to_string();
        let text_px = crate::state::rem_for_percent(
            r.text_percent.unwrap_or(self.settings.text_percent),
        );
        Theme::change(if r.dark { ThemeMode::Dark } else { ThemeMode::Light }, None, cx);
        // A fresh material or glass look: take down any glass the old look attached, so the
        // next render attaches it again with the new numbers (or not at all).
        if self.look.glass || r.glass {
            self.glass.stop();
            self.glass_started = false;
            self.glass_shown = false;
        }
        self.look = Look {
            palette: r.palette,
            material: r.material,
            glass: r.glass,
            hg: r.hg,
            hg_freeze: self.look.hg_freeze,
            surface: r.hg[4],
            accent_base: r.accent_base,
            font_family: family.clone(),
            text_px,
        };
        if r.glass {
            Glass::set_look(self.look.hg, self.look.hg_freeze);
        }
        self.p = self.look.palette;
        window.set_background_appearance(self.look.material);
        sync_kit_theme(cx, &self.p);
        crate::ui_font::apply_to_theme(cx, &family, text_px);
        crate::app_icon::set_app_icon(r.accent_base);
        crate::app_icon::apply_to_windows(r.accent_base);
        cx.notify();
    }

    /// The accent base colour currently worn (0xRRGGBB).
    pub(crate) fn accent_base(&self) -> u32 {
        self.look.accent_base
    }

    /// Applies a new accent everywhere: palette, brand mark, window/tray
    /// icons, kit accents. Persists the setting.
    pub(crate) fn set_accent_color(&mut self, base: u32, cx: &mut Context<Self>) {
        let base = base & 0xFF_FFFF;
        self.settings.accent_color = crate::state::to_hex_color(base);
        let _ = save_settings(&self.settings);
        self.look.accent_base = base;
        let dark = self.p.dark;
        self.p = if dark {
            Palette::dark_accent(base)
        } else {
            Palette::light_accent(base)
        };
        self.look.palette = self.p;
        // (a rebuilt palette is classic again; restore the liquid state)
        self.p.liquid = self.glass_shown;
        if self.glass_shown {
            self.glass_washes_into_palette();
        }
        sync_kit_theme(cx, &self.p);
        crate::app_icon::set_app_icon(base);
        crate::app_icon::apply_to_windows(base);
        cx.notify();
    }

    /// Applies a text-size percent (rem base, RF ladder 87/93/100/112/125).
    /// The window rem is restamped on the next render (see `render`).
    pub(crate) fn set_text_percent(&mut self, percent: u16, cx: &mut Context<Self>) {
        let percent = percent.clamp(75, 125);
        self.settings.text_percent = percent;
        let _ = save_settings(&self.settings);
        let px = crate::state::rem_for_percent(percent);
        self.look.text_px = px;
        let fam = self.look.font_family.clone();
        crate::ui_font::apply_to_theme(cx, &fam, px);
        cx.notify();
    }

    /// Applies a font family choice ("" = the default story).
    pub(crate) fn set_font_family(&mut self, family: String, cx: &mut Context<Self>) {
        self.settings.font_family = family;
        let _ = save_settings(&self.settings);
        crate::ui_font::prepare(&self.settings.font_family, cx);
        let resolved = crate::ui_font::font(cx, &self.settings.font_family).to_string();
        self.look.font_family = resolved.clone();
        crate::ui_font::apply_to_theme(cx, &resolved, self.look.text_px);
        cx.notify();
    }

    /// Changes the AnimPref setting, persists it, and re-gates GPUI at once.
    pub(crate) fn set_anim_pref(&mut self, pref: motion::AnimPref, cx: &mut Context<Self>) {
        self.settings.animations = pref.code().to_string();
        save_settings(&self.settings);
        // Gate on the resolved preference, not the raw enum: System
        // follows Windows' Animation effects.
        cx.set_reduce_motion(!pref.allows());
        cx.notify();
    }

    /// Syncs the editor's text fields + sliders to one instance (row
    /// select, duplicate). Needs the window for `InputState::set_value`.
    pub(crate) fn widget_sync_fields(
        &mut self,
        inst: &litewall_core::widgets::WidgetInstance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let label = self
            .widget_profiles
            .labels
            .get(&inst.uid)
            .cloned()
            .unwrap_or_default();
        self.widget_label_state
            .update(cx, |st, cx| st.set_value(&label, window, cx));
        self.widget_param_state
            .update(cx, |st, cx| st.set_value(&inst.param, window, cx));
        self.widget_accent_state
            .update(cx, |st, cx| st.set_value(&format!("#{ :06X}", inst.accent_rgb).replace(' ', "0"), window, cx));
        self.widget_x_state
            .update(cx, |st, cx| st.set_value(&inst.x.to_string(), window, cx));
        self.widget_y_state
            .update(cx, |st, cx| st.set_value(&inst.y.to_string(), window, cx));
        self.widget_scale_slider.update(cx, |st, cx| {
            let _ = st.set_value(
                gpui_kit::component::slider::SliderValue::Single(inst.scale_pct as f32),
                window,
                cx,
            );
        });
        self.widget_opacity_slider.update(cx, |st, cx| {
            let _ = st.set_value(
                gpui_kit::component::slider::SliderValue::Single(inst.opacity_pct as f32),
                window,
                cx,
            );
        });
    }

    /// Shows a toast (bottom-right, auto-dismissing). The transient note
    /// stays for status text; toasts are for completed actions.
    /// Records a widget spawn so its row animates in this frame.
    pub(crate) fn mark_widget_born(&mut self, uid: &str) {
        self.widget_birth_gen = self.widget_birth_gen.wrapping_add(1);
        let g = self.widget_birth_gen;
        self.widget_births.insert(uid.to_string(), g);
    }

    /// Animation id for a widget row/card: stable per (uid, generation),
    /// so a re-render never replays, and a fresh spawn always replays.
    /// `ElementId` has no `From<(String, u64)>` in this pin; the tuple
    /// form it accepts is `(SharedString, usize)` — generation 0 means
    /// "never spawned this session" (pre-existing widget) and the caller
    /// renders it statically, so boot doesn't replay 30 entrances at once.
    pub(crate) fn widget_anim_id(&self, uid: &str) -> Option<(gpui::SharedString, usize)> {
        let generation = self.widget_births.get(uid).copied()?;
        Some((gpui::SharedString::from(uid.to_string()), generation as usize))
    }

    /// Records a widget exit so its row/board card animates out before
    /// the removal lands (the desktop window is gone immediately; the
    /// studio row is the only surface left to choreograph).
    pub(crate) fn mark_widget_dying(&mut self, uid: &str) {
        let g = self.widget_births.get(uid).copied().unwrap_or(0);
        self.widget_birth_gen = self.widget_birth_gen.wrapping_add(1);
        let ng = self.widget_birth_gen;
        self.widget_dying.insert(uid.to_string(), (g, ng as usize, StdInstant::now()));
    }

    fn prune_widget_deaths(&mut self) {
        let now = StdInstant::now();
        self.widget_dying
            .retain(|_, (_, _, at)| now.saturating_duration_since(*at) < Duration::from_millis(190));
    }

    pub(crate) fn toast(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.toasts.push((text.into(), StdInstant::now()));
        cx.notify();
    }

    /// A toast with an explanation: it stays six seconds longer.
    pub(crate) fn toast_to_read(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.toasts.push((text.into(), StdInstant::now() + Duration::from_secs(6)));
        cx.notify();
    }

    /// The window keeps pictures in memory, also ones that have been drawn again since.
    fn forget_picture(&self, video: &Path, cx: &mut Context<Self>) {
        gpui::ImageSource::from(poster_path(video)).remove_asset(cx);
        cx.notify();
    }

    /// Marks a header command in flight (the Apply shimmer). Cleared by
    /// the command's own completion update.
    pub(crate) fn set_busy(&mut self, id: Option<&'static str>, cx: &mut Context<Self>) {
        self.busy = id;
        cx.notify();
    }

    /// Prunes expired toasts (and reports whether anything was pruned so
    /// the poll can repaint once).
    pub(crate) fn prune_toasts(&mut self) -> bool {
        let now = StdInstant::now();
        let before = self.toasts.len();
        self.toasts
            .retain(|(_, at)| now.saturating_duration_since(*at) < Duration::from_millis(3600));
        let undo_expired = self
            .undo
            .as_ref()
            .is_some_and(|u| now.saturating_duration_since(u.at) >= UNDO_WINDOW_MS);
        if undo_expired {
            self.undo = None;
        }
        self.toasts.len() != before || undo_expired
    }

    /// Shows a toast for a destructive action and keeps an Undo next to it
    /// for a few seconds (the toast turns into "label" plus Undo).
    pub(crate) fn arm_undo(
        &mut self,
        label: impl Into<String>,
        action: UndoAction,
        cx: &mut Context<Self>,
    ) {
        let label = label.into();
        self.toasts.push((label.clone(), StdInstant::now()));
        self.undo = Some(UndoToast { label, at: StdInstant::now(), action });
        cx.notify();
    }

    /// Puts back whatever the last undoable action removed.
    pub(crate) fn run_undo(&mut self, cx: &mut Context<Self>) {
        let Some(u) = self.undo.take() else {
            return;
        };
        match u.action {
            UndoAction::Settings(s) => {
                self.settings = s;
                crate::ui_font::prepare(&self.settings.font_family, cx);
                self.look.font_family =
                    crate::ui_font::font(cx, &self.settings.font_family).to_string();
                self.look.text_px = crate::state::rem_for_percent(self.settings.text_percent);
                crate::ui_font::apply_to_theme(cx, &self.look.font_family.clone(), self.look.text_px);
                save_settings(&self.settings);
            }
            UndoAction::Playlists(lists) => {
                self.playlists = lists;
                self.playlist_sel = (!self.playlists.is_empty()).then_some(0);
                self.playlist_sync_form();
                let lists = self.playlists.clone();
                crate::state::save_playlists(&lists);
            }
        }
        self.toast(crate::i18n::t("Undone"), cx);
    }

    /// Switches page; stamps the transition so the entering page animates.
    pub(crate) fn filter_on(&self, i: usize) -> bool {
        self.filter_mode == i as i32
    }

    pub(crate) fn goto_page(&mut self, page: i32, cx: &mut Context<Self>) {
        if self.page != page {
            self.page_anim_from = self.page;
            self.page_anim_at = StdInstant::now();
            self.page = page;
        }
        cx.notify();
    }

    /// The page-transition frame for the page being entered: `Some` while
    /// its 220 ms slide/fade runs (and animations are on).
    pub(crate) fn page_frame(&self) -> Option<motion::PageFrame> {
        if !self.animations() {
            return None;
        }
        let t = self
            .page_anim_at
            .elapsed()
            .as_secs_f32()
            / (motion::PAGE_TRANSITION_MS as f32 / 1000.0);
        if t >= 1.0 {
            None
        } else {
            Some(motion::page_frame(t))
        }
    }

    /// Wraps an entering page body in its 220 ms slide/fade (WinUI
    /// navigation, rustyfiles `nav_anim::frame`): while the transition
    /// runs the body paints offset + faded; at rest it is untouched.
    pub(crate) fn page_transition(&self, body: AnyElement) -> AnyElement {
        if self.page_frame().is_some() {
            // 220 ms rustyfiles navigation: opacity completes in the
            // first 45%, then the body rises the last 24px and
            // settles (motion::page_frame). Driven from GPUI's
            // animation clock — nothing repaints on its own during a
            // tab switch, so sampling elapsed time once at render
            // (the old approach) froze at frame zero.
            div()
                .relative()
                .size_full()
                .child(body)
                .with_animation(
                    ("page-in", self.page as u32),
                    Animation::new(Duration::from_millis(motion::PAGE_TRANSITION_MS))
                        .with_easing(motion::ease_out_quint()),
                    |el, t| {
                        let f = motion::page_frame(t);
                        el.opacity(f.opacity).mt(px(f.dy))
                    },
                )
                .into_any_element()
        } else {
            body
        }
    }

    /// The toast stack (bottom-right): each toast fades/slides in on
    /// arrival and expires after ~3.6 s (pruned by the poll).
    pub(crate) fn toast_layer(&self, cx: &mut Context<Self>) -> AnyElement {
        let undo_live = self
            .undo
            .as_ref()
            .is_some_and(|u| u.at.elapsed() < UNDO_WINDOW_MS);
        if self.toasts.is_empty() && !undo_live {
            return div().into_any_element();
        }
        let p = self.p;
        let mut col = v_flex().absolute().right(px(16.)).bottom(px(64.)).gap_2().items_end();
        let animate = self.animations();
        for (i, (text, at)) in self.toasts.iter().enumerate() {
            // Entrance runs on GPUI's animation clock (rustyfiles' update
            // toast: 260 ms ease_out_quint fade+rise); expiry fade-out
            // stays Instant math. Gate off -> shown instantly (the
            // reduce-motion flag makes with_animation render its end).
            let age = at.elapsed().as_secs_f32();
            let fade_out = ((3.6 - age) / 0.4).clamp(0.0, 1.0);
            let card = div()
                .id(("toast", i))
                .max_w(px(440.))
                .rounded(px(8.))
                .border_1()
                .border_color(p.divider)
                .bg(p.card_bg)
                .shadow_lg()
                .px_3()
                .py_2()
                .text_sm()
                .text_color(p.text)
                .opacity(fade_out)
                .child(text.clone());
            let card = if animate {
                let fo = fade_out;
                card.with_animation(
                    ("toast-in", i),
                    Animation::new(Duration::from_millis(260))
                        .with_easing(motion::ease_out_quint()),
                    move |el, t| el.opacity(t * fo).mb(px(-10.0 * (1.0 - t))),
                )
                .into_any_element()
            } else {
                card.into_any_element()
            };
            col = col.child(card);
        }
        if let Some(u) = self.undo.as_ref().filter(|u| u.at.elapsed() < UNDO_WINDOW_MS) {
            let left = (UNDO_WINDOW_MS.as_secs_f32() - u.at.elapsed().as_secs_f32()).max(0.0);
            let fade = (left / 0.4).clamp(0.0, 1.0);
            col = col.child(
                h_flex()
                    .id("undo-toast")
                    .gap_3()
                    .items_center()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(p.accent)
                    .bg(p.card_bg)
                    .shadow_lg()
                    .px_3()
                    .py_2()
                    .text_sm()
                    .opacity(fade)
                    .child(div().text_color(p.text).truncate().child(u.label.clone()))
                    .child(
                        div()
                            .id("undo-btn")
                            .px_2()
                            .py(px(2.))
                            .rounded(px(4.))
                            .text_color(p.accent)
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .cursor_pointer()
                            .hover(|s| s.bg(p.hover))
                            .child(crate::i18n::t("Undo"))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.run_undo(cx);
                            })),
                    ),
            );
        }
        col.into_any_element()
    }

    /// The tile context menu (frame-rust's `ctx-menu`): fixed at the
    /// cursor, 95ms flyout-in in frame-rust; here the drawer timing
    /// (140ms ease_out_quint) gated by AnimPref. Verbs map to RW's real
    /// actions: Apply, star toggle, open folder, copy path, reset
    /// props, remove (danger verb is a two-click arm — first click
    /// turns the row into a confirm, like frame-rust's `confirm()`).
    pub(crate) fn ctx_menu_layer(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some((idx, at)) = self.ctx_menu else {
            return div().into_any_element();
        };
        let Some(video) = self.videos.get(idx).cloned() else {
            return div().into_any_element();
        };
        let p = self.p;
        let fav = self.is_favorite(&video);
        let name = crate::file_name(&video.to_string_lossy());
        let armed = self.ctx_armed == Some(idx);
        // One menu row. `verb` names the action; the click handler is
        // built per-row so each captures its own idx/path.
        let row = |id: &'static str,
                   label: String,
                   danger: bool,
                   verb: &'static str,
                   cx: &mut Context<Self>|
         -> AnyElement {
            let video = video.clone();
            div()
                .id(id)
                .h(px(30.))
                .px(px(10.))
                .rounded(px(4.))
                .flex()
                .items_center()
                .text_sm()
                .cursor_pointer()
                .text_color(if danger { p.danger } else { p.text })
                .hover(|s| s.bg(p.hover))
                // Long wallpaper filenames (and the armed remove label) used
                // to run past the 216 px menu; ellipsize and keep the full
                // text in a tooltip.
                .child(
                    div()
                        .id(ElementId::Name(format!("ctx-label-{id}").into()))
                        .min_w_0()
                        .truncate()
                        .tooltip(crate::ui::tip::tip(&p, label.clone()))
                        .child(label),
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    match verb {
                        "apply" => {
                            this.ctx_menu = None;
                            this.ctx_armed = None;
                            this.selected = Some(idx);
                            this.apply(cx);
                        }
                        "favorite" => {
                            this.ctx_menu = None;
                            this.ctx_armed = None;
                            this.toggle_favorite(&video, cx);
                        }
                        "folder" => {
                            this.ctx_menu = None;
                            this.ctx_armed = None;
                            open_folder(&video);
                        }
                        "copy" => {
                            this.ctx_menu = None;
                            this.ctx_armed = None;
                            this.copy_wallpaper_path(&video, cx);
                        }
                        "light-make" => {
                            this.ctx_menu = None;
                            this.ctx_armed = None;
                            this.make_light_for(&video, cx);
                        }
                        "light-use" => {
                            this.ctx_menu = None;
                            this.ctx_armed = None;
                            if !crate::state::light_copy_exists(&video) {
                                this.make_light_for(&video, cx);
                            } else {
                                this.settings.use_light_copies =
                                    !this.settings.use_light_copies;
                                save_settings(&this.settings);
                                let on = this.settings.use_light_copies;
                                this.selected = Some(idx);
                                this.toast(
                                    if on {
                                        crate::i18n::t("Lighter copies on. Playing the light copy.")
                                    } else {
                                        crate::i18n::t("Lighter copies off. Playing the original.")
                                    },
                                    cx,
                                );
                                this.replay_selected(cx);
                            }
                        }
                        "reset" => {
                            this.ctx_menu = None;
                            this.ctx_armed = None;
                            this.reset_wallpaper_props(cx);
                        }
                        "remove" => {
                            if this.ctx_armed == Some(idx) {
                                this.ctx_menu = None;
                                this.ctx_armed = None;
                                this.remove_from_library(&video, cx);
                            } else {
                                this.ctx_armed = Some(idx);
                                cx.notify();
                            }
                        }
                        _ => {}
                    }
                    cx.notify();
                }))
                .into_any_element()
        };
        let menu = v_flex()
            .w(px(216.))
            .p(px(4.))
            .gap(px(2.))
            .rounded(px(6.))
            .border_1()
            .border_color(p.border)
            .bg(p.card_bg)
            .shadow_lg()
            .child(row("ctx-apply", crate::i18n::t("Apply wallpaper").into(), false, "apply", cx))
            .child(row(
                "ctx-fav",
                if fav {
                    crate::i18n::t("Remove from Favorites").into()
                } else {
                    crate::i18n::t("Add to Favorites").into()
                },
                false,
                "favorite",
                cx,
            ))
            .child(row(
                "ctx-folder",
                crate::i18n::t("Open in File Explorer").into(),
                false,
                "folder",
                cx,
            ))
            .child(row("ctx-copy", crate::i18n::t("Copy path").into(), false, "copy", cx))
            .child(row(
                "ctx-light-make",
                if crate::state::light_copy_exists(&video) {
                    crate::i18n::t("Re-make lighter copy…").into()
                } else {
                    crate::i18n::t("Make lighter copy…").into()
                },
                false,
                "light-make",
                cx,
            ))
            .child(row(
                "ctx-light-use",
                if crate::state::light_copy_exists(&video) {
                    if self.settings.use_light_copies {
                        crate::i18n::t("Use original instead").into()
                    } else {
                        crate::i18n::t("Use lighter copy").into()
                    }
                } else {
                    crate::i18n::t("Make + use lighter copy").into()
                },
                false,
                "light-use",
                cx,
            ))
            .child(div().h(px(1.)).mx(px(6.)).my(px(3.)).bg(p.divider))
            .child(row(
                "ctx-reset",
                crate::i18n::t("Reset Properties").into(),
                false,
                "reset",
                cx,
            ))
            .child(row(
                "ctx-remove",
                if armed {
                    crate::i18n::tf("Click again to delete {name}", &[("name", format!("{}", name))])
                } else {
                    crate::i18n::tf("Remove {name} from library", &[("name", format!("{}", name))])
                },
                true,
                "remove",
                cx,
            ));
        let menu = if self.animations() {
            menu.with_animation(
                ("ctx-in", idx),
                Animation::new(Duration::from_millis(95))
                    .with_easing(motion::ease_out_quint()),
                |el, t| el.opacity(t).mt(px(-3.0 * (1.0 - t))),
            )
            .into_any_element()
        } else {
            menu.into_any_element()
        };
        div()
            .absolute()
            .left(at.x)
            .top(at.y)
            // A press on the menu must not reach the window, which closes the menu before the
            // click arrives; a focused text field is committed here instead, as that handler
            // would have done.
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    if let Some(input) = this.focused_input(window, cx) {
                        this.commit_state(&input, cx);
                        window.focus(&this.focus, cx);
                    }
                    cx.stop_propagation();
                }),
            )
            .child(menu)
            .into_any_element()
    }

    /// The confirmation before Lighter copies is turned on. The switch used
    /// to flip silently; a copy runs an encode on the user's CPU and disk, so
    /// turning it on says what happens to the original, when the encode runs
    /// and what it costs. Cancel or Escape leaves the setting off.
    pub(crate) fn light_confirm_layer(&self, cx: &mut Context<Self>) -> AnyElement {
        if !self.light_confirm {
            return div().into_any_element();
        }
        let p = self.p;
        let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
        let threads = crate::state::encode_threads(cores);
        let body = div()
            .text_sm()
            .text_color(p.text_secondary)
            .child(
                "RustyWallpaper makes a smaller copy of a video the first time you pick it, \
                 using your width, quality and codec choices. The copy plays in its place, \
                 and the original file is never changed or deleted.",
            )
            .child(
                div().mt(px(8.)).child(format!(
                    "Copies encode in the background after you stop switching wallpapers, at \
                     below normal priority on {threads} threads, so the rest of the desktop \
                     stays responsive. Progress shows at the bottom of the window."
                )),
            )
            .child(
                div().mt(px(8.)).child(
                    crate::i18n::t("Sizes vary with the video. Turn it off at any time; the originals play again."),
                ),
            );
        let btn = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .px(px(14.))
                .h(px(30.))
                .rounded(px(6.))
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .cursor_pointer()
                .child(label.to_string())
        };
        let cancel = btn("light-confirm-cancel", crate::i18n::t("Cancel"))
            .border_1()
            .border_color(p.border)
            .text_color(p.text)
            .hover(|s| s.bg(p.hover))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.light_confirm = false;
                cx.notify();
            }));
        let turn_on = btn("light-confirm-on", crate::i18n::t("Turn on"))
            .bg(p.accent)
            .text_color(p.accent_text)
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .hover(|s| s.opacity(0.92))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.light_confirm = false;
                this.settings.use_light_copies = true;
                save_settings(&this.settings);
                this.send_engine_settings_pending = true;
                this.replay_selected(cx);
                cx.notify();
            }));
        let dialog = v_flex()
            .w(px(456.))
            .p(px(20.))
            .gap(px(6.))
            .rounded(px(10.))
            .border_1()
            .border_color(p.border)
            .bg(p.card_bg)
            .shadow_lg()
            .child(
                div()
                    .text_base()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .child(crate::i18n::t("Turn on lighter copies?")),
            )
            .child(body)
            .child(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap_2()
                    .mt(px(12.))
                    .child(cancel)
                    .child(turn_on),
            );
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(gpui_kit::hsla(0., 0., 0., 0.45)),
            )
            .child(dialog)
            .into_any_element()
    }

    /// The layer asking whether to make a lighter copy now, shown when Lighter copies is on
    /// with "Ask before making a copy" and the picked video has no copy yet.
    pub(crate) fn light_ask_layer(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(src) = self.light_ask_for.clone() else {
            return div().into_any_element();
        };
        let p = self.p;
        let name = src
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "this video".into());
        let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
        let threads = crate::state::encode_threads(cores);
        let btn = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .px(px(14.))
                .h(px(30.))
                .rounded(px(6.))
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .cursor_pointer()
                .child(label.to_string())
        };
        let not_now = btn("light-ask-no", crate::i18n::t("Not now"))
            .border_1()
            .border_color(p.border)
            .text_color(p.text)
            .hover(|s| s.bg(p.hover))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.light_ask_for = None;
                cx.notify();
            }));
        let src_yes = src.clone();
        let make = btn("light-ask-yes", crate::i18n::t("Make copy"))
            .bg(p.accent)
            .text_color(p.accent_text)
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .hover(|s| s.opacity(0.92))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.light_ask_for = None;
                this.start_light_copy(&src_yes, cx);
                cx.notify();
            }));
        let dialog = v_flex()
            .w(px(456.))
            .p(px(20.))
            .gap(px(6.))
            .rounded(px(10.))
            .border_1()
            .border_color(p.border)
            .bg(p.card_bg)
            .shadow_lg()
            .child(
                div()
                    .text_base()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .child(crate::i18n::t("Make a lighter copy?")),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(p.text_secondary)
                    .child(crate::i18n::tf(
                        "{name} has no lighter copy yet. A copy is smaller and plays in its place; the original file is never changed.",
                        &[("name", format!("{name}"))],
                    )),
            )
            .child(
                div().mt(px(8.)).text_sm().text_color(p.text_secondary).child(crate::i18n::tf(
                    "It encodes in the background at below normal priority on {threads} threads, and can take a minute. You can keep working while it runs.",
                    &[("threads", format!("{threads}"))],
                )),
            )
            .child(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap_2()
                    .mt(px(12.))
                    .child(not_now)
                    .child(make),
            );
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(gpui_kit::hsla(0., 0., 0., 0.45)),
            )
            .child(dialog)
            .into_any_element()
    }

    /// Frame-rust's drop overlay: shown while files hover the window
    /// (driven by `on_drag_move` on the root — GPUI has no drag-enter).
    /// Rendered last so it paints above everything, including the menu.
    pub(crate) fn drop_overlay_layer(&self) -> AnyElement {
        if !self.drag_hover {
            return div().into_any_element();
        }
        let p = self.p;
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(Hsla {
                h: 0.0,
                s: 0.0,
                l: 0.0,
                a: 0.45,
            })
            .child(
                v_flex()
                    .items_center()
                    .gap_2()
                    .p(px(24.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(p.border)
                    .bg(p.card_bg)
                    .child(
                        div()
                            .text_color(p.accent)
                            .child(glyph('\u{E8E5}', 28., p.accent)),
                    )
                    .child(div().text_sm().child(crate::i18n::t("Drop files or folders to import")))
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_secondary)
                            .child(crate::i18n::t("Copies the files into the library and makes posters.")),
                    ),
            )
            .into_any_element()
    }

    /// Opens (or closes) the command palette, clearing its query input
    /// so an open always starts blank (rustyfiles palette behavior).
    pub(crate) fn toggle_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette_open = !self.palette_open;
        // Open menus are drawn above everything, so also above the palette.
        self.hdr_menu = false;
        self.ctx_menu = None;
        self.palette_query.clear();
        self.palette_cursor = 0;
        self.palette_input
            .update(cx, |st, cx| st.set_value("", window, cx));
        cx.notify();
    }

    /// Launcher-style wallpaper selector (Hyprland prompt): type to
    /// refine, arrows/jk move, Enter applies, Esc dismisses. The window
    /// state before the shortcut (hidden/minimized/normal) is restored
    /// on close/apply — selector use never changes app visibility.
    fn open_selector(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.videos = scan_library();
        if self.videos.is_empty() {
            return;
        }
        self.selector_query.clear();
        self.selected = self.cursor_at(self.selected.unwrap_or(0));
        self.cursor = 0;
        self.selector = true;
        self.selector_prev = Some(win_state(window));
        // posters (frame-0 previews) may not exist yet: make them off the UI thread
        let missing: Vec<PathBuf> = self
            .videos
            .iter()
            .filter(|v| !poster_path(v).exists())
            .cloned()
            .collect();
        if !missing.is_empty() {
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .spawn(async move {
                        for v in missing {
                            let _ = poster_for(&v);
                        }
                    })
                    .await;
                let _ = this.update(cx, |_, cx| cx.notify());
            })
            .detach();
        }
        show_window(window);
        // Fit the whole screen (Noah): the selector is a picker, not a
        // settings page — zoom toggles maximized on Windows.
        // restore_win_state now un-zooms on close (WinState::Zoomed),
        // so Esc returns the window to how it was.
        window.zoom_window();
        // Focus AFTER the show/zoom settles: focusing before the window
        // is foreground is the same first-press-dead-input class as the
        // widget hover bug — arrows then never reached the handler.
        window.focus(&self.focus, cx);
        self.selector_scroll.scroll_to_item(0);
        cx.notify();
    }

    /// Filtered library indices for the launcher query (name substring).
    fn launcher_list(&self) -> Vec<usize> {
        let q = self.selector_query.to_ascii_lowercase();
        self.videos
            .iter()
            .enumerate()
            .filter(|(_, v)| {
                q.is_empty() || entry_name(v).to_ascii_lowercase().contains(&q)
            })
            .map(|(i, _)| i)
            .collect()
    }

    fn cursor_at(&self, video_idx: usize) -> Option<usize> {
        self.launcher_list().iter().position(|&i| i == video_idx)
    }

    /// Restores the pre-selector window state: the app stays as it was.
    fn restore_win_state(&mut self, window: &mut Window) {
        match self.selector_prev.take() {
            Some(WinState::Hidden) => {
                let hwnd = hwnd_of(window);
                if hwnd != 0 {
                    unsafe {
                        use windows::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_HIDE};
                        let _ = ShowWindow(
                            windows::Win32::Foundation::HWND(hwnd as *mut std::ffi::c_void),
                            SW_HIDE,
                        );
                    }
                }
            }
            Some(WinState::Minimized) => window.minimize_window(),
            // The selector zoomed us to fill the screen; put the
            // window back the way it was. zoom_window toggles on
            // Windows, and we only reach here from Zoomed.
            Some(WinState::Zoomed) => window.zoom_window(),
            Some(WinState::Normal) | None => {}
        }
    }

    fn close_selector(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.selector = false;
        self.restore_win_state(window);
        cx.notify();
    }

    /// Apply the tile at `i` and drop the selector (the switch happens behind it).
    fn choose(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if i >= self.videos.len() {
            return;
        }
        self.selected = Some(i);
        self.selector = false;
        self.restore_win_state(window);
        self.apply(cx);
    }

    fn move_cursor(&mut self, dx: i32, dy: i32, cx: &mut Context<Self>) {
        let n = self.launcher_list().len() as i32;
        if n == 0 {
            return;
        }
        // Column count derives from the window width — must match
        // render_selector's fluid math, or arrows step by a stale 3
        // while the grid shows 5 across.
        let cols_now = ((self.selector_cols_est.max(800.0) - 32.0) / 296.0).floor() as i32;
        let COLS: i32 = cols_now.clamp(2, 6);
        let cur = self.cursor as i32;
        let next = if dx != 0 {
            let row_start = (cur / COLS) * COLS;
            let row_len = (n - row_start).min(COLS);
            row_start + ((cur - row_start) + dx).rem_euclid(row_len)
        } else {
            let want = cur + dy * COLS;
            if want < 0 {
                let rows = (n + COLS - 1) / COLS;
                let last = (rows - 1) * COLS;
                last + (cur % COLS).min(n - 1 - last)
            } else if want >= n {
                cur % COLS
            } else {
                want
            }
        };
        self.cursor = next as usize;
        // Keep-alive lives in render_selector (scroll_to_item there);
        // requesting it here from the key handler raced empty bounds.
        cx.notify();
    }

    /// Sends the current settings document to the engine now (the
    /// Apply-on-Preferences path, extracted so day/night edits —
    /// whose whole effect lives engine-side in the auto-switch slot
    /// logic — take effect without hunting for Apply).
    pub(crate) fn send_engine_settings(&mut self, cx: &mut Context<Self>) {
        let settings = crate::state::engine_settings(&self.settings);
        cx.spawn(async move |this, cx| {
            let (result, now) = cx
                .background_executor()
                .spawn(async move {
                    let result = engine::set_settings(&settings).map(|_| ());
                    (result, engine::status())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Err(e) = result {
                    this.note = Some(e);
                }
                this.playing = now;
                cx.notify();
            });
        })
        .detach();
    }

    /// Rescans the library off the UI thread and swaps the result in. Used by
    /// the Wallpaper Engine connection (its toggle and the folder list): the
    /// scan walks the Steam Workshop tree and the added folders (issue #5).
    pub(crate) fn rescan_library_off_thread(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let videos = cx
                .background_executor()
                .spawn(async { crate::state::scan_library() })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.videos = videos;
                if this.selected.map(|i| i >= this.videos.len()).unwrap_or(false) {
                    this.selected = None;
                }
                if this.selected.is_none() && !this.videos.is_empty() {
                    this.selected = Some(0);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Shell integration for a seamless logon (issue #5): the first Apply turns
    /// autostart on, so after a reboot the wallpaper comes up on its own instead
    /// of a plain desktop until the studio is opened. A switch-off in the
    /// Settings pages sets `autostart_declined` and is never overridden.
    pub(crate) fn ensure_autostart_after_apply(&mut self, cx: &mut Context<Self>) {
        if self.settings.autostart_declined
            || self.startup_known == Some(true)
            || self.settings.start_with_windows
        {
            return;
        }
        self.settings.start_with_windows = true;
        save_settings(&self.settings);
        self.startup_known = Some(true);
        cx.spawn(async move |this, cx| {
            let _ = cx
                .background_executor()
                .spawn(async { engine::set_startup(true) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.playing = engine::status();
                cx.notify();
            });
        })
        .detach();
    }

    /// Plays the currently selected video now (explicit replay),
    /// whatever page the studio is on. Used when the lighter-copy
    /// switch flips: the wallpaper must visibly change source, not
    /// just the stored setting.
    pub(crate) fn replay_selected(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let Some(orig) = self.videos.get(i).cloned() else {
            return;
        };
        self.auto_light_copy(&orig, cx);
        let video =
            crate::state::playable_path(&orig, self.settings.use_light_copies);
        let path = video.to_string_lossy().into_owned();
        let settings = crate::state::engine_settings(&self.settings);
        let fit = self.fit.name().to_string();
        self.busy = Some("apply");
        cx.notify();
        cx.spawn(async move |this, cx| {
            let (result, now) = cx
                .background_executor()
                .spawn(async move {
                    let result = crate::state::poster_for(&orig)
                        .and_then(|poster| {
                            engine::play_to(&path, &poster, &fit, &settings, "")
                        })
                        .map(|_| ());
                    (result, engine::status())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                this.note = result.err();
                this.playing = now;
                cx.notify();
                this.sync_monitor_assignments(cx);
            });
        })
        .detach();
    }

    /// Lighten means "always play the light copy": when the wallpaper the
    /// user just chose has no copy yet, schedule a copy and start the
    /// encode only after the user has stopped switching wallpapers for
    /// `LIGHTEN_SETTLE`. Flipping through several wallpapers therefore
    /// encodes at most the one they land on, never a burst of encodes.
    pub(crate) fn auto_light_copy(&mut self, video: &Path, cx: &mut Context<Self>) {
        // Connected Wallpaper Engine entries play in place and are never
        // re-encoded (issue #5).
        if !crate::state::in_library(video) {
            self.lighten_pending = None;
            self.lighten_due = None;
            return;
        }
        if !self.settings.use_light_copies || crate::state::light_copy_ready(video) {
            self.lighten_pending = None;
            self.lighten_due = None;
            return;
        }
        // "Ask before making a copy": show the confirmation layer instead of starting one.
        if self.settings.lighten_ask && crate::state::media_kind(video) == "video" {
            self.lighten_pending = None;
            self.lighten_due = None;
            self.light_ask_for = Some(video.to_path_buf());
            cx.notify();
            return;
        }
        self.light_ask_for = None;
        self.lighten_pending = Some(video.to_path_buf());
        self.lighten_due = Some(
            std::time::Instant::now() + std::time::Duration::from_millis(LIGHTEN_SETTLE_MS),
        );
        cx.notify();
    }

    /// Called from the status poll: once the user has settled for
    /// `LIGHTEN_SETTLE_MS` on one wallpaper and no encode is running,
    /// start the background copy for it. A pending item that no longer
    /// matches what is playing/selected is dropped (user moved on).
    pub(crate) fn lighten_on_poll(&mut self, cx: &mut Context<Self>) {
        let Some(due) = self.lighten_due else {
            return;
        };
        if std::time::Instant::now() < due {
            return;
        }
        if self.busy.as_deref() == Some("lighten") {
            // One encode at a time; look again on the next poll.
            self.lighten_due =
                Some(std::time::Instant::now() + std::time::Duration::from_millis(600));
            return;
        }
        self.lighten_due = None;
        let Some(src) = self.lighten_pending.clone() else {
            return;
        };
        let playing_this = self
            .playing
            .as_ref()
            .map(|n| {
                let p = std::path::Path::new(&n.path);
                p == src.as_path() || p == crate::state::light_path_for(&src).as_path()
            })
            .unwrap_or(false);
        let selected_this = self
            .selected
            .and_then(|i| self.videos.get(i))
            .map(|v| v == &src)
            .unwrap_or(false);
        if !(playing_this || selected_this)
            || !self.settings.use_light_copies
            || crate::state::light_copy_ready(&src)
            || crate::state::media_kind(&src) != "video"
        {
            self.lighten_pending = None;
            return;
        }
        self.lighten_pending = None;
        self.start_light_copy(&src, cx);
    }

    /// Starts the background encode for `video` now (the settled
    /// auto-copy, after the quiet beat has passed).
    pub(crate) fn start_light_copy(&mut self, video: &Path, cx: &mut Context<Self>) {
        let src = video.to_path_buf();
        let max_w = self
            .playing
            .as_ref()
            .map(|n| n.monitors.iter().map(|m| m.1).max().unwrap_or(2560))
            .unwrap_or(2560);
        let opts = self.settings.lighten_opts(max_w);
        self.busy = Some("lighten");
        self.light_pct = Some(0);
        self.light_atom.store(0, std::sync::atomic::Ordering::Relaxed);
        let atom = self.light_atom.clone();
        self.light_ticker(cx, atom.clone());
        self.toast(crate::i18n::t("Making a lighter copy. This can take a minute…"), cx);
        cx.notify();
        let replay_src = src.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let made = (|| -> Result<PathBuf, String> {
                        let tmp = crate::state::encode_light_tmp(&src, opts, &atom)?;
                        let dst = crate::state::light_path_for(&src);
                        crate::state::publish_light_tmp(&tmp, &dst)
                    })();
                    made
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                this.light_pct = None;
                match result {
                    Ok(_) => {
                        this.toast(crate::i18n::t("Lighter copy ready"), cx);
                        // Only switch to the copy if the user is still on
                        // this wallpaper; switching them back to something
                        // they already left would undo their pick.
                        let still_playing = this
                            .playing
                            .as_ref()
                            .map(|n| {
                                let p = std::path::Path::new(&n.path);
                                p == replay_src.as_path()
                                    || p == crate::state::light_path_for(&replay_src).as_path()
                            })
                            .unwrap_or(false);
                        if still_playing {
                            this.replay_selected(cx);
                        } else {
                            cx.notify();
                        }
                    }
                    Err(e) => {
                        this.note = Some(crate::i18n::tf("Lighter copy failed: {e}", &[("e", format!("{}", e))]));
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    pub(crate) fn apply(&mut self, cx: &mut Context<Self>) {
        // On the Preferences page Apply sends the settings document itself (no video
        // change); on the Wallpaper page it plays the selected video with them.
        if self.page == layout::PAGE_PREFERENCES {
            save_settings(&self.settings);
            let settings = engine_settings(&self.settings);
            self.note = None;
            self.busy = Some("apply");
            cx.notify();
            cx.spawn(async move |this, cx| {
                let (result, now) = cx
                    .background_executor()
                    .spawn(async move {
                        let result = engine::set_settings(&settings).map(|_| ());
                        (result, engine::status())
                    })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    this.busy = None;
                    this.note = result.err();
                    if this.note.is_none() {
                        this.toast(crate::i18n::t("Settings applied"), cx);
                    }
                    this.playing = now;
                    cx.notify();
                });
            })
            .detach();
            return;
        }
        let Some(i) = self.selected else {
            self.note = Some(crate::i18n::t("Pick a video from the library first").into());
            cx.notify();
            return;
        };
        let video = self.videos[i].clone();
        // Remember this wallpaper's look (fit, speed, visual) before it plays.
        self.store_props_for_selection();
        // Lighten on: a wallpaper without a copy gets one made in the
        // background (see auto_light_copy); the play below starts on the
        // original and the copy is picked up on the next replay.
        if crate::state::media_kind(&video) == "video" {
            self.auto_light_copy(&video, cx);
        }
        // Lighter copy when opted in: play the re-encode, keep the
        // original file untouched on disk either way.
        let video = crate::state::playable_path(&video, self.settings.use_light_copies);
        let path = video.to_string_lossy().into_owned();
        let settings = engine_settings(&self.settings);
        let fit = self.fit.name().to_string();
        // TARGET picker -> engine --output (monitor device name), "" = all displays
        let output = {
            let monitors: Vec<(String, u32, u32, bool, i32, i32)> = self
                .playing
                .as_ref()
                .map(|n| n.monitors.clone())
                .unwrap_or_default();
            if self.settings.target == "primary" {
                monitors
                    .iter()
                    .find(|(_, _, _, primary, _, _)| *primary)
                    .map(|(name, _, _, _, _, _)| name.clone())
                    .unwrap_or_default()
            } else if let Some(idx) = self
                .settings
                .target
                .strip_prefix('m')
                .and_then(|s| s.parse::<usize>().ok())
            {
                monitors
                    .get(idx)
                    .map(|(name, _, _, _, _, _)| name.clone())
                    .unwrap_or_default()
            } else {
                String::new()
            }
        };
        self.note = None;
        self.busy = Some("apply");
        cx.notify();
        // Re-apply edited user properties after the web view or scene host
        // starts (the engine also keeps the last sent map, this covers a
        // fresh start).
        let web_dir = if matches!(crate::state::media_kind(&video), "web" | "scene")
            && video.is_dir()
        {
            Some(video.clone())
        } else {
            None
        };
        // Poster decode and the engine call block for seconds: keep them off the UI thread.
        let shader = state::is_shader(&video).then(|| video.clone());
        cx.spawn(async move |this, cx| {
            let (result, now) = cx
                .background_executor()
                .spawn(async move {
                    let result = poster_for(&video)
                        .and_then(|poster| engine::play_to(&path, &poster, &fit, &settings, &output))
                        .map(|_| ());
                    (result, engine::status())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                this.note = result.err();
                if this.note.is_none() {
                    this.toast(crate::i18n::t("Wallpaper applied"), cx);
                    this.ensure_autostart_after_apply(cx);
                } else if let Some((_, problem)) =
                    this.note.as_deref().and_then(|note| note.split_once("Shader: "))
                {
                    // The engine says why, for example the line of a mistake.
                    let text = crate::i18n::tf(
                        "This shader cannot be shown: {problem}",
                        &[("problem", problem.to_string())],
                    );
                    this.toast_to_read(text, cx);
                }
                if let Some(shader) = &shader {
                    this.forget_picture(shader, cx);
                }
                this.playing = now;
                cx.notify();
                this.sync_monitor_assignments(cx);
                if let Some(dir) = &web_dir {
                    this.send_web_props(dir, cx);
                }
            });
        })
        .detach();
    }

    pub(crate) fn stop(&mut self, cx: &mut Context<Self>) {
        self.note = None;
        self.busy = Some("restore");
        cx.notify();
        cx.spawn(async move |this, cx| {
            let now = cx
                .background_executor()
                .spawn(async {
                    let _ = engine::stop();
                    engine::status()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                this.toast(crate::i18n::t("Wallpaper restored"), cx);
                this.playing = now;
                cx.notify();
            });
        })
        .detach();
    }

    /// Builds the full `assign` document from `settings.monitor_assignments`:
    /// every known monitor gets its assigned wallpaper (or, when
    /// unassigned, the shared selection), the poster, the current fit and
    /// the shared settings. Empty when nothing is playing yet / no
    /// monitors are known — the caller then sends a plain `set-video`.
    pub(crate) fn monitor_assignments_doc(&self) -> Vec<serde_json::Value> {
        use serde_json::json;
        let Some(now) = self.playing.as_ref() else { return Vec::new() };
        if now.monitors.is_empty() {
            return Vec::new();
        }
        let shared = self
            .selected
            .and_then(|i| self.videos.get(i))
            .cloned()
            .unwrap_or_else(|| std::path::PathBuf::from(now.path.clone()));
        let shared = crate::state::playable_path(&shared, self.settings.use_light_copies);
        if shared.as_os_str().is_empty() {
            return Vec::new();
        }
        let settings = engine_settings(&self.settings);
        let fit = self.fit.name().to_string();
        let fit_for = |name: &str| -> String {
            self.settings
                .monitor_fits
                .get(name)
                .filter(|f| matches!(f.as_str(), "fill" | "fit" | "stretch" | "center"))
                .cloned()
                .unwrap_or_else(|| fit.clone())
        };
        now.monitors
            .iter()
            .map(|(name, _, _, _, _, _)| {
                let raw = self
                    .settings
                    .monitor_assignments
                    .get(name)
                    .cloned()
                    .unwrap_or_else(|| shared.to_string_lossy().into_owned());
                let raw = if self.settings.use_light_copies {
                    crate::state::playable_path(
                        std::path::Path::new(&raw),
                        true,
                    )
                    .to_string_lossy()
                    .into_owned()
                } else {
                    raw
                };
                // Slideshow: a "playlist:<id>" assignment rotates through
                // that playlist at its interval (engine PlaylistCursor).
                // The engine still wants a concrete path+poster (the
                // cursor's first item) alongside the playlist id.
                if let Some(pid) = raw.strip_prefix("playlist:") {
                    let lists = load_playlists();
                    if let Some(pl) = lists.iter().find(|l| l.id == pid) {
                        if let Some(first) = pl.items.first() {
                            let first = crate::state::playable_path(
                                first,
                                self.settings.use_light_copies,
                            );
                            let first_s = first.to_string_lossy().into_owned();
                            return json!({
                                "monitor": name,
                                "path": first_s.clone(),
                                "poster": poster_path_for(&first),
                                "fit": fit_for(name),
                                "settings": settings,
                                "playlist": pid,
                                "playlist_index": 0,
                            });
                        }
                    }
                }
                let poster = poster_path_for(std::path::Path::new(&raw));
                json!({
                    "monitor": name,
                    "path": raw,
                    "poster": poster,
                    "fit": fit_for(name),
                    "settings": settings,
                    "playlist": "",
                    "playlist_index": 0,
                })
            })
            .collect()
    }

    /// Sends the per-monitor assignment set when it differs from what the
    /// engine is live-running (status `configuration.assignments`).
    pub(crate) fn sync_monitor_assignments(&mut self, cx: &mut Context<Self>) {
        if self.settings.monitor_assignments.is_empty() && !self.monitor_fits_dirty {
            return;
        }
        let doc = self.monitor_assignments_doc();
        if doc.is_empty() {
            return;
        }
        let live = self
            .playing
            .as_ref()
            .map(|n| n.assignments.clone())
            .unwrap_or_default();
        let want: std::collections::BTreeMap<String, String> = doc
            .iter()
            .filter_map(|a| {
                Some((
                    a.get("monitor")?.as_str()?.to_string(),
                    a.get("path")?.as_str()?.to_string(),
                ))
            })
            .collect();
        if want == live && !self.monitor_fits_dirty {
            return;
        }
        let mode = self.settings.monitor_mode.clone();
        self.busy = Some("assign");
        cx.notify();
        cx.spawn(async move |this, cx| {
            let (result, now) = cx
                .background_executor()
                .spawn(async move {
                    let result = engine::assign_monitors(&doc, &mode).map(|_| ());
                    (result, engine::status())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                this.note = result.err();
                if this.note.is_none() {
                    this.monitor_fits_dirty = false;
                    this.toast(crate::i18n::t("Per-monitor wallpapers applied"), cx);
                }
                this.playing = now;
                cx.notify();
            });
        })
        .detach();
    }

    /// Advances the library selection by one (clamped). The header
    /// transport Prev/Next and the old sidebar row shared this math;
    /// now only the header uses it.
    pub(crate) fn step_selection(&mut self, delta: i32, cx: &mut Context<Self>) {
        if self.videos.is_empty() {
            return;
        }
        let cur = self.selected.unwrap_or(0) as i32;
        let next = (cur + delta).clamp(0, self.videos.len() as i32 - 1);
        self.selected = Some(next as usize);
        cx.notify();
    }

    pub(crate) fn toggle_pause(&mut self, cx: &mut Context<Self>) {
        let paused = self.playing.as_ref().map(|p| p.paused).unwrap_or(false);
        self.busy = Some("pause");
        cx.notify();
        cx.spawn(async move |this, cx| {
            let now = cx
                .background_executor()
                .spawn(async move {
                    if paused {
                        let _ = engine::resume();
                    } else {
                        let _ = engine::pause();
                    }
                    engine::status()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                this.toast(if paused { crate::i18n::t("Wallpaper resumed") } else { crate::i18n::t("Wallpaper paused") }, cx);
                this.playing = now;
                cx.notify();
            });
        })
        .detach();
    }

    /// Frame-rust transport verbs, wired to the same engine calls the
    /// header uses so the header glyphs, the live pill and Space all
    /// share one path. Mute flips the studio's `audio_muted` setting and
    /// re-sends the document (the engine's `audio` block owns it); Next
    /// is the engine's `--next` verb (playlist rotation step).
    pub(crate) fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        self.settings.audio_muted = !self.settings.audio_muted;
        save_settings(&self.settings);
        let settings = engine_settings(&self.settings);
        self.busy = Some("mute");
        cx.notify();
        cx.spawn(async move |this, cx| {
            let now = cx
                .background_executor()
                .spawn(async move {
                    let _ = engine::set_settings(&settings);
                    engine::status()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                this.toast(
                    if this.settings.audio_muted {
                        crate::i18n::t("Wallpaper muted")
                    } else {
                        crate::i18n::t("Wallpaper audio on")
                    },
                    cx,
                );
                this.playing = now;
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn next_wallpaper(&mut self, cx: &mut Context<Self>) {
        self.busy = Some("next");
        cx.notify();
        cx.spawn(async move |this, cx| {
            let now = cx
                .background_executor()
                .spawn(async move {
                    let _ = engine::next();
                    engine::status()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                this.playing = now;
                cx.notify();
            });
        })
        .detach();
    }

    /// Toggles the user star on a library path (`favorites.json`).
    pub(crate) fn toggle_favorite(&mut self, path: &Path, cx: &mut Context<Self>) {
        if let Some(pos) = self.favorites.iter().position(|p| p == path) {
            self.favorites.remove(pos);
            self.toast(crate::i18n::t("Removed from Favorites"), cx);
        } else {
            self.favorites.push(path.to_path_buf());
            self.toast(crate::i18n::t("Added to Favorites"), cx);
        }
        state::save_favorite_paths(&self.favorites);
        cx.notify();
    }

    pub(crate) fn is_favorite(&self, path: &Path) -> bool {
        self.favorites.iter().any(|p| p == path)
    }

    /// Applies a quality preset: fps cap + visual vector into Settings,
    /// persisted at once; the header Apply (or a playing re-apply) is
    /// what reaches the engine, exactly like every other setting here.
    /// Frame-rust's display-mode pivot values mapped to the engine's
    /// `monitor_mode` spellings (`per-monitor` | `duplicate` | `span`).
    pub(crate) fn set_display_mode(&mut self, mode: &str, cx: &mut Context<Self>) {
        self.settings.monitor_mode = mode.to_string();
        save_settings(&self.settings);
        let mode = mode.to_string();
        // A mode change can make the engine restart its media domain;
        // show busy until the reply lands instead of looking frozen.
        self.busy = Some("mode");
        cx.notify();
        cx.spawn(async move |this, cx| {
            let _ = cx
                .background_executor()
                .spawn(async move { engine::set_monitor_mode(&mode) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn apply_quality_preset(&mut self, name: &str, cx: &mut Context<Self>) {
        let preset = state::quality_preset(name);
        self.settings.quality_preset = preset.name.to_string();
        self.settings.max_fps = preset.fps;
        self.settings.visual = preset.visual;
        self.settings.render_scale_pct = preset.render_scale_pct;
        self.settings.battery_fps_cap = preset.battery_fps_cap;
        self.settings.buffered_frames = preset.buffered_frames;
        self.settings.preload_neighbors = preset.preload_neighbors;
        save_settings(&self.settings);
        self.toast(crate::i18n::tf("Quality preset: {name}", &[("name", crate::i18n::t(&preset.label).to_string())]), cx);
        cx.notify();
    }

    /// Writes the studio setup (settings, widget layouts, playlists,
    /// favorites, library file names) to the setup file. Media stays put.
    pub(crate) fn export_setup(&self) -> Result<String, String> {
        let files: Vec<String> = self
            .videos
            .iter()
            .filter_map(|v| v.file_name().map(|n| n.to_string_lossy().into_owned()))
            .collect();
        write_setup_file(&self.settings, &files)
    }

    /// Reads the setup file back and applies it to the live studio: settings
    /// replace the current ones (the look takes effect at once through the
    /// same setters the Preferences controls use), widget layouts, playlists
    /// and favorites are reloaded, and the count of library files the backup
    /// names that are missing here is reported.
    pub(crate) fn import_setup(&mut self, cx: &mut Context<Self>) -> Result<String, String> {
        let (settings, missing) = read_setup_file()?;
        self.settings = settings;
        if let Some(rgb) = crate::state::parse_hex_color(&self.settings.accent_color) {
            if self.look.accent_base != rgb {
                self.set_accent_color(rgb, cx);
            }
        }
        let fam = self.settings.font_family.clone();
        if !self.look.font_family.eq_ignore_ascii_case(&fam) {
            self.set_font_family(fam, cx);
        }
        let pct = self.settings.text_percent;
        if self.look.text_px != crate::state::rem_for_percent(pct) {
            self.set_text_percent(pct, cx);
        }
        self.widget_profiles = load_widget_profiles();
        self.widget_edit = WidgetLayoutKey::General;
        self.widgets_cfg = Some(self.widget_profiles.general.clone());
        self.widget_sel = None;
        self.last_engine_doc = None;
        self.playlists = load_playlists();
        self.playlist_sel = None;
        self.favorites = state::favorite_paths();
        self.props_slider_sync = true;
        Ok(setup_summary(missing))
    }

    /// Frame-rust's "Reset Properties": drops the selected wallpaper's
    /// stored look (wallpaper-props.json: fit, speed, visual) and returns
    /// those to the engine-neutral defaults.
    pub(crate) fn reset_wallpaper_props(&mut self, cx: &mut Context<Self>) {
        self.settings.visual = [0.0; 5];
        self.settings.speed = 1.0;
        self.fit = Fit::Fill;
        if let Some(key) = self.props_key_for_selection() {
            self.wallpaper_props.remove(&key);
            crate::state::save_wallpaper_props(&self.wallpaper_props);
        }
        self.settings.quality_preset = "high".into();
        save_settings(&self.settings);
        self.toast(crate::i18n::t("Properties reset"), cx);
        cx.notify();
    }

    /// Removes a library entry: the file + its poster leave the disk,
    /// the star leaves with it, and the library rescans. The caller
    /// (context menu) confirms first — this is the destructive verb.
    pub(crate) fn remove_from_library(&mut self, path: &Path, cx: &mut Context<Self>) {
        // A connected Wallpaper Engine entry belongs to Steam and Wallpaper
        // Engine: removing it here only hides it from the list (issue #5).
        if !crate::state::in_library(path) {
            crate::state::hide_we_entry(path);
            self.refresh(cx);
            self.toast(
                crate::i18n::t("Wallpaper Engine keeps this one; remove it there instead."),
                cx,
            );
            cx.notify();
            return;
        }
        if path.is_dir() {
            let _ = std::fs::remove_dir_all(path);
        } else if let Some(folder) = state::shader_folder(path) {
            // The shader and its helpers.
            let _ = std::fs::remove_dir_all(folder);
        } else {
            let _ = std::fs::remove_file(path);
        }
        match crate::state::media_kind(path) {
            "video" => {
                let _ = std::fs::remove_file(poster_path(path));
                // The light copy belongs to this wallpaper; it goes with it.
                let _ = std::fs::remove_file(crate::state::light_path_for(path));
            }
            "web" | "scene" => {
                // The generated globe poster; a project's own preview left
                // with its folder.
                let _ = std::fs::remove_file(crate::state::poster_path(path));
            }
            _ => {}
        }
        if let Some(pos) = self.favorites.iter().position(|p| p == path) {
            self.favorites.remove(pos);
            state::save_favorite_paths(&self.favorites);
        }
        self.refresh(cx);
        self.toast(crate::i18n::t("Removed from library"), cx);
        cx.notify();
    }

    /// Stores a CRF slider value into the codec it belongs to (0 H.264,
    /// 1 HEVC, 2 AV1).
    pub(crate) fn set_lighten_crf(&mut self, codec_index: usize, crf: u32) {
        match codec_index {
            1 => self.settings.lighten_crf_hevc = crf,
            2 => self.settings.lighten_crf_av1 = crf,
            _ => self.settings.lighten_crf_h264 = crf,
        }
    }

    /// One of the simple Lighten presets: sets every encoder knob so the
    /// user does not have to pick codec/CRF/width by hand. The advanced
    /// controls then show the values the preset chose and can still be
    /// adjusted ("custom").
    pub(crate) fn apply_lighten_preset(&mut self, preset: &str) {
        let s = &mut self.settings;
        s.lighten_audio = "keep".into();
        s.lighten_denoise = false;
        s.lighten_ten_bit = false;
        s.lighten_tune_animation = true;
        s.lighten_width = "screen".into();
        match preset {
            "compatible" => {
                s.lighten_codec = "h264".into();
                s.lighten_crf_h264 = 20;
                s.lighten_speed = "balanced".into();
                s.lighten_fps = "source".into();
            }
            "small" => {
                s.lighten_codec = "hevc".into();
                s.lighten_crf_hevc = 24;
                s.lighten_speed = "balanced".into();
                s.lighten_fps = "source".into();
            }
            "smallest" => {
                s.lighten_codec = "hevc".into();
                s.lighten_crf_hevc = 26;
                s.lighten_speed = "smaller".into();
                s.lighten_fps = "30".into();
            }
            // "custom" is a display state, not a click target.
            _ => return,
        }
        self.lighten_sliders_sync = true;
    }

    /// Keeps the Lighten progress bar live: ffmpeg runs on a background
    /// thread and this copies its percent into the window every 150 ms
    /// while the job is running (busy == "lighten").
    pub(crate) fn light_ticker(
        &mut self,
        cx: &mut Context<Self>,
        atom: Arc<std::sync::atomic::AtomicU32>,
    ) {
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(150)).await;
            let alive = this.update(cx, |this, cx| {
                if this.busy != Some("lighten") {
                    return false;
                }
                let pct = atom.load(std::sync::atomic::Ordering::Relaxed);
                if this.light_pct != Some(pct) {
                    this.light_pct = Some(pct);
                    cx.notify();
                }
                true
            });
            if !matches!(alive, Ok(true)) {
                break;
            }
        })
        .detach();
    }

    /// The Lighten progress card (bottom-right): stays up for the whole
    /// encode so the work has a visible home after the toast expires.
    pub(crate) fn light_progress_layer(&self) -> AnyElement {
        let Some(pct) = self.light_pct else {
            return div().into_any_element();
        };
        let p = self.p;
        let pct = pct.min(100);
        let track = 280.0_f32;
        let fill = px(track * pct as f32 / 100.0);
        div()
            .absolute()
            .right(px(16.))
            .bottom(px(16.))
            .w(px(320.))
            .rounded(px(8.))
            .border_1()
            .border_color(p.divider)
            .bg(p.card_bg)
            .shadow_lg()
            .px_3()
            .py_2()
            .child(
                v_flex().w_full().gap_2().child(
                    h_flex()
                        .w_full()
                        .gap_3()
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .text_sm()
                                .text_color(p.text)
                                .child(crate::i18n::t("Making a lighter copy")),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(p.text_secondary)
                                .child(format!("{pct}%")),
                        ),
                )
                .child(
                    div()
                        .w(px(track))
                        .h(px(4.))
                        .rounded_full()
                        .bg(p.tile_bg)
                        .child(div().h_full().w(fill).rounded_full().bg(p.accent)),
                ),
            )
            .into_any_element()
    }

    /// Encode a lighter copy of `video` (screen-sized, 1 reference
    /// frame) beside the library in `library/light/`. The original
    /// file is never touched. Runs on the background executor; the
    /// toast reports the saved size ratio when it lands.
    pub(crate) fn make_light_for(&mut self, video: &Path, cx: &mut Context<Self>) {
        let src = video.to_path_buf();
        let max_w = self
            .playing
            .as_ref()
            .map(|n| n.monitors.iter().map(|m| m.1).max().unwrap_or(2560))
            .unwrap_or(2560);
        // If this wallpaper's light copy is the one PLAYING, the
        // engine holds it open and Windows will not replace it
        // (Permission denied — hit for real, exit 0xFFFFFFF3).
        // Measured: the lock does NOT release on a wallpaper
        // switch (MF keeps the old source open), only when the
        // engine stops. So the sequence is: encode to temp (no
        // lock needed), stop the engine, publish the rename, then
        // restart on the new light copy. One brief blink at
        // publish; the encode itself never touches the live file.
        let was_playing_light = self.settings.use_light_copies
            && self
                .playing
                .as_ref()
                .map(|n| {
                    std::path::Path::new(&n.path)
                        == crate::state::light_path_for(&src).as_path()
                })
                .unwrap_or(false);
        let opts = self.settings.lighten_opts(max_w);
        self.busy = Some("lighten");
        self.light_pct = Some(0);
        self.light_atom.store(0, std::sync::atomic::Ordering::Relaxed);
        let atom = self.light_atom.clone();
        self.light_ticker(cx, atom.clone());
        self.toast(crate::i18n::t("Making a lighter copy. This can take a minute…"), cx);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let before = std::fs::metadata(&src).map(|m| m.len()).unwrap_or(0);
                    let made = (|| -> Result<PathBuf, String> {
                        let tmp = crate::state::encode_light_tmp(&src, opts, &atom)?;
                        let dst = crate::state::light_path_for(&src);
                        if was_playing_light {
                            // Stop releases the file lock (measured);
                            // publish, then restart on the new copy.
                            let _ = engine::stop();
                            let published = crate::state::publish_light_tmp(&tmp, &dst);
                            let poster =
                                crate::state::poster_for(&src).unwrap_or_default();
                            let _ = engine::play_to(
                                &published
                                    .as_ref()
                                    .unwrap_or(&dst)
                                    .to_string_lossy(),
                                &poster,
                                "fill",
                                &serde_json::json!({}),
                                "",
                            );
                            published
                        } else {
                            crate::state::publish_light_tmp(&tmp, &dst)
                        }
                    })();
                    let after = made
                        .as_ref()
                        .ok()
                        .and_then(|p| std::fs::metadata(p).ok())
                        .map(|m| m.len())
                        .unwrap_or(0);
                    (made, before, after)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                this.light_pct = None;
                match result {
                    (Ok(_), before, after) if after > 0 => {
                        let pct = if before > 0 { after * 100 / before.max(1) } else { 0 };
                        this.toast(
                            &crate::i18n::tf(
                                "Lighter copy saved ({pct}% of original size)",
                                &[("pct", pct.to_string())],
                            ),
                            cx,
                        );
                    }
                    (Err(e), _, _) => this.toast(&crate::i18n::tf("Lighter copy failed: {e}", &[("e", e.to_string())]), cx),
                    _ => this.toast(crate::i18n::t("Lighter copy failed"), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Copies the wallpaper's full path (frame-rust's "Copy ID" —
    /// RW wallpapers have no workshop IDs, the path is the identity).
    pub(crate) fn copy_wallpaper_path(&mut self, path: &Path, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(
            path.to_string_lossy().into_owned(),
        ));
        self.toast(crate::i18n::t("Copied path"), cx);
        cx.notify();
    }

    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        self.videos = scan_library();
        self.recent_paths = recent_paths();
        if self.selected.map(|i| i >= self.videos.len()).unwrap_or(false) {
            self.selected = None;
        }
        if self.selected.is_none() && !self.videos.is_empty() {
            self.selected = Some(0);
        }
        // The engine draws the pictures of new and changed shaders, in the background.
        let shaders: Vec<PathBuf> =
            self.videos.iter().filter(|v| state::is_shader(v)).cloned().collect();
        if !shaders.is_empty() {
            cx.spawn(async move |this, cx| {
                let drawn: Vec<PathBuf> = cx
                    .background_executor()
                    .spawn(async move {
                        shaders
                            .into_iter()
                            .filter(|shader| {
                                state::shader_poster_is_old(shader) && poster_for(shader).is_ok()
                            })
                            .collect()
                    })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    for shader in drawn {
                        this.forget_picture(&shader, cx);
                    }
                });
            })
            .detach();
        }
        cx.notify();
    }

    /// Copies dropped media files (or files inside dropped folders) into the library,
    /// then Poster-generate + rescan off the UI thread.
    fn import_paths<'a>(&mut self, paths: impl Iterator<Item = &'a PathBuf>, cx: &mut Context<Self>) {
        let mut files: Vec<PathBuf> = Vec::new();
        for p in paths {
            if p.is_dir() {
                if state::is_web_project_dir(p) || state::is_scene_project_dir(p) {
                    // A Wallpaper Engine web or scene project is imported whole.
                    files.push(p.clone());
                } else if let Ok(rd) = std::fs::read_dir(p) {
                    for e in rd.flatten() {
                        let path = e.path();
                        if state::is_library_entry(&path) {
                            files.push(path);
                        }
                    }
                }
            } else if state::is_library_media(p) {
                files.push(p.clone());
            }
        }
        if files.is_empty() {
            return;
        }
        let dest = library_dir();
        cx.spawn(async move |this, cx| {
            let (copied, shaders) = cx
                .background_executor()
                .spawn(async move {
                    let mut n = 0;
                    let mut shaders = Vec::new();
                    state::without_helpers(&mut files);
                    for f in &files {
                        let Some(name) = f.file_name() else { continue };
                        let target = dest.join(name);
                        // already in the library? then it's imported already
                        let same = std::fs::canonicalize(f).ok() == std::fs::canonicalize(&target).ok()
                            && target.exists();
                        if !same {
                            if state::is_shader(f) {
                                if let Ok(target) = state::copy_shader(f, &dest) {
                                    n += 1;
                                    // The copy keeps its old date, so the picture of a shader it
                                    // replaces would look new enough.
                                    let _ = std::fs::remove_file(poster_path(&target));
                                    let _ = poster_for(&target);
                                    shaders.push(target);
                                }
                                continue;
                            }
                            if f.is_dir() {
                                if state::copy_dir_all(f, &target).is_ok() {
                                    n += 1;
                                }
                            } else if std::fs::copy(f, &target).is_ok() {
                                n += 1;
                            }
                        }
                        let _ = poster_for(&target);
                    }
                    (n, shaders)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                for shader in &shaders {
                    this.forget_picture(shader, cx);
                }
                this.note = if copied > 0 {
                    Some(crate::i18n::tf(
                        "Imported {copied} wallpaper{plural}",
                        &[("copied", copied.to_string()), ("plural", if copied == 1 { String::new() } else { "s".into() })],
                    ))
                } else {
                    Some(crate::i18n::t("Already in your library").into())
                };
                this.refresh(cx);
            });
        })
        .detach();
    }

    /// Syncs the three playlist form fields (interval/shuffle/loop) from the selected
    /// playlist, or defaults for a new one.
    /// What the library shows when it has nothing to draw: an empty library
    /// invites a drop and names the way in; a filter that matches nothing
    /// says so instead of leaving a blank pane.
    fn library_empty_state(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.p;
        let library_empty = self.videos.is_empty();
        let mut col = v_flex()
            .w_full()
            .items_center()
            .justify_center()
            .gap_2()
            .py(px(56.))
            .child(
                div()
                    .text_sm()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .child(if library_empty { crate::i18n::t("Nothing here yet") } else { crate::i18n::t("Nothing matches") }),
            )
            .child(
                div()
                    .max_w(px(360.))
                    .text_xs()
                    .text_color(p.text_secondary)
                    .child(if library_empty {
                        crate::i18n::t("Drop a video, GIF, image, web page or scene folder on this window. It is copied into the library and shows up here.")
                    } else {
                        crate::i18n::t("Try another search, or clear the filter.")
                    }),
            );
        if library_empty {
            col = col.child(Self::card_button(
                &p,
                "empty-open-library",
                crate::i18n::t("Open library folder").into(),
                cx,
                |this, cx| {
                    open_folder(&library_dir());
                    this.refresh(cx);
                },
            ));
        }
        col.into_any_element()
    }

    fn playlist_sync_form(&mut self) {
        if let Some(pl) = self.playlist_sel.and_then(|i| self.playlists.get(i)) {
            self.playlist_secs = pl.seconds;
            self.playlist_shuffle = pl.shuffle;
            self.playlist_looped = pl.looped;
        }
    }

    /// The wallpaper selector overlay: poster grid, keyboard navigation.
    fn render_selector(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.p;
        let fg = p.text;
        let muted = p.text_secondary;
        let border = p.divider;
        let accent = p.accent;
        let hover = p.hover;

        let list = self.launcher_list();
        let n = list.len();
        if self.cursor >= n {
            self.cursor = n.saturating_sub(1);
        }
        // Fluid grid (Noah: "not fit for the whole screen and only 3
        // horizontally"): the old grid was a hard-coded 3 columns of
        // fixed 284px tiles in a window nobody had made full-screen.
        // Columns now derive from the live viewport (target tile
        // ~284px, gap 12, padding 16), tiles flex to fill, and
        // open_selector zooms the window so the grid owns the screen.
        let vp = window.viewport_size();
        let vp_w = f32::from(vp.width);
        let vp_h = f32::from(vp.height);
        let cols: usize = (((vp_w - 32.0) / 296.0).floor() as i32).clamp(2, 6) as usize;
        let tile_w = ((vp_w - 32.0) - (cols as f32 - 1.0) * 12.0) / cols as f32;
        let tile_h = (tile_w * 9.0 / 16.0).clamp(90.0, 320.0);
        self.selector_cols_est = vp_w;
        let cursor_row = self.cursor / cols;
        // Keep-alive, render-time (the gpui-component pattern):
        // scroll_to_item only consumes the request in paint, using
        // *this* frame's bounds; requesting it in the key handler
        // raced an empty child_bounds and silently did nothing —
        // which is why "down" still didn't go down after the first
        // fix. Anchor here on every render; visible rows are a no-op.
        self.selector_scroll.scroll_to_item(cursor_row);
        let _ = vp_h;
        // Frame-rust tiles, selector edition: full-bleed poster, scrim
        // title at the bottom (name + playing dot), accent ring on the
        // cursor tile, selection wash on the playing tile. The rows
        // themselves get ids so scroll_to_item can find them (gpui only
        // scrolls to named children — the old grid had none, which is
        // why arrows moved an invisible cursor and the view never moved).
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut i = 0;
        while i < n {
            let row_idx = i / cols;
            let row: Vec<AnyElement> = (i..(i + cols).min(n))
                .map(|pos| {
                    let k = list[pos];
                    let video = self.videos[k].clone();
                    let name = entry_name(&video);
                    let poster = poster_path(&video);
                    let has_poster = poster.exists();
                    let picked = self.cursor == pos;
                    let playing = self.selected == Some(k);
                    v_flex()
                        .id(("tile", pos))
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .child(
                            div()
                                .id(("sel-tile", pos))
                                .relative()
                                .w_full()
                                .h(px(tile_h))
                                .rounded(px(8.))
                                .overflow_hidden()
                                .bg(p.tile_bg)
                                .border_2()
                                .border_color(if picked {
                                    accent
                                } else if playing {
                                    p.selection_border
                                } else {
                                    border
                                })
                                .when(picked, |d| d.shadow_sm())
                                .when(playing, |d| d.bg(p.selection))
                                .hover(|d| d.border_color(accent))
                                .when(has_poster, |d| {
                                    d.child(
                                        img(
                                            state::animated_thumb_if_exists(&video)
                                                .unwrap_or_else(|| poster.clone()),
                                        )
                                        .w_full()
                                        .h_full()
                                        .object_fit(ObjectFit::Cover),
                                    )
                                })
                                .when(!has_poster, |d| {
                                    d.child(
                                        div()
                                            .absolute()
                                            .inset_0()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_xs()
                                            .text_color(muted)
                                            .child(name.clone()),
                                    )
                                })
                                .child(
                                    // scrim footer: name + playing state
                                    div()
                                        .absolute()
                                        .left_0()
                                        .right_0()
                                        .bottom_0()
                                        .h(px(30.))
                                        .bg(linear_gradient(
                                            180.,
                                            linear_color_stop(
                                                Hsla { h: 0.0, s: 0.0, l: 0.0, a: 0.0 },
                                                0.,
                                            ),
                                            linear_color_stop(
                                                Hsla { h: 0.0, s: 0.0, l: 0.0, a: 0.92 },
                                                1.,
                                            ),
                                        ))
                                        .flex()
                                        .items_end()
                                        .gap_1()
                                        .px_2()
                                        .pb_1()
                                        .when(playing, |d| {
                                            d.child(
                                                div()
                                                    .w(px(6.))
                                                    .h(px(6.))
                                                    .flex_none()
                                                    .rounded_full()
                                                    .mb(px(3.))
                                                    .bg(accent),
                                            )
                                        })
                                        .child(
                                            div()
                                                .id(("sel-name", pos))
                                                .text_xs()
                                                .text_color(gpui_kit::hsla(0., 0., 1., 1.))
                                                .truncate()
                                                .tooltip(crate::ui::tip::tip(&p, name.clone()))
                                                .child(crate::state::middle_truncate(&name, 34)),
                                        ),
                                ),
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.choose(k, window, cx)))
                        .into_any_element()
                })
                .collect();
            rows.push(
                h_flex()
                    .id(("sel-row", row_idx))
                    .gap_3()
                    .children(row)
                    .into_any_element(),
            );
            i += cols;
        }

        let selector_body = v_flex()
            .size_full()
            .bg(p.window_bg)
            .text_color(fg)
            .track_focus(&self.focus)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus, cx);
                }),
            )
            .on_key_down(cx.listener(
                |this, ev: &KeyDownEvent, window, cx| {
                    match ev.keystroke.key.as_str() {
                        "escape" => this.close_selector(window, cx),
                        "enter" => {
                            let list = this.launcher_list();
                            if let Some(&vi) = list.get(this.cursor) {
                                this.choose(vi, window, cx);
                            }
                        }
                        "left" => this.move_cursor(-1, 0, cx),
                        "right" | "tab" => this.move_cursor(1, 0, cx),
                        "up" => this.move_cursor(0, -1, cx),
                        "down" => this.move_cursor(0, 1, cx),
                        "backspace" => {
                            this.selector_query.pop();
                            this.cursor = 0;
                            cx.notify();
                        }
                        "delete" => {
                            this.selector_query.clear();
                            this.cursor = 0;
                            cx.notify();
                        }
                        k if k.len() == 1
                            && !ev.keystroke.modifiers.control
                            && !ev.keystroke.modifiers.alt
                            && !ev.keystroke.modifiers.platform =>
                        {
                            // j/k navigate; any other printable refines.
                            match k {
                                "j" => this.move_cursor(0, 1, cx),
                                "k" => this.move_cursor(0, -1, cx),
                                _ => {
                                    this.selector_query.push_str(k);
                                    this.cursor = 0;
                                    cx.notify();
                                }
                            }
                        }
                        _ => {}
                    }
                },
            ))
            .child(
                h_flex()
                    .w_full()
                    .px_4()
                    .py_3()
                    .items_center()
                    .justify_between()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .child({
                                let tile = div()
                                    .w(px(24.))
                                    .h(px(24.))
                                    .flex_none()
                                    .rounded(px(6.))
                                    .overflow_hidden();
                                match brand::mark_small(self.look.accent_base) {
                                    Some(mark) => tile.child(
                                        img(mark).w_full().h_full().object_fit(ObjectFit::Contain),
                                    ),
                                    None => tile
                                        .bg(accent)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_xs()
                                        .text_color(p.accent_text)
                                        .child("R"),
                                }
                            })
                            .child(div().text_base().child(crate::i18n::t("Wallpapers")))
                            .child(
                                // The live filter query as an actual
                                // field: the old header printed the typed
                                // keys as a muted hint, which read as a
                                // label, not a search box. Type-to-filter
                                // still works on the body; this shows it.
                                div()
                                    .w(px(220.))
                                    .rounded(px(6.))
                                    .bg(p.tile_bg)
                                    .border_1()
                                    .border_color(p.border)
                                    .px_3()
                                    .py_1()
                                    .text_sm()
                                    .when(self.selector_query.is_empty(), |d| {
                                        d.text_color(p.text_tertiary)
                                            .child(crate::i18n::tf(
                                                "Search wallpapers · {key}",
                                                &[("key", format!("{}", hotkey::LABEL))],
                                            ))
                                    })
                                    .when(!self.selector_query.is_empty(), |d| {
                                        d.text_color(fg).child(crate::i18n::tf(
                                            "{query} · {n} shown",
                                            &[("query", self.selector_query.clone()), ("n", n.to_string())],
                                        ))
                                    }),
                            )
                            // one artwork: the accent-recolored mark; the
                            // "Wallpapers" text beside it is live text
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(crate::i18n::tf(
                                "{n} of {total} · ↑↓←→/jk · Enter ⏎ · Esc",
                                &[("n", n.to_string()), ("total", self.videos.len().to_string())],
                            )),
                    ),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .child(
                        v_flex()
                            .id("selector-grid")
                            .relative()
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.selector_scroll)
                            .px_4()
                            .pb_4()
                            .gap_3()
                            .children(rows),
                    )
                    .child(
                        Scrollbar::vertical(&self.selector_scroll)
                            .id("selector-scrollbar")
                            .mode(ScrollbarMode::Scrolling),
                    ),
            )
            .into_any_element();
        if self.animations() {
            div()
                .size_full()
                .child(selector_body)
                .with_animation(
                    "selector-in",
                    Animation::new(Duration::from_millis(motion::ENTRANCE_MS))
                        .with_easing(motion::ease_out_quint()),
                    |el, t| el.opacity(t).mt(px(10.0 * (1.0 - t))),
                )
                .into_any_element()
        } else {
            selector_body
        }
    }
}

impl Render for Studio {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Files that leave the window, or a drag that is cancelled, end here without a mouse-up.
        if !cx.has_active_drag() {
            self.drag_hover = false;
        }
        if let Some(dir) = self.web_prop_send.take() {
            self.send_web_props(&dir, cx);
        }
        if let Some((ox, oy, nx, ny)) = self.widget_field_sync.take() {
            // Only overwrite a field the user is not mid-typing in: its
            // text still equals the value adoption replaced.
            if self.widget_x_state.read(cx).value() == ox.to_string() {
                self.widget_x_state
                    .update(cx, |st, cx| st.set_value(&nx.to_string(), window, cx));
            }
            if self.widget_y_state.read(cx).value() == oy.to_string() {
                self.widget_y_state
                    .update(cx, |st, cx| st.set_value(&ny.to_string(), window, cx));
            }
        }
        if self.lighten_sliders_sync {
            self.lighten_sliders_sync = false;
            let crfs = [
                self.settings.lighten_crf_h264,
                self.settings.lighten_crf_hevc,
                self.settings.lighten_crf_av1,
            ];
            for (i, st) in self.lighten_crf_sliders.iter().enumerate() {
                let v = crfs[i] as f32;
                st.update(cx, |st, cx| {
                    let _ = st.set_value(SliderValue::Single(v), window, cx);
                });
            }
        }
        if self.props_slider_sync {
            self.props_slider_sync = false;
            let speed = self.settings.speed as f32;
            self.speed_slider.update(cx, |st, cx| {
                let _ = st.set_value(SliderValue::Single(speed), window, cx);
            });
            let visuals: Vec<f32> = self.settings.visual.iter().map(|&v| v as f32).collect();
            for (i, st) in self.visual_sliders.iter().enumerate() {
                let v = visuals.get(i).copied().unwrap_or(0.0);
                st.update(cx, |st, cx| {
                    let _ = st.set_value(SliderValue::Single(v), window, cx);
                });
            }
        }
        self.apply_motion_gate(cx);
        // text size: rem base + the resolved family on the root text style
        window.set_rem_size(px(self.look.text_px));
        if self.look.glass && !self.glass_started {
            self.glass_started = true;
            self.start_glass(window, cx);
        }
        if self.selector {
            return self.render_selector(window, cx);
        }

        let p = self.p;
        let fg = p.text;
        let muted = p.text_secondary;
        let faint = p.text_tertiary;
        let border = p.divider;
        let accent = p.accent;
        let hover = p.hover;
        let sel = p.selection;

        // Flex shell (2026-12-21): the vendored rect table
        // (`layout::layout`) no longer places the studio's chrome — the
        // sidebar and columns are flex panes that breathe with
        // the window instead of clipping at one size. `sc` survives only
        // for the flow pages' right-pane widths (`sc.right.w`) and the
        // sidebar/inspector widths.
        let vp = window.viewport_size();
        let w = f32::from(vp.width);
        let h = f32::from(vp.height);
        let sc = layout::layout(w, (h - 34.0).max(200.0), self.page, self.inspector_tab);

        let on_library = self.page == layout::PAGE_WALLPAPER;
        let sel_video = if on_library {
            self.selected.and_then(|i| self.videos.get(i)).cloned()
        } else {
            None
        };
        let sel_name = sel_video
            .as_ref()
            .map(|v| entry_name(v))
            .unwrap_or_default();
        let sel_poster = if on_library {
            sel_video.as_ref().map(|v| poster_path(v))
        } else {
            None
        };
        let sel_size = sel_video
            .as_ref()
            .and_then(|v| v.metadata().ok())
            .map(|m| m.len() as f64 / 1_048_576.0)
            .unwrap_or(0.0);
        let sel_ext = sel_video
            .as_ref()
            .and_then(|v| v.extension())
            .map(|e| e.to_string_lossy().to_uppercase())
            .unwrap_or_default();

        // ---------- library filtering/sort (unchanged logic) ----------
        let query = self
            .search_state
            .read(cx)
            .value()
            .trim()
            .to_ascii_lowercase();
        let playing_path = self
            .playing
            .as_ref()
            .filter(|pl| pl.active())
            .map(|pl| PathBuf::from(pl.path.clone()));
        let mut visible: Vec<usize> = self
            .videos
            .iter()
            .enumerate()
            .filter(|(_, v)| {
                let name = entry_name(v).to_lowercase();
                if !query.is_empty() && !name.contains(&query) {
                    return false;
                }
                // Frame-rust filter semantics: the pill picks the set
                // (All / Favorites-stars / Recent / Now playing); the
                // drawer checkboxes stack on top. RW wallpapers are all
                // local videos today, so audio/media/customizable have
                // no true signal yet — they read the honest local faces:
                // audio = has an audio stream flag in status, media =
                // known video kind, customizable = has a poster (a
                // generated, inspectable entry).
                if self.filter_audio_only {
                    let has_audio = self
                        .playing
                        .as_ref()
                        .filter(|pl| pl.active() && pl.path == v.to_string_lossy())
                        .map(|_| true)
                        .unwrap_or(false);
                    if !has_audio && playing_path.is_some() {
                        return false;
                    }
                }
                if self.filter_media_only && state::library_kind(v) != "Video" {
                    return false;
                }
                if self.filter_custom_only && !poster_path(v).exists() {
                    // customizable = an entry the studio has made its own
                    // (poster generated); fresh imports without one hide.
                    if self.filter_custom_only {
                        return false;
                    }
                }
                match self.filter_mode {
                    1 => self.favorites.contains(v),
                    2 => self.recent_paths.contains(v),
                    3 => playing_path.as_ref().is_some_and(|pp| pp == *v),
                    _ => true,
                }
            })
            .map(|(i, _)| i)
            .collect();
        match self.sort_mode {
            1 => visible.sort_by(|&a, &b| {
                let na = entry_name(&self.videos[a]).to_lowercase();
                let nb = entry_name(&self.videos[b]).to_lowercase();
                na.cmp(&nb)
            }),
            2 => visible.sort_by_key(|&i| {
                std::cmp::Reverse(
                    self.videos[i].metadata().map(|m| m.len()).unwrap_or(0),
                )
            }),
            _ => {}
        }
        // Gliding selection capsule (rustyfiles liquid `Glide`): one
        // capsule behind the selected row, aimed at it every frame; a
        // scroll or a sort/filter change jumps it instead of gliding
        // across the list. Grid tiles carry their own selection bg, so
        // the capsule is list-mode only.
        let scroll_y = f32::from(self.library_scroll.offset().y);
        let sel_pos = self.selected.and_then(|sel| visible.iter().position(|&v| v == sel));
        let capsule_top: Option<f32> = if self.settings.library_grid {
            self.lib_glide_idx = None;
            None
        } else {
            match sel_pos {
            Some(pos) => {
                let want = pos as f32 * (layout::LIBRARY_ROW_HEIGHT + 4.0);
                let animate = self.animations();
                let g = match self.lib_glide.as_mut() {
                    Some(g) if self.lib_glide_idx == Some(pos) && (scroll_y - self.lib_glide_scroll).abs() < 0.5 => g,
                    _ => {
                        self.lib_glide_idx = Some(pos);
                        self.lib_glide = Some(motion::Glide::at(want));
                        self.lib_glide.as_mut().unwrap()
                    }
                };
                let top = g.aim(want, StdInstant::now(), animate);
                self.lib_glide_scroll = scroll_y;
                Some(top)
            }
            None => {
                self.lib_glide_idx = None;
                None
            }
            }
        };
        let capsule_running = self
            .lib_glide
            .as_ref()
            .is_some_and(|g| g.running(StdInstant::now(), self.animations()));

        let rows: Vec<AnyElement> = visible
            .iter()
            .enumerate()
            .map(|(pos, &i)| {
                let video = &self.videos[i];
                let name = entry_name(video);
                let poster = poster_path(video);
                let has_poster = poster.exists();
                let size = video
                    .metadata()
                    .map(|m| format!("{:.1} MB", m.len() as f64 / 1_048_576.0))
                    .unwrap_or_default();
                let chosen = self.selected == Some(i);
                // Frame-rust grid tile: full-bleed 16:9 poster, scrim
                // title + live/paused dot at the bottom, hover star at
                // top-right (opacity via group_hover), double-click =
                // apply, right-click = context menu. Selection is the
                // accent ring (frame-rust `is-selected`), no capsule.
                if self.settings.library_grid {
                    let video_path = video.clone();
                    let is_fav = self.is_favorite(video);
                    let is_playing =
                        playing_path.as_ref().is_some_and(|pp| pp == video);
                    let is_paused = self
                        .playing
                        .as_ref()
                        .map(|pl| pl.paused)
                        .unwrap_or(false);
                    let group_name =
                        gpui::SharedString::from(format!("libtile-{i}"));
                    let tile = div()
                        .id(("libtile", i))
                        .relative()
                        .w_full()
                        .aspect_ratio(16.0 / 9.0)
                        .group(group_name.clone())
                        .on_drag(
                            WallpaperDrag {
                                path: video_path.clone(),
                                label: name.clone(),
                            },
                            |drag: &WallpaperDrag, _, _, cx| {
                                let label = drag.label.clone();
                                cx.new(|_| WallpaperGhost { label })
                            },
                        )
                        .rounded(px(4.))
                        .overflow_hidden()
                        .bg(hover)
                        .border_1()
                        .border_color(if chosen { accent } else { border })
                        .when(chosen, |d| d.shadow_sm())
                        .when(has_poster, |d| {
                            // Hover-animated preview (frame-rust): the
                            // one hovered tile swaps its static poster
                            // for the animated WebP thumb once generated;
                            // until then the poster itself (a still when
                            // the thumb file is absent).
                            // Render path: read only. Generation is
                            // queued by the hover-dwell timer.
                            let src = state::animated_thumb_if_exists(video)
                                .filter(|_| self.hover_anim_idx == Some(i));
                            let src = src.unwrap_or_else(|| poster.clone());
                            d.child(
                                img(src)
                                    .w_full()
                                    .h_full()
                                    .object_fit(ObjectFit::Cover),
                            )
                        })
                        .when(!has_poster, |d| {
                            d.child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_xs()
                                    .text_color(muted)
                                    .child(crate::i18n::t(state::library_kind(video))),
                            )
                        })
                        .child(
                            // Kind badge: what this tile is, in the corner,
                            // with the file's size on hover.
                            div()
                                .id(("tile-kind", i))
                                .absolute()
                                .top(px(6.))
                                .left(px(6.))
                                .px(px(6.))
                                .py(px(1.))
                                .rounded(px(4.))
                                .bg(Hsla { h: 0.0, s: 0.0, l: 0.0, a: 0.66 })
                                .border_1()
                                .border_color(Hsla { h: 0.0, s: 0.0, l: 1.0, a: 0.16 })
                                .text_size(px(10.))
                                .text_color(gpui_kit::hsla(0., 0., 1., 0.92))
                                .child(crate::i18n::t(state::kind_badge(video)).to_string())
                                .tooltip(crate::ui::tip::tip(
                                    &p,
                                    format!("{} · {size}", crate::i18n::t(state::kind_badge(video))),
                                )),
                        )
                        .child(
                            // bottom scrim + live dot + name (frame-rust footer)
                            div()
                                .absolute()
                                .left_0()
                                .right_0()
                                .bottom_0()
                                .h(px(30.))
                                .bg(linear_gradient(
                                    180.,
                                    linear_color_stop(
                                        Hsla { h: 0.0, s: 0.0, l: 0.0, a: 0.0 },
                                        0.,
                                    ),
                                    linear_color_stop(
                                        Hsla { h: 0.0, s: 0.0, l: 0.0, a: 0.92 },
                                        1.,
                                    ),
                                ))
                                .flex()
                                .items_end()
                                .gap_1()
                                .px_2()
                                .pb_1()
                                .when(is_playing, |d| {
                                    d.child(
                                        div()
                                            .w(px(6.))
                                            .h(px(6.))
                                            .flex_none()
                                            .rounded_full()
                                            .mb(px(3.))
                                            .bg(if is_paused {
                                                Hsla { h: 0.11, s: 0.85, l: 0.55, a: 1.0 }
                                            } else {
                                                Hsla { h: 0.38, s: 0.70, l: 0.50, a: 1.0 }
                                            }),
                                    )
                                })
                                .child(
                                    div()
                                        .id(("tile-name", i))
                                        .text_xs()
                                        .text_color(gpui_kit::hsla(0., 0., 1., 1.))
                                        .truncate()
                                        .tooltip(crate::ui::tip::tip(&p, name.clone()))
                                        .child(crate::state::middle_truncate(&name, 30)),
                                ),
                        )
                        .child(
                            // hover star (frame-rust): visible on tile hover
                            // or when starred; gold when on.
                            div()
                                .id(("tile-fav", i))
                                .absolute()
                                .top(px(7.))
                                .right(px(7.))
                                .w(px(26.))
                                .h(px(26.))
                                .rounded(px(4.))
                                .border_1()
                                .border_color(if is_fav {
                                    Hsla { h: 0.13, s: 0.90, l: 0.65, a: 0.45 }
                                } else {
                                    Hsla { h: 0.0, s: 0.0, l: 1.0, a: 0.14 }
                                })
                                .bg(Hsla { h: 0.0, s: 0.0, l: 0.0, a: 0.84 })
                                .flex()
                                .items_center()
                                .justify_center()
                                .opacity(if is_fav { 1.0 } else { 0.0 })
                                .group_hover(group_name.clone(), |s| s.opacity(1.0))
                                .cursor_pointer()
                                .child(glyph(
                                    if is_fav { '\u{E734}' } else { '\u{E735}' },
                                    13.,
                                    if is_fav {
                                        Hsla { h: 0.13, s: 0.90, l: 0.65, a: 1.0 }
                                    } else {
                                        muted
                                    },
                                ))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                        cx.stop_propagation();
                                        let _ = ev;
                                        this.toggle_favorite(&video_path, cx);
                                    }),
                                ),
                        )
                        .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _window, cx| {
                            // Frame-rust hover dwell: after 140ms on one
                            // card its animated preview may play. Every
                            // move bumps the generation, so only the last
                            // timer for this tile survives; a running job
                            // blocks new ones instead of piling up.
                            if ev.pressed_button.is_some() {
                                return;
                            }
                            if this.hover_anim_idx == Some(i) {
                                return;
                            }
                            this.hover_gen = this.hover_gen.wrapping_add(1);
                            let generation = this.hover_gen;
                            this.hover_arm = Some((i, StdInstant::now(), generation));
                            cx.spawn(async move |this, cx| {
                                cx.background_executor()
                                    .timer(Duration::from_millis(140))
                                    .await;
                                // Re-check on the UI thread before spending
                                // a decode: still armed for this tile/gen,
                                // still hovering, and no other job running.
                                let path = this
                                    .update(cx, |this, _cx| {
                                        if this.hover_busy
                                            || this.hover_arm.map(|(idx, _, g)| idx == i && g == generation) != Some(true)
                                        {
                                            return None;
                                        }
                                        this.hover_busy = true;
                                        this.videos.get(i).cloned()
                                    })
                                    .ok()
                                    .flatten();
                                if let Some(path) = path {
                                    let _ = cx
                                        .background_executor()
                                        .spawn(async move { state::animated_thumb(&path) })
                                        .await;
                                    let _ = this.update(cx, |this, cx| {
                                        this.hover_busy = false;
                                        if this.hover_arm.map(|(idx, _, g)| idx == i && g == generation) == Some(true) {
                                            this.hover_anim_idx = Some(i);
                                            cx.notify();
                                        }
                                    });
                                }
                            })
                            .detach();
                        }))
                        .on_mouse_exit(cx.listener(move |this, _: &MouseExitEvent, _, cx| {
                            if this.hover_arm.map(|(idx, _, _)| idx) == Some(i) {
                                this.hover_arm = None;
                                this.hover_gen = this.hover_gen.wrapping_add(1);
                            }
                            if this.hover_anim_idx == Some(i) {
                                this.hover_anim_idx = None;
                                cx.notify();
                            }
                        }))
                        .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                            this.selected = Some(i);
                            if ev.click_count() >= 2 {
                                this.apply(cx);
                            }
                            cx.notify();
                        }))
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                this.selected = Some(i);
                                this.ctx_menu = Some((i, ev.position));
                                this.ctx_armed = None;
                                cx.notify();
                            }),
                        );
                    return tile.into_any_element();
                }
                let row = h_flex()
                    .id(("librow", i))
                    .relative()
                    .w_full()
                    .flex_none()
                    .h(px(layout::LIBRARY_ROW_HEIGHT))
                    .gap_2()
                    .items_center()
                    .px_2()
                    .rounded(px(6.))
                    .when(chosen, |d| d.child(selection_pill(accent)))
                    .when(!chosen, |d| d.hover(|s| s.bg(hover)))
                    .child(
                        div()
                            .w(px(48.))
                            .h(px(48.))
                            .flex_none()
                            .rounded(px(4.))
                            .overflow_hidden()
                            .bg(hover)
                            .when(has_poster, |d| {
                                d.child(
                                    img(poster.clone())
                                        .w_full()
                                        .h_full()
                                        .object_fit(ObjectFit::Cover),
                                )
                            }),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .overflow_hidden()
                            .child(div().id(("row-name", i)).text_sm().truncate().tooltip(crate::ui::tip::tip(&p, name.clone())).child(crate::state::middle_truncate(&name, 36)))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted)
                                    .truncate()
                                    .child(if size.is_empty() {
                                        crate::i18n::t("Video").to_string()
                                    } else {
                                        crate::i18n::tf("Video · {size}", &[("size", format!("{}", size))])
                                    }),
                            ),
                    )
                    .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                        this.selected = Some(i);
                        if ev.click_count() >= 2 {
                            this.apply(cx);
                        }
                        cx.notify();
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.selected = Some(i);
                            this.ctx_menu = Some((i, ev.position));
                            this.ctx_armed = None;
                            cx.notify();
                        }),
                    );
                row.into_any_element()
            })
            .collect();

        // Frame-rust command bar over the grid: Filter Results toggle,
        // the drawer's active state, then the S/M/L density pivot.
        // (Search + sort stay in the sidebar rail — the command bar
        // carries what the rail cannot: filters and density.)
        let filter_active = self.filter_audio_only
            || self.filter_media_only
            || self.filter_custom_only
            || self.filter_mode != 0;
        let drawer_open_now = self.settings.filter_drawer_open;
        let sort_label = crate::i18n::t(["Manual", "Name", "Size"][self.sort_mode.clamp(0, 2) as usize]);
        let command_bar = h_flex()
            .flex_none()
            .w_full()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(border)
            .child(
                // Library search (was the sidebar rail's first row).
                div()
                    .id("lib-search")
                    .w(px(150.))
                    .flex_none()
                    .h(px(32.))
                    .rounded(px(3.))
                    .border_1()
                    .border_color(Hsla { a: 0.45, ..p.text })
                    .bg(Hsla { h: 0.6, s: 0.08, l: 0.08, a: 1.0 })
                    .px_2()
                    .flex()
                    .items_center()
                    // A press inside a text field belongs to the field: it
                    // must not bubble to the root's click-away commit/blur.
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(Input::new(&self.search_state).appearance(false).px_0()),
            )
            .child(
                // Grid/List view toggle (WE shape), persisted studio-side.
                div()
                    .id("library-view-toggle")
                    .w(px(34.))
                    .flex_none()
                    .h(px(32.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(border)
                    .bg(hover)
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .text_color(if self.settings.library_grid { accent } else { muted })
                    .hover(|s| s.bg(sel))
                    .child(glyph(
                        if self.settings.library_grid {
                            '\u{E8A9}'
                        } else {
                            '\u{E8FD}'
                        },
                        13.,
                        muted,
                    ))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.settings.library_grid = !this.settings.library_grid;
                        save_settings(&this.settings);
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .id("sort-combo")
                    .w(px(88.))
                    .flex_none()
                    .h(px(32.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(border)
                    .bg(hover)
                    .px_2()
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_xs()
                    .cursor_pointer()
                    .hover(|s| s.bg(sel))
                    .child(div().text_xs().text_color(muted).child(sort_label))
                    .child(glyph('\u{E70D}', 12., muted))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.sort_mode = (this.sort_mode + 1) % 3;
                        cx.notify();
                    })),
            )
            .child(
                h_flex()
                    .flex_none()
                    .h(px(32.))
                    .gap_1()
                    .children(
                        ["All", "Favorites", "Recent", "Playing"]
                            .into_iter()
                            .enumerate()
                            .map(|(i, name)| {
                                let on = self.filter_on(i);
                                let mut pill = div()
                                    .id(("filter", i))
                                    .flex_none()
                                    .px_2()
                                    .h_full()
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(border)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_xs()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(hover))
                                    .child(div().child(crate::i18n::t(name)))
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        this.filter_mode = i as i32;
                                        cx.notify();
                                    }));
                                pill = if on {
                                    pill.bg(sel).text_color(fg)
                                } else {
                                    pill.text_color(faint)
                                };
                                pill.into_any_element()
                            })
                            .collect::<Vec<_>>(),
                    ),
            )
            .child(
                div()
                    .id("lib-filter-toggle")
                    .h(px(32.))
                    .px_3()
                    .rounded(px(4.))
                    .border_1()
                    .border_color(if drawer_open_now || filter_active {
                        accent
                    } else {
                        border
                    })
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_sm()
                    .cursor_pointer()
                    .when(drawer_open_now || filter_active, |d| {
                        d.bg(Hsla { a: 0.16, ..accent }).text_color(accent)
                    })
                    .when(!(drawer_open_now || filter_active), |d| {
                        d.bg(hover).text_color(fg).hover(|st| st.bg(sel))
                    })
                    .child(glyph('\u{E72B}', 13., if drawer_open_now || filter_active { accent } else { muted }))
                    .child(crate::i18n::t("Filter results"))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.settings.filter_drawer_open = !this.settings.filter_drawer_open;
                        save_settings(&this.settings);
                        cx.notify();
                    })),
            )
            .child(div().flex_1())
            .child(
                h_flex()
                    .p(px(2.))
                    .gap(px(2.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(border)
                    .bg(Hsla { h: 0.0, s: 0.0, l: 0.0, a: 0.28 })
                    .children(
                        [("S", 0u8), ("M", 1u8), ("L", 2u8)]
                            .into_iter()
                            .map(|(label, d)| {
                                let on = self.settings.library_density == d;
                                div()
                                    .id(format!("density-{label}"))
                                    .h(px(26.))
                                    .px_2()
                                    .min_w(px(28.))
                                    .rounded(px(3.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_sm()
                                    .cursor_pointer()
                                    .when(on, |el| {
                                        el.bg(sel)
                                            .text_color(fg)
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                    })
                                    .when(!on, |el| {
                                        el.text_color(muted).hover(|st| st.text_color(fg))
                                    })
                                    .child(label)
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        this.settings.library_density = d;
                                        this.settings.library_grid = true;
                                        save_settings(&this.settings);
                                        cx.notify();
                                    }))
                                    .into_any_element()
                            })
                            .collect::<Vec<_>>(),
                    ),
            )
            .child(
                Button::new("add-wallpaper")
                    .label(crate::i18n::t("+ Add"))
                    .flex_none()
                    .h(px(32.))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        open_folder(&library_dir());
                        this.refresh(cx);
                    })),
            );
        // The Filter Results drawer (frame-rust): Show-only checkboxes
        // stacked on the pill set. Local kinds only — RW's library is
        // videos; the sections frame-rust builds from WE metadata
        // (ratings/tags) have no honest RW equivalent yet.
        let filter_drawer: AnyElement = if drawer_open_now {
            let check = |id: &'static str,
                         label: &str,
                         on: bool,
                         cx: &mut Context<Self>|
             -> AnyElement {
                div()
                    .id(id)
                    .flex()
                    .items_center()
                    .gap_2()
                    .py(px(2.))
                    .text_sm()
                    .cursor_pointer()
                    .text_color(if on { fg } else { muted })
                    .hover(|st| st.text_color(fg))
                    .child(
                        div()
                            .w(px(14.))
                            .h(px(14.))
                            .flex_none()
                            .rounded(px(3.))
                            .border_1()
                            .border_color(if on { accent } else { border })
                            .bg(if on { accent } else { Hsla { h: 0.0, s: 0.0, l: 0.0, a: 0.0 } })
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(on, |d| d.child(glyph('\u{E73E}', 9., p.accent_text))),
                    )
                    .child(label.to_string())
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        match id {
                            "f-audio" => this.filter_audio_only = !this.filter_audio_only,
                            "f-media" => this.filter_media_only = !this.filter_media_only,
                            "f-custom" => this.filter_custom_only = !this.filter_custom_only,
                            _ => {}
                        }
                        cx.notify();
                    }))
                    .into_any_element()
            };
            v_flex()
                .w(px(210.))
                .flex_none()
                .h_full()
                .min_h_0()
                .gap_3()
                .p(px(10.))
                .border_r_1()
                .border_color(border)
                .bg(Hsla { h: 0.6, s: 0.08, l: 0.07, a: 1.0 })
                .child(
                    div()
                        .id("lib-filter-reset")
                        .h(px(30.))
                        .rounded(px(4.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_sm()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(p.accent_text)
                        .bg(accent)
                        .cursor_pointer()
                        .hover(|st| st.opacity(0.9))
                        .child(crate::i18n::t("Reset filters"))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.filter_audio_only = false;
                            this.filter_media_only = false;
                            this.filter_custom_only = false;
                            this.filter_mode = 0;
                            cx.notify();
                        })),
                )
                .child(
                    v_flex()
                        .w_full()
                        .gap_1()
                        .p(px(10.))
                        .rounded(px(4.))
                        .border_1()
                        .border_color(border)
                        .child(
                            div()
                                .text_xs()
                                .text_color(muted)
                                .child(crate::i18n::t("Show only:")),
                        )
                        .child(check("f-audio", crate::i18n::t("Audio Responsive"), self.filter_audio_only, cx))
                        .child(check("f-media", crate::i18n::t("Media Integration"), self.filter_media_only, cx))
                        .child(check("f-custom", crate::i18n::t("Customizable"), self.filter_custom_only, cx)),
                )
                .child(
                    v_flex()
                        .w_full()
                        .gap_1()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(fg)
                                .child(crate::i18n::t("Type")),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(muted)
                                .child(crate::i18n::t("Videos, images and GIFs from the library folder, or dropped on the window.")),
                        ),
                )
                .into_any_element()
        } else {
            div().into_any_element()
        };

        let library_pane =
            // library list: flex_1 so it grows with the window; the
            // scroll contract (scrollbar as overlay sibling) is kept.
            v_flex()
                .flex_1()
                .min_h_0()
                .child(command_bar)
                .child(
                    h_flex()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .child(filter_drawer)
                        .child(
            div()
                .relative()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .child(
                    if self.settings.library_grid {
                        let grid_empty = rows.is_empty();
                        let empty_state = grid_empty.then(|| self.library_empty_state(cx));
                        let mut grid = div()
                            .id("library-list")
                            .relative()
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.library_scroll)
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .gap_2()
                            .children(
                                rows.into_iter()
                                    .map(|r| {
                                    div()
                                        .w(px(match self.settings.library_density {
                                            0 => 158.,
                                            2 => 276.,
                                            _ => 212.,
                                        }))
                                        .flex_none()
                                        .child(r)
                                        .into_any_element()
                                })
                                    .collect::<Vec<_>>(),
                            );
                        if let Some(empty) = empty_state {
                            grid = grid.items_center().justify_center().child(empty);
                        }
                        grid.into_any_element()
                    } else {
                        v_flex()
                            .id("library-list")
                            .relative()
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.library_scroll)
                            .gap_1()
                            .when(rows.is_empty(), |d| d.child(self.library_empty_state(cx)))
                            .children(rows)
                            .when(capsule_running, |d| {
                                d.child(
                                    canvas(|_, window, _| {
                                        window.request_animation_frame();
                                    }, |_, _, _, _| {})
                                    .absolute()
                                    .top_0()
                                    .left_0()
                                    .size_full(),
                                )
                            })
                            .when_some(capsule_top, |d, top| {
                                d.child(
                                    div()
                                        .absolute()
                                        .left(px(2.))
                                        .right(px(2.))
                                        .top(px(top))
                                        .h(px(layout::LIBRARY_ROW_HEIGHT))
                                        .rounded(px(6.))
                                        .bg(sel)
                                        .into_any_element(),
                                )
                            })
                            .into_any_element()
                    },
                )
                .child(
                    Scrollbar::vertical(&self.library_scroll)
                        .id("library-scrollbar")
                        .mode(ScrollbarMode::Scrolling),
                ),
                        ),
                )
            .into_any_element();

        // ---------- main column / inspector ----------
        let main: AnyElement = if self.page == layout::PAGE_PREFERENCES {
            let body = self.render_preferences(cx);
            self.page_transition(body)
        } else if self.page == layout::PAGE_PLAYLISTS {
            self.page_transition(self.render_playlists(&sc, cx))
        } else if self.page == layout::PAGE_PERFORMANCE {
            self.page_transition(self.render_performance_page(cx))
        } else if self.page == layout::PAGE_DESKTOP {
            // Hidden from the header for now (needs extensive testing);
            // reached only if something sets the page id directly.
            self.page_transition(self.render_desktop(&sc, cx))
        } else if self.page == layout::PAGE_WIDGETS {
            let body = self.render_widgets(&sc, cx);
            self.page_transition(body)
        } else if self.page == layout::PAGE_DISPLAYS {
            self.page_transition(self.render_displays(cx))
        } else {
            // Wallpaper page (WE shape): the center is the library grid;
            // the inspector carries the selected poster + properties.
            let center_col = div()
                .flex_1()
                .min_w_0()
                .h_full()
                .min_h_0()
                .child(library_pane);
            self.render_inspector(
                &sc,
                center_col.into_any_element(),
                &sel_name,
                &sel_ext,
                sel_size,
                sel_poster.clone(),
                sel_video.clone(),
                cx,
            )
        };


        // Live status pill (frame-rust's top-center pill): green dot +
        // playing wallpaper + fit, with a pause/resume glyph. Replaces the
        // bare state text; the inspector keeps the long-form status.
        let live_pill: AnyElement = match &self.playing {
            Some(pl) if pl.active() => {
                let dot_color = if pl.paused {
                    Hsla { h: 0.11, s: 0.85, l: 0.55, a: 1.0 }
                } else {
                    Hsla { h: 0.38, s: 0.70, l: 0.50, a: 1.0 }
                };
                let name = crate::file_name(&pl.path);
                // Why it is held: the engine reports one reason per held
                // output ("fullscreen on this display", "paused by app
                // rule", ...). The pill names the first distinct one so a
                // paused desktop explains itself; the tooltip lists each
                // display's reason and the wallpaper's name.
                let mut reasons: Vec<String> = Vec::new();
                for r in pl.pause_reasons.values() {
                    let r = crate::i18n::t(r).to_string();
                    if !reasons.contains(&r) {
                        reasons.push(r);
                    }
                }
                let reason_text = reasons.join(", ");
                let paused_title = if reason_text.is_empty() {
                    crate::i18n::tf("Paused · {name}", &[("name", format!("{}", name))])
                } else {
                    crate::i18n::tf("Paused · {reason_text}", &[("reason_text", format!("{}", reason_text))])
                };
                let pill_tip = if pl.paused {
                    let mut lines: Vec<String> = Vec::new();
                    for (mon, r) in pl.pause_reasons.iter() {
                        let label = pl
                            .monitors
                            .iter()
                            .position(|m| &m.0 == mon)
                            .map(|i| crate::i18n::tf("Display {n}", &[("n", (i + 1).to_string())]))
                            .unwrap_or_else(|| mon.clone());
                        lines.push(crate::i18n::tf(
                            "{label}: {reason}",
                            &[("label", label), ("reason", crate::i18n::t(r).to_string())],
                        ));
                    }
                    if lines.is_empty() {
                        crate::i18n::tf("Paused · {name}", &[("name", format!("{}", name))])
                    } else {
                        format!("{name} · {}", lines.join(" · "))
                    }
                } else {
                    format!("{name} · {}", crate::i18n::t(&pl.fit))
                };
                div()
                    .id("live-pill")
                    .flex()
                    .items_center()
                    .gap_2()
                    .h(px(24.))
                    .px_2()
                    .rounded(px(12.))
                    .border_1()
                    .border_color(if pl.paused && !reason_text.is_empty() {
                        Hsla { h: 0.11, s: 0.85, l: 0.55, a: 0.55 }
                    } else {
                        border
                    })
                    .bg(p.tile_bg)
                    .tooltip(crate::ui::tip::tip(&p, pill_tip))
                    .child(div().w(px(7.)).h(px(7.)).flex_none().rounded_full().bg(dot_color))
                    .child(
                        div()
                            .text_xs()
                            .text_color(fg)
                            .truncate()
                            .child(if pl.paused && !reason_text.is_empty() {
                                paused_title.clone()
                            } else if pl.paused {
                                crate::i18n::tf("Paused · {name}", &[("name", format!("{}", name))])
                            } else {
                                format!("{name} · {}", crate::i18n::t(&pl.fit))
                            }),
                    )
                    .into_any_element()
            }
            _ => div().into_any_element(),
        };

        v_flex()
            .size_full()
            .bg(p.window_bg)
            .text_color(fg)
            .font_family(self.look.font_family.clone())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                let k = &ev.keystroke;
                let mods = &k.modifiers;
                let key = k.key.as_str();
                // Frame-rust's global keys (app.js keydown): `/` focuses
                // search, Space toggles pause, Esc closes menus / clears
                // search. Typing guard: whenever ANY text field owns focus
                // the studio's bare-key shortcuts stay out of its way.
                let focused_input = this.focused_input(window, cx);
                let typing = focused_input.is_some();
                if (mods.control && mods.shift && key == "p")
                    || (mods.control && !mods.shift && key == "k")
                    || key == "f1"
                {
                    this.toggle_palette(window, cx);
                } else if this.palette_open {
                    match key {
                        "escape" => {
                            this.palette_open = false;
                            cx.notify();
                        }
                        "down" => {
                            this.palette_cursor = this.palette_cursor.saturating_add(1);
                            cx.notify();
                        }
                        "up" => {
                            this.palette_cursor = this.palette_cursor.saturating_sub(1);
                            cx.notify();
                        }
                        "enter" => {
                            let names: Vec<String> = this
                                .videos
                                .iter()
                                .map(|v| entry_name(v))
                                .collect();
                            let row = crate::ui::palette::palette_results(
                                &this.palette_query,
                                &names,
                            )
                            .get(this.palette_cursor)
                            .copied();
                            if let Some(r) = row {
                                crate::ui::palette::run_palette_selection(this, r, cx);
                            }
                            this.palette_open = false;
                            cx.notify();
                        }
                        _ => {}
                    }
                } else if key == "enter" && typing {
                    // Fallback commit: the Input's own Enter action emits
                    // PressEnter and propagates, so this runs for the same
                    // press — commit_state is idempotent, so nothing saves
                    // twice and a press whose event was swallowed still saves.
                    if let Some(input) = focused_input.clone() {
                        this.commit_state(&input, cx);
                    }
                } else if key == "escape" {
                    if this.light_ask_for.is_some() {
                        this.light_ask_for = None;
                        cx.notify();
                    } else if this.light_confirm {
                        this.light_confirm = false;
                        cx.notify();
                    } else if this.hdr_menu {
                        this.hdr_menu = false;
                        cx.notify();
                    } else if this.ctx_menu.is_some() {
                        this.ctx_menu = None;
                        this.ctx_armed = None;
                        cx.notify();
                    } else if typing {
                        // Esc in the search field: clear + blur (frame-rust).
                        this.search_state
                            .update(cx, |st, cx| st.set_value("", window, cx));
                        window.focus(&this.focus, cx);
                        cx.notify();
                    }
                } else if !typing && key == "/" {
                    if this.page != layout::PAGE_WALLPAPER {
                        this.goto_page(layout::PAGE_WALLPAPER, cx);
                    }
                    let handle = this.search_state.read(cx).focus_handle(cx).clone();
                    window.focus(&handle, cx);
                    cx.notify();
                } else if !typing && key == " " {
                    if this
                        .playing
                        .as_ref()
                        .map(|pl| pl.active())
                        .unwrap_or(false)
                    {
                        this.toggle_pause(cx);
                    }
                }
            }))
            // click-away closes the tile context menu (frame-rust), and ends
            // any text-field edit by committing it (the same save Enter
            // does). Text fields stop their own presses from bubbling, so a
            // press reaching here is always outside the focused field.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    if let Some(input) = this.focused_input(window, cx) {
                        this.commit_state(&input, cx);
                        window.focus(&this.focus, cx);
                    }
                    if this.hdr_menu {
                        this.hdr_menu = false;
                        cx.notify();
                    }
                    if this.ctx_menu.is_some() {
                        this.ctx_menu = None;
                        this.ctx_armed = None;
                        cx.notify();
                    }
                }),
            )
            // Widget preview drag: press in the middle preview starts it,
            // move updates the instance x/y at preview scale, release
            // sends the document. Root-level so moves outside the preview
            // keep tracking.
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _window, cx| {
                let Some((x0, y0, mx0, my0, scale)) = this.widget_preview_drag else { return };
                if ev.pressed_button != Some(MouseButton::Left) {
                    this.widget_preview_drag = None;
                    this.send_widgets_config(cx);
                    cx.notify();
                    return;
                }
                let dx = ((f32::from(ev.position.x) - mx0) * scale).round() as i32;
                let dy = ((f32::from(ev.position.y) - my0) * scale).round() as i32;
                if let (Some(uid), Some(cfg)) = (this.widget_sel.clone(), this.widget_cfg_mut()) {
                    if let Some(inst) = cfg.widgets.iter_mut().find(|x| x.uid == uid) {
                        if inst.x != x0 + dx || inst.y != y0 + dy {
                            inst.x = x0 + dx;
                            inst.y = y0 + dy;
                            cx.notify();
                        }
                    }
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _: &MouseUpEvent, _window, cx| {
                if this.drop_target.take().is_some() {
                    cx.notify();
                }
                if this.widget_preview_drag.take().is_some() {
                    this.send_widgets_config(cx);
                    cx.notify();
                }
            }))
            // drag-over shows the import overlay (frame-rust drop overlay);
            // cleared on drop and on mouse-up anywhere.
            .on_drag_move(cx.listener(|this, _: &DragMoveEvent<ExternalPaths>, _, cx| {
                if !this.drag_hover {
                    this.drag_hover = true;
                    cx.notify();
                }
            }))
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    if this.drag_hover {
                        this.drag_hover = false;
                        cx.notify();
                    }
                    if this.drop_target.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            // drag files onto the window to import them into the library
            .on_drop::<ExternalPaths>(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.drag_hover = false;
                this.import_paths(paths.0.iter(), cx);
            }))
            // Header (one row, two groups): quiet underline tabs on
            // the left, the live pill centered, and ONE transport
            // cluster on the right — Apply (primary), pause, prev,
            // next — with Restore/Refresh/Mute behind the `...`
            // overflow. No giant filled tab blocks: the active tab is
            // text + a 2px accent underline, so the row reads calm.
            .child(
                TitleBar::new().bg(self.chrome_bar_bg()).child(
                    h_flex()
                        .w_full()
                        .h(px(38.))
                        .items_center()
                        .gap_1()
                        .px(px(10.))
                        .children(
                            [
                                (crate::i18n::t("Installed"), layout::PAGE_WALLPAPER, Some(self.videos.len())),
                                (crate::i18n::t("Playlists"), layout::PAGE_PLAYLISTS, None),
                                (
                                    crate::i18n::t("Preferences"),
                                    layout::PAGE_PREFERENCES,
                                    None,
                                ),
                                (crate::i18n::t("Performance"), layout::PAGE_PERFORMANCE, None),
                                (crate::i18n::t("Widgets"), layout::PAGE_WIDGETS, None),
                                (crate::i18n::t("Displays"), layout::PAGE_DISPLAYS, None),
                            ]
                            .into_iter()
                            .map(|(label, page_id, count)| {
                                let on = self.page == page_id;
                                let lens = self.glass_shown && on;
                                div()
                                    .id(("top-tab", page_id as u32))
                                    .relative()
                                    .h_full()
                                    .px(px(10.))
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .border_b_2()
                                    // Over glass the lens is the selected cue: the accent
                                    // underline would be a second one.
                                    .border_color(if on && !self.glass_shown { accent } else { Hsla { a: 0.0, ..p.window_bg } })
                                    .cursor_pointer()
                                    .text_color(if on { fg } else { muted })
                                    .when(on, |d| d.font_weight(gpui::FontWeight::SEMIBOLD))
                                    .when(!on, |d| {
                                        d.hover(|s| s.text_color(fg))
                                    })
                                    // Over HyperGlass the selected tab is a lens of clear
                                    // glass the engine draws behind the scene; while the
                                    // tab moves it paints the stand-in pill instead
                                    // (rustyfiles' tab lens).
                                    .when(lens && crate::glass::tab_lens_phase() != crate::glass::LensPhase::Rest, |d| {
                                        d.child(crate::glass::tab_lens_stand_in(p.dark))
                                    })
                                    .when(lens, |d| d.child(crate::glass::tab_lens_probe(page_id as u32)))
                                    .child(div().text_sm().child(label))
                                    .when_some(count, |d, n| {
                                        d.child(
                                            div()
                                                .font_family("Cascadia Mono, Consolas, monospace")
                                                .text_size(px(11.))
                                                .text_color(muted)
                                                .child(format!("{n}")),
                                        )
                                    })
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|_, _: &MouseDownEvent, window, cx| {
                                            window.prevent_default();
                                            cx.stop_propagation();
                                        }),
                                    )
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        this.goto_page(page_id, cx);
                                    }))
                                    .into_any_element()
                            })
                            .collect::<Vec<_>>(),
                        )
                        .child(div().flex_1().min_w_0().flex().justify_center().child(live_pill))
                        .child(
                            // Transport: Apply + pause/prev/next + overflow.
                            // Restore, Refresh and Mute live in the menu so
                            // the row stays one calm cluster.
                            div()
                                .relative()
                                .flex_none()
                                .child(
                                    h_flex()
                                        .gap(px(4.))
                                        .items_center()
                                        .child(
                                            div()
                                                .id("hdr-apply")
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(|_, _: &MouseDownEvent, window, cx| {
                                                        window.prevent_default();
                                                        cx.stop_propagation();
                                                    }),
                                                )
                                                .h(px(28.))
                                                .px(px(12.))
                                                .rounded(px(6.))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .bg(accent)
                                                .text_color(p.accent_text)
                                                .text_xs()
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .cursor_pointer()
                                                .tooltip(crate::ui::tip::tip(&p, crate::i18n::t("Apply selected wallpaper")))
                                                .child(if self.busy == Some("apply") {
                                                    crate::i18n::t("Applying...")
                                                } else {
                                                    crate::i18n::t("Apply")
                                                })
                                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                                    this.apply(cx);
                                                })),
                                        )
                                        .child(
                                            div()
                                                .id("hdr-pause")
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(|_, _: &MouseDownEvent, window, cx| {
                                                        window.prevent_default();
                                                        cx.stop_propagation();
                                                    }),
                                                )
                                                .w(px(28.))
                                                .h(px(28.))
                                                .rounded(px(6.))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .text_color(
                                                    if self.playing.as_ref().map(|pl| pl.paused).unwrap_or(false) {
                                                        accent
                                                    } else {
                                                        muted
                                                    },
                                                )
                                                .hover(|s| s.bg(hover).text_color(fg))
                                                .tooltip(crate::ui::tip::tip(&p, if self.playing.as_ref().map(|pl| pl.paused).unwrap_or(false) { "Resume wallpaper" } else { "Pause wallpaper" }))
                                                .child(glyph(
                                                    if self
                                                        .playing
                                                        .as_ref()
                                                        .map(|pl| pl.paused)
                                                        .unwrap_or(false)
                                                    {
                                                        '\u{E768}'
                                                    } else {
                                                        '\u{E769}'
                                                    },
                                                    12.,
                                                    muted,
                                                ))
                                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                                    this.toggle_pause(cx);
                                                })),
                                        )
                                        .child(
                                            div()
                                                .id("hdr-prev")
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(|_, _: &MouseDownEvent, window, cx| {
                                                        window.prevent_default();
                                                        cx.stop_propagation();
                                                    }),
                                                )
                                                .w(px(28.))
                                                .h(px(28.))
                                                .rounded(px(6.))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .text_color(muted)
                                                .hover(|s| s.bg(hover).text_color(fg))
                                                .tooltip(crate::ui::tip::tip(&p, crate::i18n::t("Previous in library")))
                                                .child(glyph('\u{E70E}', 12., muted))
                                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                                    this.step_selection(-1, cx);
                                                })),
                                        )
                                        .child(
                                            div()
                                                .id("hdr-next")
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(|_, _: &MouseDownEvent, window, cx| {
                                                        window.prevent_default();
                                                        cx.stop_propagation();
                                                    }),
                                                )
                                                .w(px(28.))
                                                .h(px(28.))
                                                .rounded(px(6.))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .text_color(muted)
                                                .hover(|s| s.bg(hover).text_color(fg))
                                                .tooltip(crate::ui::tip::tip(&p, crate::i18n::t("Next wallpaper")))
                                                .child(glyph('\u{E893}', 12., muted))
                                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                                    this.next_wallpaper(cx);
                                                })),
                                        )
                                        .child(
                                            div()
                                                .id("hdr-menu-btn")
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(|_, _: &MouseDownEvent, window, cx| {
                                                        window.prevent_default();
                                                        cx.stop_propagation();
                                                    }),
                                                )
                                                .w(px(28.))
                                                .h(px(28.))
                                                .rounded(px(6.))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .text_color(if self.hdr_menu { accent } else { muted })
                                                .when(self.hdr_menu, |d| d.bg(hover))
                                                .hover(|s| s.bg(hover).text_color(fg))
                                                .tooltip(crate::ui::tip::tip(&p, crate::i18n::t("More actions")))
                                                .child(glyph('\u{E712}', 14., muted))
                                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                                    this.hdr_menu = !this.hdr_menu;
                                                    cx.notify();
                                                })),
                                        ),
                                )
                                .when(self.hdr_menu, |d| {
                                    let muted2 = muted;
                                    let accent2 = accent;
                                    let hover2 = hover;
                                    let danger = p.danger;
                                    let row = |id: &'static str, label: String, active: bool, verb: &'static str, cx: &mut Context<Self>| {
                                        div()
                                            .id(id)
                                            .h(px(30.))
                                            .px(px(12.))
                                            .rounded(px(4.))
                                            .flex()
                                            .items_center()
                                            .text_sm()
                                            .cursor_pointer()
                                            .text_color(if active { accent2 } else { fg })
                                            .hover(|s| s.bg(hover2))
                                            .child(label)
                                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                                this.hdr_menu = false;
                                                match verb {
                                                    "restore" => this.stop(cx),
                                                    "refresh" => this.refresh(cx),
                                                    "mute" => this.toggle_mute(cx),
                                                    "nextlib" => this.step_selection(1, cx),
                                                    _ => {}
                                                }
                                                cx.notify();
                                            }))
                                    };
                                    let _ = (muted2, danger);
                                    // Drawn last, or the page below would cover it.
                                    d.child(deferred(
                                        div()
                                            .absolute()
                                            .right(px(0.))
                                            .top(px(34.))
                                            // As in `ctx_menu_layer`: keep the press here, and
                                            // commit a focused text field before stopping it.
                                            .occlude()
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                                                    if let Some(input) = this.focused_input(window, cx) {
                                                        this.commit_state(&input, cx);
                                                        window.focus(&this.focus, cx);
                                                    }
                                                    cx.stop_propagation();
                                                }),
                                            )
                                            .child(
                                                v_flex()
                                                    .w(px(220.))
                                                    .p(px(4.))
                                                    .gap(px(2.))
                                                    .rounded(px(8.))
                                                    .border_1()
                                                    .border_color(border)
                                                    .bg(p.card_bg)
                                                    .shadow_lg()
                                                    .child(row("hdr-m-restore", crate::i18n::t("Restore (stop wallpaper)").into(), false, "restore", cx))
                                                    .child(row("hdr-m-refresh", crate::i18n::t("Refresh library").into(), false, "refresh", cx))
                                                    .child(row("hdr-m-nextlib", crate::i18n::t("Next in library").into(), false, "nextlib", cx))
                                                    .child(div().h(px(1.)).mx(px(6.)).my(px(3.)).bg(border))
                                                    .child(row("hdr-m-mute", if self.settings.audio_muted { crate::i18n::t("Unmute wallpaper").into() } else { crate::i18n::t("Mute wallpaper").into() }, !self.settings.audio_muted, "mute", cx))
                                                    .into_any_element(),
                                            ),
                                    ))
                                }),
                        ),
                ),
            )
            .child(
                // Content area: relative so the toast/palette overlays keep
                // their absolute anchoring; the column inside is flex.
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_hidden()
                    .child(
                        v_flex()
                            .size_full()
                            .child(
                                h_flex()
                                    .flex_1()
                                    .min_h_0()
                                    .w_full()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .h_full()
                                            .min_h_0()
                                            .px_5()
                                            .pt_3()
                                            .pb_3()
                                            .child(main),
                                    ),
                            ),
                    )
                    .child(self.light_progress_layer())
                    .child(self.toast_layer(cx))
                    .when(self.palette_open, |d| {
                        d.child(crate::ui::palette::render_palette(self, cx))
                    })
                    .child(self.light_confirm_layer(cx))
                    .child(self.light_ask_layer(cx))
                    .child(self.ctx_menu_layer(cx))
                    .child(self.drop_overlay_layer()),
            )
            .into_any_element()
    }
}

/// The value after `--flag` in the argument list (`--theme dark`), when present.
fn flag_value(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

/// rustyfiles' surface wash over HyperGlass (`theme::glass_washes` there, and in HyperTask):
/// the window and content alphas for a surface value 0-100. 50 is dark 0.18 / 0.22,
/// light 0.20 / 0.35; 0 no veil; 100 the strength made for Mica.
fn glass_washes(dark: bool, surface: u8) -> (f32, f32) {
    let ((w50, c50), (w100, c100)) = if dark {
        ((0.18, 0.22), (0.40, 0.45))
    } else {
        ((0.20, 0.35), (0.30, 0.50))
    };
    let v = f32::from(surface.min(100));
    let lerp = |a: f32, b: f32, t: f32| a * (1.0 - t) + b * t;
    if v <= 50.0 {
        let t = v / 50.0;
        (lerp(0.0, w50, t), lerp(0.0, c50, t))
    } else {
        let t = (v - 50.0) / 50.0;
        (lerp(w50, w100, t), lerp(c50, c100, t))
    }
}

/// The opacity of a bar over HyperGlass (rustyfiles' `glass_bar_wash`): 0.40 at surface 0,
/// 0.55 at the default 50 and 0.70 at 100, so a bar's text reads whatever picture is behind.
fn glass_bar_wash(surface: u8) -> f32 {
    0.40 + 0.30 * f32::from(surface.min(100)) / 100.0
}

/// Brings the studio window back from the tray (or the taskbar) and to the front.
#[derive(Clone, Copy, PartialEq)]
enum WinState {
    Hidden,
    Minimized,
    Normal,
    /// Was maximized when the selector opened; restore un-zooms.
    Zoomed,
}

/// Pure read of the window's visibility for selector restore.
fn win_state(window: &Window) -> WinState {
    let hwnd = hwnd_of(window);
    if hwnd == 0 {
        return WinState::Normal;
    }
    unsafe {
        use windows::Win32::UI::WindowsAndMessaging::{IsIconic, IsWindowVisible, IsZoomed};
        let h = windows::Win32::Foundation::HWND(hwnd as *mut std::ffi::c_void);
        if !IsWindowVisible(h).as_bool() {
            WinState::Hidden
        } else if IsIconic(h).as_bool() {
            WinState::Minimized
        } else if IsZoomed(h).as_bool() {
            WinState::Zoomed
        } else {
            WinState::Normal
        }
    }
}

fn show_window(window: &Window) {
    let hwnd = hwnd_of(window);
    if hwnd != 0 {
        unsafe {
            use windows::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_SHOW};
            let _ = ShowWindow(
                windows::Win32::Foundation::HWND(hwnd as *mut std::ffi::c_void),
                SW_SHOW,
            );
        }
    }
    window.activate_window();
}

/// The window's HWND (0 without one), for HyperGlass.
fn hwnd_of(window: &Window) -> isize {
    crate::glass::window_hwnd(window)
}

/// Points the kit's controls (buttons, list selection, scrollbars) at the palette's colours.
fn sync_kit_theme(cx: &mut App, p: &Palette) {
    let t = Theme::global_mut(cx);
    // the gpui-kit root plugin paints ThemeColor::background behind the view: it must be the
    // palette's (washed) window colour or Mica and HyperGlass stay hidden under an opaque fill
    t.colors.background = p.window_bg;
    // the root plugin paints `tokens.background` (a snapshot of the colors), not `colors.background`
    t.tokens.background = p.window_bg.into();
    t.colors.accent = p.accent;
    t.colors.accent_foreground = p.accent_text;
    t.colors.foreground = p.text;
    t.colors.border = p.border;
    t.colors.muted = p.hover;
    t.colors.muted_foreground = p.text_secondary;
    t.colors.list_active = p.selection;
    t.colors.list_active_border = p.selection_border;
    t.colors.button_primary = p.accent;
    t.colors.button_primary_foreground = p.accent_text;
    // Kit sliders/switches wear the user's accent, not the kit's green:
    // slider.rs reads `tokens.slider_bar`/`slider_thumb`, switch.rs reads
    // `tokens.primary` (checked bg) and `tokens.switch`/`switch_thumb`.
    t.colors.slider_bar = p.accent;
    t.colors.slider_thumb = if p.dark {
        gpui_kit::hsla(0., 0., 1., 1.)
    } else {
        gpui_kit::hsla(0., 0., 1., 1.)
    };
    t.colors.switch = if p.dark {
        gpui_kit::hsla(0., 0., 1., 0.16)
    } else {
        gpui_kit::hsla(0., 0., 0., 0.16)
    };
    t.colors.switch_thumb = gpui_kit::hsla(0., 0., 1., 1.);
    t.colors.primary = p.accent;
    t.colors.primary_foreground = p.accent_text;
    t.colors.ring = p.accent;
    // Kit buttons read the legacy `tokens` snapshot, not `colors` (button.rs
    // `tokens.button_primary`): rebuild tokens from colors so primary buttons wear
    // the palette accent instead of the kit default. `background` is in colors too,
    // so the root-plugin paint above is preserved.
    t.tokens = t.colors.clone().into();
    t.tokens.background = p.window_bg.into();
}

/// A logger for the studio, like rustyfiles' `logfile::Tee`: a windows-subsystem binary has no
/// console, so warnings and errors always go to `%LOCALAPPDATA%\RustyWallpaper\studio.log`
/// (timestamped, rotated to `studio.prev.log` at 1 MiB). `RUST_LOG` overrides the level;
/// `RW_DEBUG` or `RUSTYFILES_GLASS_STATS` raises the default to info.
struct FileLog;

impl log::Log for FileLog {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }
    fn log(&self, record: &log::Record) {
        use std::io::Write as _;
        let dir = crate::diagnostics::state_dir();
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("studio.log");
        // A full file is put aside before appending, so the log never grows without bound.
        if std::fs::metadata(&path).is_ok_and(|m| m.len() >= 1 << 20) {
            crate::updater::rotate_log_file(&path, 1 << 20);
        }
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
            let _ = writeln!(
                f,
                "[{}] {} {} {}",
                crate::diagnostics::timestamp(),
                record.level(),
                record.target(),
                record.args()
            );
        }
    }
    fn flush(&self) {}
}

fn init_log() {
    // rustyfiles' default is warnings and errors; RUST_LOG replaces the level and RW_DEBUG raises it.
    let debug = std::env::var_os("RW_DEBUG").is_some()
        || std::env::var_os("RUSTYFILES_GLASS_STATS").is_some();
    let filter = std::env::var("RUST_LOG").ok().filter(|f| !f.trim().is_empty());
    let level = match filter
        .as_deref()
        .map(|f| f.split(',').next().unwrap_or("").trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("off") => log::LevelFilter::Off,
        Some("error") => log::LevelFilter::Error,
        Some("warn") => log::LevelFilter::Warn,
        Some("info") => log::LevelFilter::Info,
        Some("debug") => log::LevelFilter::Debug,
        Some("trace") => log::LevelFilter::Trace,
        _ if debug => log::LevelFilter::Info,
        _ => log::LevelFilter::Warn,
    };
    static LOG: FileLog = FileLog;
    if log::set_logger(&LOG).is_ok() {
        log::set_max_level(level);
    }
}

/// Where Export setup writes and Import setup reads: Documents when it
/// exists, else the user home directory.
pub(crate) fn setup_export_path() -> std::path::PathBuf {
    let home = std::env::var_os("USERPROFILE")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    let docs = home.join("Documents");
    let base = if docs.is_dir() { docs } else { home };
    base.join("RustyWallpaper-setup.json")
}

/// Builds the setup bundle and writes it to the setup file. `library_files`
/// are the library file names; the media files themselves are not copied.
pub(crate) fn write_setup_file(settings: &Settings, library_files: &[String]) -> Result<String, String> {
    use serde_json::json;
    let dir = state::dir();
    let read_json = |name: &str| -> serde_json::Value {
        std::fs::read_to_string(dir.join(name))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or(serde_json::Value::Null)
    };
    let bundle = json!({
        "app": "RustyWallpaper",
        "schema": 1,
        "settings": settings,
        "widget_profiles": read_json("widget-profiles.json"),
        "playlists": read_json("playlists.json"),
        "favorites": read_json("favorites.json"),
        "library_files": library_files,
    });
    let path = setup_export_path();
    std::fs::write(
        &path,
        serde_json::to_string_pretty(&bundle).map_err(|e| e.to_string())?,
    )
    .map_err(|e| {
        crate::i18n::tf(
            "Could not write {path}: {error}",
            &[("path", path.display().to_string()), ("error", e.to_string())],
        )
    })?;
    Ok(path.to_string_lossy().into_owned())
}

/// Reads the setup file back, replaces settings.json and the widget layout,
/// playlist and favorite files, and returns the restored settings plus the
/// number of library files the backup names that are missing on this PC.
pub(crate) fn read_setup_file() -> Result<(Settings, usize), String> {
    let path = setup_export_path();
    let text = std::fs::read_to_string(&path)
        .map_err(|e| {
            crate::i18n::tf(
                "Could not read {path}: {error}",
                &[("path", path.display().to_string()), ("error", e.to_string())],
            )
        })?;
    let bundle: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| {
            crate::i18n::tf("Not a setup file: {e}", &[("e", e.to_string())])
        })?;
    if bundle.get("app").and_then(|v| v.as_str()) != Some("RustyWallpaper") {
        return Err(crate::i18n::t("That file is not a RustyWallpaper setup file").into());
    }
    let dir = state::dir();
    let _ = std::fs::create_dir_all(&dir);
    let settings: Settings = serde_json::from_value(
        bundle
            .get("settings")
            .cloned()
            .unwrap_or(serde_json::Value::Null),
    )
    .unwrap_or_default();
    save_settings(&settings);
    if let Some(v) = bundle.get("widget_profiles").filter(|v| v.is_object()) {
        if let Ok(t) = serde_json::to_string_pretty(v) {
            let _ = std::fs::write(dir.join("widget-profiles.json"), t);
        }
    }
    if let Some(v) = bundle.get("playlists").filter(|v| v.is_array()) {
        if let Ok(t) = serde_json::to_string_pretty(v) {
            let _ = std::fs::write(dir.join("playlists.json"), t);
        }
    }
    if let Some(v) = bundle.get("favorites").filter(|v| v.is_array()) {
        if let Ok(t) = serde_json::to_string_pretty(v) {
            let _ = std::fs::write(dir.join("favorites.json"), t);
        }
    }
    let library = state::scan_library_fast();
    let missing = bundle
        .get("library_files")
        .and_then(|v| v.as_array())
        .map(|files| {
            files
                .iter()
                .filter_map(|f| f.as_str())
                .filter(|name| !library.iter().any(|p| p.file_name().is_some_and(|n| n == *name)))
                .count()
        })
        .unwrap_or(0);
    Ok((settings, missing))
}

/// The toast and CLI line that follows a setup import.
pub(crate) fn setup_summary(missing: usize) -> String {
    if missing > 0 {
        crate::i18n::tf(
            "Setup imported. {missing} {noun} in the backup {verb} not on this PC.",
            &[
                ("missing", missing.to_string()),
                ("noun", crate::i18n::t(if missing == 1 { "library file" } else { "library files" }).to_string()),
                ("verb", crate::i18n::t(if missing == 1 { "is" } else { "are" }).to_string()),
            ],
        )
    } else {
        crate::i18n::t("Setup imported").to_string()
    }
}

/// The window frame the studio opens with: the remembered one if it still
/// overlaps a connected display and clears the 1100x660 minimum, else the
/// centred 1280x780 default.
fn saved_window_bounds(s: &crate::state::Settings, cx: &gpui::App) -> WindowBounds {
    if s.window_set
        && s.window_w >= 1100.0
        && s.window_h >= 660.0
        && s.window_x.is_finite()
        && s.window_y.is_finite()
    {
        let cx0 = s.window_x + s.window_w / 2.0;
        let cy0 = s.window_y + s.window_h / 2.0;
        let visible = cx.displays().iter().any(|d| {
            let db = d.bounds();
            let dx = f32::from(db.origin.x);
            let dy = f32::from(db.origin.y);
            cx0 >= dx
                && cx0 <= dx + f32::from(db.size.width)
                && cy0 >= dy
                && cy0 <= dy + f32::from(db.size.height)
        });
        if visible {
            let b = Bounds {
                origin: point(px(s.window_x), px(s.window_y)),
                size: size(px(s.window_w), px(s.window_h)),
            };
            return if s.window_max {
                WindowBounds::Maximized(b)
            } else {
                WindowBounds::Windowed(b)
            };
        }
    }
    WindowBounds::Windowed(Bounds::centered(None, size(px(1280.), px(780.)), cx))
}

fn main() {
    init_log();
    diagnostics::install_panic_log();
    // Resident stub mode: tray + hotkey only, no GPUI (see resident.rs).
    // Must run before any GPUI init — the whole point is staying tiny.
    let args: Vec<String> = std::env::args().collect();
    // Add-on Remove: rustyfiles runs `<exe> --uninstall` before it deletes the add-on folder.
    // Undo what the program put outside that folder: the "Start with Windows" Run value and
    // the engine's startup task, then stop the engine so the folder can go. The library and
    // settings in %LOCALAPPDATA%\RustyWallpaper stay.
    if args.iter().any(|a| a == "--uninstall") {
        resident::set_startup(false);
        let _ = engine::set_startup(false);
        let _ = engine::stop();
        std::process::exit(0);
    }
    if args.iter().any(|a| a == "--resident") {
        std::process::exit(resident::run());
    }
    // Setup backup without a window: same files and format as the Links tab.
    if args.iter().any(|a| a == "--export-setup") {
        let settings = state::load_settings();
        let files: Vec<String> = state::scan_library()
            .iter()
            .filter_map(|v| v.file_name().map(|n| n.to_string_lossy().into_owned()))
            .collect();
        match write_setup_file(&settings, &files) {
            Ok(path) => {
                println!("{path}");
                std::process::exit(0);
            }
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
    }
    if args.iter().any(|a| a == "--import-setup") {
        match read_setup_file() {
            Ok((_, missing)) => {
                println!("{}", setup_summary(missing));
                std::process::exit(0);
            }
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
    }
    SELECTOR_AT_BOOT.store(args.iter().any(|a| a == "--selector"), std::sync::atomic::Ordering::Relaxed);
    // The tray/hotkey stub outlives this process; spawn it now so
    // closing the studio never takes Win+T or the icon down with it.
    resident::ensure_running();
    // A rustyfiles add-on update leaves the logon entry naming the old version
    // folder; repair it off the UI thread so the next logon brings the
    // wallpaper up without opening the studio (issue #5).
    std::thread::spawn(resident::repair_startup);
    // frame-rust single-instance discipline: a second launch signals this
    // process's activation event and exits; the watcher thread in the
    // window view brings the window forward. `RW_STUDIO_ALLOW_MULTI`
    // opts out (dev/verification runs).
    let single_instance = if std::env::var_os("RW_STUDIO_ALLOW_MULTI").is_some() {
        None
    } else {
        match instance::SingleInstanceGuard::acquire() {
            Ok(Some(guard)) => Some(guard),
            Ok(None) => {
                // A studio is already up: a plain relaunch just
                // forwards (instance::acquire signaled activate);
                // `--selector` must also open the picker there.
                if SELECTOR_AT_BOOT.load(std::sync::atomic::Ordering::Relaxed) {
                    instance::signal_event(instance::SELECTOR_EVENT_NAME);
                }
                return;
            }
            Err(_) => None,
        }
    };
    // The guard must outlive the GPUI run; the constructor's watcher
    // thread reads the raw event handle out of this slot.
    if let Some(guard) = single_instance {
        let _ = SINGLE_INSTANCE.set(guard);
    }
    // rustyfiles' log discipline: studio.log rotates to studio.prev.log at 1 MiB.
    updater::rotate_studio_log(1024 * 1024);
    diagnostics::note_startup();
    // rustyfiles starts add-ons with `--theme <system|light|dark|black> --lang <code>`;
    // the look file (when rustyfiles wrote one) is read first, the flag is its fallback.
    let theme_arg = flag_value(&args, "--theme");
    let lang_arg = flag_value(&args, "--lang");
    gpui_kit::application()
        // The icons of the controls only: the studio draws its own from the Windows icon font.
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            // Inal Sans registers lazily when the setting (or the font
            // list) names it — no boot-time register_fonts (RF story).
            let ui_settings = load_settings();
            // Language: the look file names it below; before that, --lang (rustyfiles passes
            // the setting, `system` or a code) or the Windows UI language.
            crate::i18n::set_fallback_language(lang_arg.as_deref().unwrap_or("system"));
            crate::i18n::set_language(lang_arg.as_deref().unwrap_or("system"));
            // The look: rustyfiles' look.json when there is one (the add-on list's rule: the
            // theme, accent, font, text size, material and HyperGlass come from it), else the
            // --theme argument (`system` = Windows' own light/dark) with the studio's own
            // accent/font/text settings.
            let build = litewall_win::session::windows_build();
            let look_path = crate::look_file::resolve_path(
                std::env::var_os("RUSTYFILES_LOOK").as_deref(),
                std::env::current_exe()
                    .ok()
                    .and_then(|p| p.parent().map(|d| d.to_path_buf()))
                    .as_deref(),
            );
            let resolved = match look_path.as_deref().and_then(crate::look_file::load) {
                Some(f) => crate::look_file::resolve(&f, build),
                None => {
                    let system_dark = matches!(
                        cx.window_appearance(),
                        gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
                    );
                    // A RustyFiles from before look.json (1.3.3 and earlier) writes none: its
                    // settings.toml carries the theme, accent, material and glass numbers.
                    crate::look_file::legacy_resolved(system_dark, build).unwrap_or_else(|| {
                        crate::look_file::fallback(theme_arg.as_deref(), system_dark, &ui_settings, build)
                    })
                }
            };
            crate::i18n::set_look_language(resolved.language.as_deref());
            let want_font = resolved
                .font_family
                .clone()
                .unwrap_or_else(|| ui_settings.font_family.clone());
            crate::ui_font::prepare(&want_font, cx);
            let font_family = crate::ui_font::font(cx, &want_font).to_string();
            let text_px = crate::state::rem_for_percent(
                resolved.text_percent.unwrap_or(ui_settings.text_percent),
            );
            let p = resolved.palette;
            Theme::change(if p.dark { ThemeMode::Dark } else { ThemeMode::Light }, None, cx);
            sync_kit_theme(cx, &p);
            crate::ui_font::apply_to_theme(cx, &font_family, text_px);
            let look = Look {
                palette: p,
                material: resolved.material,
                glass: resolved.glass,
                hg: resolved.hg,
                hg_freeze: false,
                surface: resolved.hg[4],
                accent_base: resolved.accent_base,
                font_family: font_family.clone(),
                text_px,
            };
            let look_watch = crate::look_file::Watch::new(look_path);
            cx.on_window_closed(|cx, _| {
                glass::detach_attached();
                cx.quit();
            })
            .detach();
            // window icon: set after open via WM_SETICON (this GPUI's
            // WindowOptions has no icon field on Windows)
            let options = WindowOptions {
                window_bounds: Some(saved_window_bounds(&ui_settings, cx)),
                window_min_size: Some(size(px(1100.), px(660.))),
                window_background: look.material,
                ..TitleBar::window_options()
            };
            // the OS-level title (not the one drawn in the title bar): without it the window
            // has an empty title and desktop tools (cua-driver, Alt-Tab, accessibility) cannot
            // find it by name
            let mut options = options;
            let mut titlebar = options.titlebar.take().unwrap_or_default();
            titlebar.title = Some("RustyWallpaper".into());
            options.titlebar = Some(titlebar);
            gpui_kit::open_window(options, cx, move |window, cx| {
                cx.new(|cx| Studio::new(look, look_watch, window, cx))
            })
                .detach_and_log_err(cx);
        });
}
