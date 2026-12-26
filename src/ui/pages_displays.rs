//! Displays page (frame-rust's Displays view): the monitor canvas at
//! real relative geometry with each display's current wallpaper as its
//! poster, a Per Display / Clone / Span pivot, and one card per display
//! with the same assign stepper Preferences uses. Clicking a monitor
//! assigns the library's selected wallpaper to it; the card's ‹ ›
//! cycles videos then playlists (slideshow), Clear follows the shared
//! wallpaper. Every change persists + syncs to the engine at once
//! (`sync_monitor_assignments`), like Preferences.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::scroll::{Scrollbar, ScrollbarMode};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::glyph;
use crate::palette::Palette;
use crate::state::{library_kind, load_playlists, poster_for, poster_path, save_settings};
use crate::Studio;

/// Monitors as seen by GDI: (device name, width, height, primary,
/// virtual-desktop left, top). The device name (`\\.\DISPLAY1`) is the
/// same key the engine's assignments and `monitor_assignments` use.
fn local_monitors() -> Vec<(String, u32, u32, bool, i32, i32)> {
    use windows::Win32::Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW,
    };
    use windows::Win32::UI::WindowsAndMessaging::MONITORINFOF_PRIMARY;
    use windows::Win32::Foundation::{LPARAM, RECT};

    unsafe extern "system" fn collect(
        handle: HMONITOR,
        _dc: HDC,
        _rect: *mut RECT,
        opaque: LPARAM,
    ) -> windows::core::BOOL {
        let list = &mut *(opaque.0 as *mut Vec<(String, u32, u32, bool, i32, i32)>);
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(handle, &mut info.monitorInfo).as_bool() {
            let rc = info.monitorInfo.rcMonitor;
            if rc.right > rc.left && rc.bottom > rc.top {
                let name: String = info
                    .szDevice
                    .iter()
                    .take_while(|&&c| c != 0)
                    .map(|&c| char::from_u32(c as u32).unwrap_or('?'))
                    .collect();
                list.push((
                    name,
                    (rc.right - rc.left) as u32,
                    (rc.bottom - rc.top) as u32,
                    (info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY) != 0,
                    rc.left,
                    rc.top,
                ));
            }
        }
        windows::core::BOOL(1)
    }

    let mut list = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(collect),
            LPARAM(&mut list as *mut Vec<(String, u32, u32, bool, i32, i32)> as isize),
        );
    }
    list
}

/// Human display name from a raw device path / engine output id.
/// `\\?.\display#sam0cc8#...` and `\\.\DISPLAY1` both become
/// "Display N" by trailing UID number when present, else the raw tail
/// shortener. The raw string stays available as a tooltip — a normal
/// user never needs the GUID, but an operator can still copy it.
fn friendly_display_name(raw: &str, idx: usize, primary: bool) -> String {
    // Positional "Display N" — the number a user can point at. The uid
    // buried in the device path (`&uid4358`) read as "Display 4358",
    // which is worse than useless; the raw path lives in the tooltip.
    let _ = raw;
    let mut base = crate::i18n::tf("Display {n}", &[("n", (idx + 1).to_string())]);
    if primary {
        base.push_str(crate::i18n::t(" · Primary"));
    }
    base
}

impl Studio {
    pub(crate) fn render_displays(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.p;
        // Engine-reported outputs first; when the engine can't host
        // video (static-fallback under an ambiguous shell) its outputs
        // are empty but the monitors still exist — enumerate them
        // locally (same GDI walk the engine's mapping uses) so the
        // canvas and assign cards stay usable instead of blank.
        let mut monitors: Vec<(String, u32, u32, bool, i32, i32)> = self
            .playing
            .as_ref()
            .map(|n| n.monitors.clone())
            .unwrap_or_default();
        let detected_only = monitors.is_empty();
        if detected_only {
            monitors = local_monitors();
        }
        let live: std::collections::BTreeMap<String, String> = self
            .playing
            .as_ref()
            .map(|n| n.assignments.clone())
            .unwrap_or_default();
        let shared_path = self
            .selected
            .and_then(|i| self.videos.get(i))
            .map(|v| v.to_string_lossy().into_owned())
            .unwrap_or_default();
        let shown_for = |name: &str| -> String {
            live.get(name)
                .cloned()
                .filter(|x| !x.is_empty())
                .or_else(|| self.settings.monitor_assignments.get(name).cloned())
                .unwrap_or_else(|| shared_path.clone())
        };
        let display_name = |raw: &str| -> String {
            if let Some(pid) = raw.strip_prefix("playlist:") {
                load_playlists()
                    .iter()
                    .find(|l| l.id == pid)
                    .map(|l| format!("⧉ {}", l.name))
                    .unwrap_or_else(|| raw.to_string())
            } else {
                crate::file_name(raw)
            }
        };

        // ---- monitor canvas: rects at real relative geometry ----------
        let canvas = if monitors.is_empty() {
            div()
                .w_full()
                .h(px(180.))
                .rounded(px(5.))
                .border_1()
                .border_color(p.divider)
                .bg(p.tile_bg)
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .id("disp-empty-monitors")
                        .child(glyph('\u{E7F4}', 22., p.text_secondary))
                        .tooltip(crate::ui::tip::tip(
                            &p,
                            crate::i18n::t("No monitors yet. Apply a wallpaper, then reopen Displays."),
                        )),
                )
                .into_any_element()
        } else {
            let min_x = monitors.iter().map(|m| m.4).min().unwrap_or(0);
            let min_y = monitors.iter().map(|m| m.5).min().unwrap_or(0);
            let max_x = monitors.iter().map(|m| m.4 + m.1 as i32).max().unwrap_or(1);
            let max_y = monitors.iter().map(|m| m.5 + m.2 as i32).max().unwrap_or(1);
            let span_w = (max_x - min_x).max(1) as f32;
            let span_h = (max_y - min_y).max(1) as f32;
            let base_w = 640.0_f32;
            let base_h = (base_w * span_h / span_w).clamp(120.0, 300.0);
            let mut rects: Vec<AnyElement> = Vec::new();
            for (idx, (name, w, h, primary, x, y)) in monitors.iter().enumerate() {
                let name = name.clone();
                let shown = shown_for(&name);
                let poster = poster_path(std::path::Path::new(&shown));
                let has_poster = poster.exists();
                let left = base_w * ((x - min_x) as f32 / span_w);
                let top = base_h * ((y - min_y) as f32 / span_h);
                let rw = base_w * (*w as f32 / span_w);
                let rh = base_h * (*h as f32 / span_h);
                rects.push(
                    div()
                        .id(format!("disp-rect-{idx}"))
                        .absolute()
                        .left(px(left + 3.0))
                        .top(px(top + 3.0))
                        .w(px((rw - 6.0).max(34.0)))
                        .h(px((rh - 6.0).max(22.0)))
                        .rounded(px(5.))
                        .border_2()
                        .border_color(if *primary { p.accent } else { p.divider })
                        .overflow_hidden()
                        .bg(p.tile_bg)
                        .when(self.drop_target.as_deref() == Some(name.as_str()), |d| {
                            d.border_color(p.accent).bg(p.selection)
                        })
                        // GPUI runs a drag-move listener on every element in the
                        // tree, so the listener must test the pointer against
                        // its own bounds; whichever handler ran last used to win
                        // and the highlight landed on the wrong display.
                        .on_drag_move::<crate::WallpaperDrag>({
                            let name = name.clone();
                            cx.listener(
                                move |this,
                                      e: &DragMoveEvent<crate::WallpaperDrag>,
                                      _,
                                      cx| {
                                    if e.bounds.contains(&e.event.position) {
                                        if this.drop_target.as_deref() != Some(name.as_str()) {
                                            this.drop_target = Some(name.clone());
                                            cx.notify();
                                        }
                                    } else if this.drop_target.as_deref() == Some(name.as_str()) {
                                        this.drop_target = None;
                                        cx.notify();
                                    }
                                },
                            )
                        })
                        .on_drop::<crate::WallpaperDrag>({
                            let name = name.clone();
                            let label = friendly_display_name(&name, idx, *primary);
                            cx.listener(move |this, drag: &crate::WallpaperDrag, _, cx| {
                                this.drop_target = None;
                                let video = drag.path.clone();
                                this.settings.monitor_assignments.insert(
                                    name.clone(),
                                    video.to_string_lossy().into_owned(),
                                );
                                save_settings(&this.settings);
                                // The engine rejects an assignment whose poster
                                // is not a picture, and the studio hands it the
                                // video itself when no poster exists yet. A tile
                                // dropped here may never have drawn in Installed,
                                // so make its poster first, off the UI thread,
                                // then hand the assignment to the engine.
                                this.toast(
                                    crate::i18n::tf(
                                        "Set on {label}",
                                        &[("label", format!("{}", label.clone()))],
                                    ),
                                    cx,
                                );
                                cx.spawn(async move |this, cx| {
                                    cx.background_executor()
                                        .spawn(async move {
                                            let _ = crate::state::poster_for(&video);
                                        })
                                        .await;
                                    let _ = this.update(cx, |this, cx| {
                                        this.sync_monitor_assignments(cx);
                                        cx.notify();
                                    });
                                })
                                .detach();
                            })
                        })
                        .child(
                            v_flex()
                                .size_full()
                                .relative()
                                .when(has_poster, |d| {
                                    d.child(
                                        img(poster.clone())
                                            .w_full()
                                            .h_full()
                                            .object_fit(ObjectFit::Cover)
                                            .opacity(0.55),
                                    )
                                })
                                .child(
                                    div()
                                        .absolute()
                                        .left_0()
                                        .right_0()
                                        .bottom_0()
                                        .px(px(8.))
                                        .pb(px(6.))
                                        .pt(px(14.))
                                        .bg(linear_gradient(
                                            180.,
                                            linear_color_stop(
                                                Hsla { h: 0.0, s: 0.0, l: 0.0, a: 0.0 },
                                                0.,
                                            ),
                                            linear_color_stop(
                                                Hsla { h: 0.0, s: 0.0, l: 0.0, a: 0.85 },
                                                1.,
                                            ),
                                        ))
                                        .child(
                                            v_flex()
                                                .gap_0()
                                                .child(
                                                    div()
                                                        .id(format!("disp-name-{idx}"))
                                                        .text_sm()
                                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                                        .text_color(gpui_kit::hsla(0., 0., 1., 1.))
                                                        .truncate()
                                                        .tooltip(crate::ui::tip::tip(&p, name.clone()))
                                                        .child(friendly_display_name(&name, idx, *primary)),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(gpui_kit::hsla(0., 0., 1., 0.75))
                                                        .truncate()
                                                        .child(format!(
                                                            "{}×{} · {}",
                                                            w,
                                                            h,
                                                            display_name(&shown)
                                                        )),
                                                ),
                                        ),
                                ),
                        )
                        .into_any_element(),
                );
            }
            div()
                .relative()
                .w(px(base_w))
                .h(px(base_h))
                .max_w_full()
                .rounded(px(5.))
                .border_1()
                .border_color(p.divider)
                .bg(p.content_bg)
                .overflow_hidden()
                .children(rects)
                .into_any_element()
        };

        // ---- mode pivot -------------------------------------------------
        let mode_row = {
            let cur = self.settings.monitor_mode.clone();
            let seg = |value: &'static str, label: &'static str, cx: &mut Context<Self>| {
                let on = cur == value;
                div()
                    .id(format!("disp-mode-{value}"))
                    .px(px(10.))
                    .h(px(26.))
                    .rounded(px(3.))
                    .flex()
                    .items_center()
                    .text_sm()
                    .cursor_pointer()
                    .when(on, |d| {
                        d.bg(p.tile_hover)
                            .text_color(p.text)
                            .font_weight(gpui::FontWeight::MEDIUM)
                    })
                    .when(!on, |d| d.text_color(p.text_secondary).hover(|s| s.text_color(p.text)))
                    .child(crate::i18n::t(label))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.set_display_mode(value, cx);
                    }))
                    .into_any_element()
            };
            h_flex()
                .p(px(2.))
                .gap(px(2.))
                .rounded(px(4.))
                .border_1()
                .border_color(p.divider)
                .bg(p.tile_bg)
                .child(seg("per-monitor", crate::i18n::t("Per Display"), cx))
                .child(seg("duplicate", "Clone", cx))
                .child(seg("span", crate::i18n::t("Span All"), cx))
                .into_any_element()
        };

        // ---- per-display cards -------------------------------------------
        let mut cards: Vec<AnyElement> = Vec::new();
        for (idx, (name, w, h, primary, _, _)) in monitors.iter().enumerate() {
            let name = name.clone();
            let shown = shown_for(&name);
            let assigned = self.settings.monitor_assignments.contains_key(&name);
            let short = display_name(&shown);
            let kind = library_kind(std::path::Path::new(&shown));
            let fit_override = self.settings.monitor_fits.get(&name).cloned();
            let cur_fit = fit_override
                .clone()
                .unwrap_or_else(|| self.fit.name().to_string());
            let fit_title = crate::i18n::t(match cur_fit.as_str() {
                "fit" => "Fit",
                "stretch" => "Stretch",
                "center" => "Center",
                _ => "Fill",
            });
            let step = |this: &mut Self, name: &str, dir: i32, cx: &mut Context<Self>| {
                let lists = load_playlists();
                let total = this.videos.len() + lists.len();
                if total == 0 {
                    return;
                }
                let cur_raw = this.settings.monitor_assignments.get(name).cloned();
                let cur = match cur_raw.as_deref() {
                    Some(raw) if raw.starts_with("playlist:") => {
                        let pid = raw.strip_prefix("playlist:").unwrap_or("");
                        this.videos.len()
                            + lists.iter().position(|l| l.id == pid).unwrap_or(0)
                    }
                    Some(raw) => this
                        .videos
                        .iter()
                        .position(|v| v.to_string_lossy() == raw)
                        .unwrap_or_else(|| this.selected.unwrap_or(0)),
                    None => this.selected.unwrap_or_else(|| {
                        this.playing.as_ref().and_then(|n| {
                            this.videos
                                .iter()
                                .position(|v| v.to_string_lossy() == n.path)
                        }).unwrap_or(0)
                    }),
                };
                let next = ((cur as i32 + dir).rem_euclid(total as i32).max(0) as usize) % total;
                let value = if next < this.videos.len() {
                    let video = this.videos[next].clone();
                    if crate::state::is_shader(&video) {
                        // The engine draws a shader's picture: too slow for this thread.
                        cx.background_executor()
                            .spawn(async move { poster_for(&video) })
                            .detach();
                    } else {
                        let _ = poster_for(&video);
                    }
                    this.videos[next].to_string_lossy().into_owned()
                } else {
                    format!("playlist:{}", lists[next - this.videos.len()].id)
                };
                this.settings.monitor_assignments.insert(name.to_string(), value);
                save_settings(&this.settings);
                this.sync_monitor_assignments(cx);
                cx.notify();
            };
            cards.push(
                Self::card(
                    &p,
                    Some('\u{E7F4}'),
                    &format!(
                        "{} · {}×{}",
                        friendly_display_name(&name, idx, *primary),
                        w,
                        h
                    ),
                    &short,
                    h_flex()
                        .gap_1()
                        .items_center()
                        .child(
                            div()
                                .px(px(7.))
                                .py(px(2.))
                                .rounded(px(4.))
                                .border_1()
                                .border_color(p.divider)
                                .text_size(px(11.5))
                                .text_color(p.text_secondary)
                                .child(crate::i18n::t(kind)),
                        )
                        .child(Self::pref_button(
                            &p,
                            format!("disp-fit-{idx}"),
                            crate::i18n::tf("Fit: {fit_title}", &[("fit_title", format!("{}", fit_title))]),
                            fit_override.is_some(),
                            cx,
                            {
                                let n = name.clone();
                                let cur = cur_fit.clone();
                                move |this, cx| {
                                    let next = match cur.as_str() {
                                        "fill" => "fit",
                                        "fit" => "stretch",
                                        "stretch" => "center",
                                        _ => "fill",
                                    };
                                    this.settings.monitor_fits.insert(n.clone(), next.to_string());
                                    this.monitor_fits_dirty = true;
                                    save_settings(&this.settings);
                                    this.sync_monitor_assignments(cx);
                                    cx.notify();
                                }
                            },
                        ))
                        .child(Self::pref_button(
                            &p,
                            format!("disp-prev-{idx}"),
                            "‹".into(),
                            false,
                            cx,
                            {
                                let n = name.clone();
                                move |this, cx| step(this, &n, -1, cx)
                            },
                        ))
                        .child(Self::pref_button(
                            &p,
                            format!("disp-next-{idx}"),
                            "›".into(),
                            false,
                            cx,
                            {
                                let n = name.clone();
                                move |this, cx| step(this, &n, 1, cx)
                            },
                        ))
                        .child(Self::pref_button(
                            &p,
                            format!("disp-clear-{idx}"),
                            if assigned { crate::i18n::t("Shared").into() } else { "–".into() },
                            assigned,
                            cx,
                            {
                                let n = name.clone();
                                move |this, cx| {
                                    this.settings.monitor_assignments.remove(&n);
                                    save_settings(&this.settings);
                                    this.sync_monitor_assignments(cx);
                                    cx.notify();
                                }
                            },
                        ))
                        .into_any_element(),
                ),
            );
        }

        // ---- drag source: the library as a row of cards above the map ----
        // The Installed grid lives on another page, so this page carries its
        // own strip: click a card to pick it, or drag it onto a monitor on
        // the map (the monitor lights and takes it on drop).
        let drag_strip: AnyElement = if self.videos.is_empty() {
            div()
                .id("disp-add-from-installed")
                .flex()
                .items_center()
                .justify_center()
                .w(px(104.))
                .h(px(60.))
                .rounded(px(5.))
                .border_1()
                .border_color(p.divider)
                .bg(p.tile_bg)
                .cursor_pointer()
                .hover(|st| st.border_color(p.accent))
                .child(glyph('\u{E710}', 16., p.text_secondary))
                .tooltip(crate::ui::tip::tip(
                    &p,
                    crate::i18n::t("Add a wallpaper on Installed first; it shows up here to drag onto a display."),
                ))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.goto_page(crate::layout::PAGE_WALLPAPER, cx);
                }))
                .into_any_element()
        } else {
            let tiles: Vec<AnyElement> = self
                .videos
                .iter()
                .enumerate()
                .map(|(i, v)| {
                    let name = v
                        .file_name()
                        .map(|x| x.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let poster = poster_path(v);
                    let has_poster = poster.exists();
                    let chosen = self.selected == Some(i);
                    let kind = library_kind(v);
                    let drag_path = v.clone();
                    let drag_label = name.clone();
                    div()
                        .id(("disp-pick", i))
                        .relative()
                        .w(px(104.))
                        .h(px(60.))
                        .flex_none()
                        .rounded(px(5.))
                        .border_1()
                        .border_color(if chosen { p.accent } else { p.divider })
                        .overflow_hidden()
                        .bg(p.tile_bg)
                        .cursor_pointer()
                        .hover(|st| st.border_color(p.accent))
                        .when(has_poster, |d| {
                            d.child(
                                img(poster)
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
                                    .text_color(p.text_secondary)
                                    .child(crate::i18n::t(kind)),
                            )
                        })
                        .child(
                            div()
                                .absolute()
                                .left_0()
                                .right_0()
                                .bottom_0()
                                .px(px(4.))
                                .py(px(2.))
                                .bg(linear_gradient(
                                    180.,
                                    linear_color_stop(
                                        Hsla { h: 0.0, s: 0.0, l: 0.0, a: 0.0 },
                                        0.,
                                    ),
                                    linear_color_stop(
                                        Hsla { h: 0.0, s: 0.0, l: 0.0, a: 0.9 },
                                        1.,
                                    ),
                                ))
                                .child(
                                    div()
                                        .text_size(px(9.5))
                                        .text_color(gpui_kit::hsla(0., 0., 1., 0.95))
                                        .truncate()
                                        .child(name.clone()),
                                ),
                        )
                        .tooltip(crate::ui::tip::tip(
                            &p,
                            crate::i18n::tf(
                                "{name} · drag onto a display, or click to pick it",
                                &[("name", name.clone())],
                            ),
                        ))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.selected = Some(i);
                            cx.notify();
                        }))
                        .on_drag(
                            crate::WallpaperDrag { path: drag_path, label: drag_label },
                            |drag: &crate::WallpaperDrag, _, _, cx| {
                                let label = drag.label.clone();
                                cx.new(|_| crate::WallpaperGhost { label })
                            },
                        )
                        .into_any_element()
                })
                .collect();
            h_flex().w_full().flex_wrap().gap_1().children(tiles).into_any_element()
        };

        // Scroll contract, as on Preferences and Performance: outer v_flex
        // size_full -> relative flex_1 min_h_0 -> scroll body flex_1 min_h_0
        // size_full overflow_y_scroll. The old shape (relative flex_1 wrapper,
        // size_full scroll child, no outer column) left the scroll viewport
        // unbounded, so the wheel had nowhere to land.
        v_flex()
            .size_full()
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .id("displays-body")
                            .flex_1()
                            .min_h_0()
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.engine_scroll)
                            .child(
                            v_flex()
                                .w_full()
                                .max_w(px(1020.))
                                .mx_auto()
                                .px_5()
                                .py_4()
                                .gap_3()
                                .child(
                                    v_flex()
                                        .gap_0()
                                        .child(
                                            div()
                                                .text_lg()
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(p.text)
                                                .child(crate::i18n::t("Displays")),
                                        ),
                                )
                                .child(
                                    Self::card(
                                        &p,
                                        Some('\u{E7F4}'),
                                        crate::i18n::t("Layout mode"),
                                        "",
                                        mode_row,
                                    ),
                                )
                                .child(
                                    Self::card(
                                        &p,
                                        Some('\u{E8B9}'),
                                        "Wallpapers",
                                        "",
                                        drag_strip,
                                    ),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .p(px(13.))
                                        .rounded(px(8.))
                                        .border_1()
                                        .border_color(p.border)
                                        .bg(p.hover)
                                        .child(
                                    v_flex()
                                        .w_full()
                                        .gap_1()
                                        .child(div().w_full().flex().justify_center().child(canvas))
                                        .when(detected_only && !monitors.is_empty(), |d| {
                                            d.child(
                                                h_flex()
                                                    .w_full()
                                                    .gap_2()
                                                    .items_center()
                                                    .justify_center()
                                                    .child(Self::card_button(
                                                        &p,
                                                        "disp-apply-selected",
                                                        crate::i18n::t("Apply selected wallpaper").into(),
                                                        cx,
                                                        |this, cx| this.apply(cx),
                                                    ))
                                                    .child(
                                                        div()
                                                            .id("disp-studio-monitors")
                                                            .flex()
                                                            .items_center()
                                                            .child(glyph('\u{E946}', 13., p.text_secondary))
                                                            .tooltip(crate::ui::tip::tip(
                                                                &p,
                                                                crate::i18n::t("These monitors come from the studio because the engine isn't hosting video right now. Assignments apply once a wallpaper is playing."),
                                                            )),
                                                    ),
                                            )
                                        }),
                                ),
                                )
                                .children(cards),
                            ),
                    )
                    .child(
                        Scrollbar::vertical(&self.engine_scroll)
                            .id("displays-scrollbar")
                            .mode(ScrollbarMode::Always),
                    ),
            )
            .into_any_element()
    }
}
