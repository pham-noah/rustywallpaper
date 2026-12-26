//! Widgets page: layout picker (General / per-wallpaper), master
//! toggle/lock, the engine's 31-widget catalog (add), active instances
//! (show/hide/lock/remove/select), and the selected instance's
//! surface/accent/text/param/scale/opacity. Flow layout; every edit saves
//! the edited layout's profile and sends the whole `WidgetsSettings`
//! document only when that layout is the live one. `sc` is only consulted
//! for the right pane's width.

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::{Scrollbar, ScrollbarMode};
use gpui_kit::component::slider::{Slider, SliderEvent, SliderValue};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use std::time::Duration;

use crate::engine;
use crate::layout;
use crate::motion;
use crate::palette::Palette;
use crate::state::{self, save_settings};
use crate::{canon_wallpaper_key, glyph, Studio, WidgetLayoutKey};

/// PNG (width, height) from the file header — catalog thumbs need the
/// still's real aspect to avoid squashing; a stale/missing file falls
/// back to a 3:2 box.
fn image_dims(path: &std::path::Path) -> Option<(u32, u32)> {
    use std::io::Read;
    let mut f = std::fs::File::open(path).ok()?;
    let mut hdr = [0u8; 24];
    f.read_exact(&mut hdr).ok()?;
    if &hdr[..8] != b"\x89PNG\r\n\x1a\n" { return None; }
    let w = u32::from_be_bytes([hdr[16], hdr[17], hdr[18], hdr[19]]);
    let h = u32::from_be_bytes([hdr[20], hdr[21], hdr[22], hdr[23]]);
    if w == 0 || h == 0 { None } else { Some((w, h)) }
}

/// Renders a widget preview PNG for `key` (catalog slug or instance uid),
/// using the engine's own preview renderer — the same code the desktop
/// renders with, so the studio thumbnail matches what you'll get.
/// Returns the PNG path (cached next to the other state files).
fn widget_preview_png(key: &str, entry: &litewall_core::widgets::WidgetCatalogEntry, inst: Option<&litewall_core::widgets::WidgetInstance>) -> Option<std::path::PathBuf> {
    let still = litewall_win::widgets::render_widget_preview_still(entry, inst)?;
    let dir = state::dir().join("widget-previews");
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join(format!("{key}.png"));
    litewall_win::imaging::save_png_from_bgra(&still.pixels, still.width, still.height, &path, 480, 480).ok()?;
    Some(path)
}

/// Where each catalogue preview is kept, with its size when it is there already.
fn catalog_preview_files() -> std::collections::HashMap<&'static str, (std::path::PathBuf, Option<(u32, u32)>)> {
    let dir = state::dir().join("widget-previews");
    litewall_core::widgets::WIDGET_CATALOG
        .iter()
        .map(|entry| {
            let path = dir.join(format!("{}.png", entry.slug));
            let dims = image_dims(&path);
            (entry.slug, (path, dims))
        })
        .collect()
}

/// Draws the catalogue previews. They show fixed sample data, so one build of the studio
/// draws them the same every time: a set it already left on disk is kept until the program
/// or the installed fonts change.
fn draw_catalog_previews() {
    let changed = |path: std::path::PathBuf| {
        std::fs::metadata(path).and_then(|m| Ok((m.len(), m.modified()?))).ok()
    };
    let fonts = std::path::Path::new(&std::env::var_os("WINDIR").unwrap_or_default()).join("Fonts");
    let made_by = format!("{:?} {:?}", std::env::current_exe().ok().and_then(changed), changed(fonts));
    let stamp = state::dir().join("widget-previews").join("made-by.txt");
    let kept = std::fs::read_to_string(&stamp).is_ok_and(|text| text == made_by);
    let mut complete = true;
    for entry in litewall_core::widgets::WIDGET_CATALOG {
        let path = stamp.with_file_name(format!("{}.png", entry.slug));
        if !(kept && path.is_file()) {
            complete &= widget_preview_png(entry.slug, entry, None).is_some();
        }
    }
    if complete && !kept {
        let _ = std::fs::write(&stamp, made_by);
    }
    litewall_win::widgets::release_widget_preview_canvas();
}

/// The widget's native render size in px at its chosen scale — the big
/// preview must show the widget at print size, not thumbnailed down.
pub(crate) fn widget_native_px(
    entry: &litewall_core::widgets::WidgetCatalogEntry,
    inst: &litewall_core::widgets::WidgetInstance,
) -> (u32, u32) {
    let (w, h) = inst.scaled_size();
    let _ = entry;
    (u32::from(w), u32::from(h))
}

/// Hi-res still for the big Preview tab: renders at native size with no
/// downscale cap, keeping the premultiplied BGRA so text stays crisp.
/// Falls back to a capped-downscale save when the native canvas fails.
pub(crate) fn widget_preview_png_hires(
    key: &str,
    entry: &litewall_core::widgets::WidgetCatalogEntry,
    inst: Option<&litewall_core::widgets::WidgetInstance>,
) -> Option<std::path::PathBuf> {
    let dir = state::dir().join("widget-previews");
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join(format!("{key}-hires.png"));
    if let Some(still) = litewall_win::widgets::render_widget_preview_still(entry, inst) {
        if litewall_win::imaging::save_png_from_bgra(
            &still.pixels,
            still.width,
            still.height,
            &path,
            4096,
            4096,
        )
        .is_ok()
        {
            return Some(path);
        }
    }
    widget_preview_png(&format!("{key}-hires"), entry, inst)
}

/// Preview PNG for a catalog entry (cached in `widget_previews` after
/// the first render; renders synchronously on first use — the preview
/// renderer is pure D2D over BGRA pixels, tens of ms).
pub(crate) fn widget_catalog_preview(
    previews: &mut std::collections::HashMap<String, std::path::PathBuf>,
    entry: &litewall_core::widgets::WidgetCatalogEntry,
) -> Option<std::path::PathBuf> {
    if let Some(p) = previews.get(entry.slug) {
        if p.is_file() {
            return Some(p.clone());
        }
    }
    let p = widget_preview_png(entry.slug, entry, None)?;
    previews.insert(entry.slug.to_string(), p.clone());
    Some(p)
}

/// Every field the preview renderer reads, as one string: any edit
/// changes it and so changes the preview's content-hashed file name.
fn widget_look_stamp(w: &litewall_core::widgets::WidgetInstance) -> String {
    format!(
        "{}|{}|{}|{}|{}|{}|{}|{}",
        w.uid, w.kind, w.surface, w.accent_rgb, w.text_mode, w.scale_pct, w.opacity_pct, w.param
    )
}

fn widget_stamp_hash(s: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

impl Studio {
    /// Unbiased (Mica) delegate; see the doc on the `wgt_` helper.
    pub(crate) fn wgt_heading(p: &Palette, text: &str) -> AnyElement {
        Self::pref_heading(p, text)
    }

    /// Preview PNG for one instance at its current look, rendered by the
    /// engine's own widget renderer (the same pixels the desktop draws).
    /// The file name carries a hash of every field the renderer reads, so
    /// an edited field renders to a NEW path — overwriting one path left
    /// the element showing the first decoded picture (the stale preview).
    /// Render is spawned once per look; the map entry lands next notify.
    pub(crate) fn widget_instance_preview(
        &mut self,
        w: &litewall_core::widgets::WidgetInstance,
        cx: &mut Context<Self>,
    ) -> Option<std::path::PathBuf> {
        let map_key = format!("sel-{}-hires", w.uid);
        let Some(entry) = litewall_core::widgets::find_catalog(&w.kind) else {
            return None;
        };
        let stamp = widget_look_stamp(w);
        if self.widget_preview_stamps.get(&w.uid) != Some(&stamp) {
            self.widget_preview_stamps.insert(w.uid.clone(), stamp.clone());
            let key = format!("sel-{}-{:016x}", w.uid, widget_stamp_hash(&stamp));
            let uid2 = w.uid.clone();
            let map_key2 = map_key.clone();
            let w2 = w.clone();
            cx.spawn(async move |this, cx| {
                let rendered = cx
                    .background_executor()
                    .spawn(async move {
                        let path = widget_preview_png_hires(&key, entry, Some(&w2));
                        litewall_win::widgets::release_widget_preview_canvas();
                        path
                    })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    if let Some(pp) = rendered {
                        let old = this.widget_previews.insert(map_key2, pp.clone());
                        if let Some(old) = old {
                            if old != pp {
                                let _ = std::fs::remove_file(old);
                            }
                        }
                        // drop any older look's renders of this instance
                        let dir = state::dir().join("widget-previews");
                        if let Ok(rd) = std::fs::read_dir(&dir) {
                            let prefix = format!("sel-{}-", uid2);
                            for e in rd.flatten() {
                                let n = e.file_name().to_string_lossy().into_owned();
                                if n.starts_with(&prefix) && n.ends_with("-hires.png") {
                                    let p = e.path();
                                    if p != pp {
                                        let _ = std::fs::remove_file(p);
                                    }
                                }
                            }
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        self.widget_previews
            .get(&map_key)
            .filter(|p| p.is_file())
            .cloned()
    }

    /// Unbiased (Mica) delegate; see the doc on the `wgt_` helper.
    pub(crate) fn wgt_caption(p: &Palette, text: &str) -> AnyElement {
        Self::pref_caption(p, text)
    }

    /// Unbiased (Mica) delegate; see the doc on the `wgt_` helper.
    pub(crate) fn wgt_button(
        p: &Palette,
        id: impl Into<ElementId>,
        label: String,
        on: bool,
        cx: &mut Context<Self>,
        pick: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        Self::pref_button(p, id, label, on, cx, pick)
    }

    /// Display-short filename: keep head + tail so long wallpaper names
    /// never overflow their card/button (tooltip carries the full name
    /// where the button widget supports it; the card title truncates).
    pub(crate) fn short_name(name: &str) -> String {
        let n = name.chars().count();
        if n <= 26 {
            name.to_string()
        } else {
            let head: String = name.chars().take(15).collect();
            let tail: String = name.chars().skip(n - 8).collect();
            format!("{head}…{tail}")
        }
    }

    pub(crate) fn render_widgets(&mut self, sc: &layout::Scene, cx: &mut Context<Self>) -> AnyElement {
        let p = self.p;
        let muted = p.text_secondary;
        let border = p.divider;
        let hover = p.hover;
        let sel_bg = p.selection;

        let Some(cfg) = self.widgets_cfg.clone() else {
            return div().child(crate::i18n::t("Widgets settings unavailable")).into_any_element();
        };

        // ---- left column: master, catalog, active ----
        let mut left_kids: Vec<AnyElement> = Vec::new();
        left_kids.push(Self::wgt_heading(&p, crate::i18n::t("Desktop widgets")));
        // Layout picker: General (every wallpaper) or a per-wallpaper
        // layout. Picking a by-hand layout stops auto-following the
        // playing wallpaper until "Follow playing" is clicked.
        {
            let playing_path = self.playing.as_ref().map(|n| n.path.clone()).unwrap_or_default();
            let live = self.live_layout_key(&playing_path);
            let edit_label = match &self.widget_edit {
                WidgetLayoutKey::General => crate::i18n::tf("Layout: {name}", &[("name", crate::i18n::t("General").to_string())]),
                WidgetLayoutKey::Wallpaper(k) => {
                    let name = std::path::Path::new(k)
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| k.clone());
                    crate::i18n::tf("Layout: {name}", &[("name", Self::short_name(&name))])
                }
            };
            let is_live = self.widget_edit == live;
            left_kids.push(
                Self::card(
                    &p,
                    Some('\u{E8A9}'),
                    &format!(
                        "{}{}",
                        edit_label,
                        if is_live { crate::i18n::t(" · live") } else { crate::i18n::t(" · not live") }
                    ),
                    "",
                    if playing_path.is_empty() {
                        div().into_any_element()
                    } else {
                        let mut layout_row: Vec<AnyElement> = Vec::new();
                        let on_general = self.widget_edit == WidgetLayoutKey::General;
                        let key = canon_wallpaper_key(&playing_path);
                        let on_specific = self.widget_edit == WidgetLayoutKey::Wallpaper(key.clone());
                        let has_specific = self.widget_profiles.wallpapers.contains_key(&key);
                        let pname = std::path::Path::new(&playing_path)
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_else(|| playing_path.clone());
                        layout_row.push(Self::wgt_button(
                            &p,
                            "wgt-layout-general",
                            crate::i18n::t("General").into(),
                            on_general,
                            cx,
                            |this, cx| {
                                this.widget_switch_edit(WidgetLayoutKey::General, true, cx);
                            },
                        ));
                        let playing_path_for_layout = playing_path.clone();
                        layout_row.push(Self::wgt_button(
                            &p,
                            "wgt-layout-playing",
                            if has_specific {
                                Self::short_name(&pname)
                            } else {
                                crate::i18n::tf("+ New for {name}", &[("name", Self::short_name(&pname))])
                            },
                            on_specific,
                            cx,
                            move |this, cx| {
                                let key = canon_wallpaper_key(&playing_path_for_layout);
                                if !this.widget_profiles.wallpapers.contains_key(&key) {
                                    let g = this.widget_profiles.general.clone();
                                    this.widget_profiles.wallpapers.insert(key.clone(), g);
                                }
                                this.widget_switch_edit(WidgetLayoutKey::Wallpaper(key), true, cx);
                            },
                        ));
                        if self.widget_edit_manual {
                            layout_row.push(Self::wgt_button(
                                &p,
                                "wgt-layout-follow",
                                crate::i18n::t("Follow playing").into(),
                                false,
                                cx,
                                |this, cx| {
                                    this.widget_edit_manual = false;
                                    let path = this
                                        .playing
                                        .as_ref()
                                        .map(|n| n.path.clone())
                                        .unwrap_or_default();
                                    let live = this.live_layout_key(&path);
                                    this.widget_switch_edit(live, false, cx);
                                },
                            ));
                        }
                        h_flex().w_full().flex_wrap().gap_1().children(layout_row).into_any_element()
                    },
                ),
            );
            if matches!(self.widget_edit, WidgetLayoutKey::General) && !playing_path.is_empty() {
                let key = canon_wallpaper_key(&playing_path);
                if self.widget_profiles.wallpapers.contains_key(&key) {
                    let pname = std::path::Path::new(&playing_path)
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| playing_path.clone());
                    left_kids.push(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(crate::i18n::tf(
                                "{name} has its own layout. Edits to General don't affect it.",
                                &[("name", pname.clone())],
                            ))
                            .into_any_element(),
                    );
                }
            }
        }

        left_kids.push(
            Self::card(
                &p,
                Some('\u{E74C}'),
                crate::i18n::t("Desktop widgets"),
                "",
                self.switch_control(&p, "wgt-master", self.settings.show_widgets, cx, |this, cx| {
                    this.settings.show_widgets = !this.settings.show_widgets;
                    save_settings(&this.settings);
                    if let Some(c) = this.widgets_cfg.as_mut() { c.enabled = this.settings.show_widgets; }
                    this.send_widgets_config(cx);
                    cx.notify();
                }),
            ),
        );
        left_kids.push(
            Self::card(
                &p,
                Some('\u{E72E}'),
                crate::i18n::t("Lock all widgets"),
                "",
                self.switch_control(&p, "wgt-lock", cfg.global_locked, cx, |this, cx| {
                    if let Some(c) = this.widgets_cfg.as_mut() { c.global_locked = !c.global_locked; }
                    this.send_widgets_config(cx);
                    cx.notify();
                }),
            ),
        );
        if let Some(note) = self.playing.as_ref().map(|n| n.widgets_note.clone()) {
            if !note.is_empty() {
                left_kids.push(div().text_xs().text_color(muted).child(note).into_any_element());
            }
        }

        left_kids.push(Self::wgt_caption(
            &p,
            &crate::i18n::tf("ACTIVE ON DESKTOP · {n}", &[("n", cfg.widgets.len().to_string())]),
        ));
        let mut act_rows: Vec<AnyElement> = Vec::new();
        for (i, w) in cfg.widgets.iter().enumerate() {
            let uid = w.uid.clone();
            // Row-select closure below moves `uid`; capture its own copy
            // up front so the exit-animation id after the row build can
            // still name this widget.
            let uid_anim = uid.clone();
            let uid_vis = uid.clone();
            let uid_lock = uid.clone();
            let uid_del = uid.clone();
            let kind = w.kind.clone();
            let name = self
                .widget_profiles
                .labels
                .get(&uid)
                .filter(|s| !s.is_empty())
                .cloned()
                .unwrap_or_else(|| {
                    litewall_core::widgets::find_catalog(&kind)
                        .map(|e| crate::i18n::t(e.name).to_string())
                        .unwrap_or_else(|| kind.clone())
                });
            let on = self.widget_sel.as_deref() == Some(uid.as_str());
            let anim_id = self.widget_anim_id(&uid);
            // the widget's own render at its current look, as the row thumb
            let thumb_path = self.widget_instance_preview(w, cx);
            let row_el: AnyElement = h_flex()
                    .id(format!("{}-{}", "wgt-act", uid))
                    .w_full()
                    .min_h(px(68.))
                    .px_2p5()
                    .py_2()
                    .gap_2()
                    .rounded(px(10.))
                    .border_1()
                    .border_color(if on { p.accent } else { p.border })
                    .bg(if on { sel_bg } else { p.hover })
                    .hover(|s| s.bg(p.pressed))
                    .items_center()
                    .cursor_pointer()
                    .child(
                        div()
                            .w(px(68.))
                            .h(px(40.))
                            .flex_none()
                            .rounded(px(6.))
                            .overflow_hidden()
                            .border_1()
                            .border_color(p.border)
                            .bg(rgb(0x141414))
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(!w.enabled, |d| d.opacity(0.4))
                            .child(match &thumb_path {
                                Some(path) => img(path.clone())
                                    .w_full()
                                    .h_full()
                                    .object_fit(ObjectFit::Contain)
                                    .into_any_element(),
                                None => glyph('\u{E8A9}', 16., muted).into_any_element(),
                            }),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_sm()
                                            .line_height(px(16.))
                                            .line_clamp(2)
                                            .child(name.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted)
                                    .truncate()
                                    .child(crate::i18n::tf(
                                        "{state} · {scale}% · @{x},{y}",
                                        &[
                                            ("state", crate::i18n::t(if w.enabled { "shown" } else { "hidden" }).to_string()),
                                            ("scale", w.scale_pct.to_string()),
                                            ("x", w.x.to_string()),
                                            ("y", w.y.to_string()),
                                        ],
                                    ))
                                    .when(w.locked || cfg.global_locked, |d| {
                                        d.child(crate::i18n::t(" · locked"))
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .id(format!("wgt-act-vis-{uid_vis}"))
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(24.))
                            .h(px(24.))
                            .rounded(px(6.))
                            .text_color(if w.enabled { p.accent } else { muted })
                            .hover(|s| s.bg(hover))
                            .child(glyph(if w.enabled { '\u{E7B3}' } else { '\u{E7ED}' }, 14., if w.enabled { p.accent } else { muted }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                if let Some(c) = this.widgets_cfg.as_mut() {
                                    if let Some(inst) = c.widgets.iter_mut().find(|x| x.uid == uid_vis) {
                                        inst.enabled = !inst.enabled;
                                    }
                                }
                                this.send_widgets_config(cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .id(format!("wgt-act-lock-{uid_lock}"))
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(24.))
                            .h(px(24.))
                            .rounded(px(6.))
                            .text_color(if w.locked { p.accent } else { muted })
                            .hover(|s| s.bg(hover))
                            .child(glyph(if w.locked { '\u{E72E}' } else { '\u{E72B}' }, 14., if w.locked { p.accent } else { muted }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                if let Some(c) = this.widgets_cfg.as_mut() {
                                    if let Some(inst) = c.widgets.iter_mut().find(|x| x.uid == uid_lock) {
                                        inst.locked = !inst.locked;
                                    }
                                }
                                this.send_widgets_config(cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .id(format!("wgt-act-del-{uid_del}"))
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(32.))
                            .h(px(32.))
                            .rounded(px(6.))
                            .text_color(muted)
                            .bg(p.hover)
                            .hover(|s| s.bg(p.pressed).text_color(p.danger))
                            .child(glyph('\u{E711}', 13., muted))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                // X deletes fast (Noah's call): the desktop
                                // window goes now; the studio row keeps its
                                // ~180 ms exit fade (widget_dying) instead of
                                // popping — speed AND choreography.
                                this.mark_widget_dying(&uid_del);
                                if let Some(c) = this.widgets_cfg.as_mut() {
                                    c.widgets.retain(|x| x.uid != uid_del);
                                }
                                if this.widget_delete_armed.as_deref() == Some(uid_del.as_str()) {
                                    this.widget_delete_armed = None;
                                }
                                if this.widget_sel.as_deref() == Some(uid_del.as_str()) {
                                    this.widget_sel = None;
                                }
                                this.widget_profiles.labels.remove(&uid_del);
                                crate::save_widget_profiles(&this.widget_profiles);
                                this.send_widgets_config(cx);
                                this.toast(crate::i18n::t("Widget deleted"), cx);
                                cx.notify();
                            })),
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.widget_delete_armed = None;
                        this.widget_sel = Some(uid.clone());
                        if let Some(inst) = this
                            .widgets_cfg
                            .as_ref()
                            .and_then(|c| c.widgets.iter().find(|x| x.uid == uid).cloned())
                        {
                            this.widget_sync_fields(&inst, window, cx);
                        }
                        let _ = i;
                        cx.notify();
                    }))
                    .into_any_element();
            let row_el = if self.animations() {
                if let Some((_, exit_gen, _)) = self.widget_dying.get(&uid_anim) {
                    let eg = *exit_gen;
                    div()
                        .w_full()
                        .child(row_el)
                        .with_animation(
                            (gpui::SharedString::from(uid_anim.clone()), eg + usize::MAX / 2),
                            Animation::new(Duration::from_millis(180))
                                .with_easing(motion::ease_out_quint()),
                            |el, tt| el.opacity(1.0 - tt).mt(px(6.0 * tt)),
                        )
                        .into_any_element()
                } else if let Some(aid) = anim_id.clone() {
                    div()
                        .w_full()
                        .child(row_el)
                        .with_animation(
                            aid,
                            Animation::new(Duration::from_millis(motion::ENTRANCE_MS))
                                .with_easing(motion::ease_out_quint()),
                            |el, tt| el.opacity(tt).mt(px(6.0 * (1.0 - tt))),
                        )
                        .into_any_element()
                } else {
                    row_el
                }
            } else {
                row_el
            };
            act_rows.push(row_el);
        }
        if act_rows.is_empty() {
            act_rows.push(
                div()
                    .id("wgt-empty-active")
                    .w_full()
                    .h(px(56.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(border)
                    .bg(p.tile_bg)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(glyph('\u{E710}', 16., muted))
                    .tooltip(crate::ui::tip::tip(
                        &p,
                        crate::i18n::t("No widgets yet. Add one from the catalog below."),
                    ))
                    .into_any_element(),
            );
        }
        left_kids.push(v_flex().w_full().gap_1().children(act_rows).into_any_element());

        left_kids.push(
            h_flex()
                .w_full()
                .gap_1()
                .child(Self::card_button(&p, "wgt-show-all", "Show all".into(), cx, |this, cx| {
                    if let Some(c) = this.widgets_cfg.as_mut() {
                        for w in &mut c.widgets { w.enabled = true; }
                    }
                    this.send_widgets_config(cx);
                    cx.notify();
                }))
                .child(Self::card_button(&p, "wgt-hide-all", "Hide all".into(), cx, |this, cx| {
                    if let Some(c) = this.widgets_cfg.as_mut() {
                        for w in &mut c.widgets { w.enabled = false; }
                    }
                    this.send_widgets_config(cx);
                    cx.notify();
                }))
                .child(Self::card_button(
                    &p,
                    "wgt-clear",
                    if self.widget_clear_armed
                        .map(|at| at.elapsed() < std::time::Duration::from_secs(4))
                        .unwrap_or(false)
                    {
                        crate::i18n::t("Click again to clear all").into()
                    } else {
                        crate::i18n::t("Clear all").into()
                    },
                    cx,
                    |this, cx| {
                        let armed = this.widget_clear_armed
                            .map(|at| at.elapsed() < std::time::Duration::from_secs(4))
                            .unwrap_or(false);
                        if !armed {
                            this.widget_clear_armed = Some(std::time::Instant::now());
                            cx.notify();
                            return;
                        }
                        this.widget_clear_armed = None;
                        let mut removed: Vec<String> = Vec::new();
                        if let Some(c) = this.widgets_cfg.as_mut() {
                            removed = c.widgets.iter().map(|w| w.uid.clone()).collect();
                            c.widgets.clear();
                        }
                        for uid in removed {
                            this.widget_profiles.labels.remove(&uid);
                        }
                        crate::save_widget_profiles(&this.widget_profiles);
                        this.widget_sel = None;
                        this.widget_delete_armed = None;
                        this.send_widgets_config(cx);
                        this.toast(crate::i18n::t("All widgets cleared"), cx);
                        cx.notify();
                    },
                ))
                .into_any_element(),
        );

        left_kids.push(
            Self::card_button(&p, "wgt-starter", "Add starter pack".into(), cx, |this, cx| {
                let pack = litewall_core::widgets::WidgetsSettings::starter_pack(1920, 1080);
                let mut born: Vec<String> = Vec::new();
                if let Some(c) = this.widgets_cfg.as_mut() {
                    c.enabled = true;
                    for w in pack.widgets {
                        if !c.widgets.iter().any(|x| x.uid == w.uid) {
                            born.push(w.uid.clone());
                            c.widgets.push(w);
                        }
                    }
                }
                for uid in born { this.mark_widget_born(&uid); }
                this.send_widgets_config(cx);
                cx.notify();
            }),
        );

        let mut cat_rows: Vec<AnyElement> = Vec::new();
        // The paths go in at once and the pictures are drawn off the UI thread (tens of ms each
        // x 31 = a visible tab-switch stall); their sizes follow when they are all on disk.
        if self.catalog_previews.is_empty() {
            self.catalog_previews = catalog_preview_files();
            cx.spawn(async move |this, cx| {
                cx.background_executor().spawn(async { draw_catalog_previews() }).await;
                let _ = this.update(cx, |this, cx| {
                    this.catalog_previews = catalog_preview_files();
                    cx.notify();
                });
            })
            .detach();
        }
        for entry in litewall_core::widgets::WIDGET_CATALOG {
            let slug = entry.slug.to_string();
            let name = entry.name.to_string();
            let summary = entry.summary.to_string();
            let num = entry.number;
            let preview = self.catalog_previews.get(entry.slug).cloned();
            cat_rows.push(
                h_flex()
                    .id(format!("wgt-cat-{slug}"))
                    .w_full()
                    .h(px(54.))
                    .px_3()
                    .gap_2()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(p.border)
                    .bg(p.hover)
                    .hover(|s| s.bg(p.pressed))
                    .items_center()
                    .child(match preview {
                        // The widget at its REAL aspect on a dark stage.
                        // The old 72x36 box squashed 340x116 clocks to
                        // mush and the lightest card fill swallowed
                        // every dark widget entirely — "the preview
                        // shows nothing useful" (Noah). Box height follows
                        // the still's own aspect (max 44px); the stage
                        // fill is fixed dark so Clear/transparent widgets
                        // read, in both themes.
                        Some((path, dims)) => {
                            let (iw, ih) = dims.unwrap_or((3, 2));
                            let aspect = (iw.max(1) as f32) / (ih.max(1) as f32);
                            let bw = 88.0f32;
                            let bh = (bw / aspect).clamp(28.0, 48.0);
                            div()
                                .w(px(bw))
                                .h(px(bh))
                                .flex_none()
                                .rounded(px(4.))
                                .overflow_hidden()
                                .bg(gpui_kit::hsla(0., 0., 0.08, 1.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(img(path).w_full())
                                .into_any_element()
                        }
                        None => div()
                            .w(px(88.))
                            .h(px(36.))
                            .flex_none()
                            .rounded(px(4.))
                            .bg(gpui_kit::hsla(0., 0., 0.08, 1.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(div().text_xs().text_color(p.text_secondary).child("…"))
                            .into_any_element(),
                    })
                    .child(
                        div()
                            .w(px(28.))
                            .flex_none()
                            .text_xs()
                            .text_color(muted)
                            .child(format!("#{num}")),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
                            .child(div().text_sm().truncate().child(crate::i18n::t(&name).to_string()))
                            .child(div().text_xs().text_color(muted).truncate().child(crate::i18n::t(&summary).to_string())),
                    )
                    .child(div().text_color(muted).child(glyph('\u{E710}', 12., muted)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        let Some(entry) = litewall_core::widgets::find_catalog(&slug) else { return };
                        let mut new_uid: Option<String> = None;
                        if let Some(c) = this.widgets_cfg.as_mut() {
                            let uid = c.next_uid(entry.slug);
                            let (x, y) = c.suggest_position(
                                i32::from(entry.default_w),
                                i32::from(entry.default_h),
                                1920,
                                1080,
                            );
                            c.widgets.push(litewall_core::widgets::WidgetInstance::from_catalog(
                                entry,
                                uid.clone(),
                                x,
                                y,
                            ));
                            new_uid = Some(uid);
                        }
                        if let Some(uid) = new_uid {
                            this.mark_widget_born(&uid);
                            this.widget_delete_armed = None;
                            this.widget_sel = Some(uid.clone());
                            if let Some(inst) = this.widgets_cfg.as_ref().and_then(|c| c.widgets.iter().find(|x| x.uid == uid).cloned()) {
                                this.widget_sync_fields(&inst, window, cx);
                            }
                            this.toast(crate::i18n::t("Widget added. Drag it on the desktop to place it."), cx);
                        }
                        this.send_widgets_config(cx);
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        left_kids.push(v_flex().w_full().gap_1().children(cat_rows).into_any_element());

        // ---- middle pane: see it. Board of your widgets when none is
        // selected (click = edit that one); the selected widget fitted
        // when one is, at a readable size, in a scroll pane so a big
        // widget can never push Delete off the window again.
        let preview_pane = {
            let sel_inst = self
                .widget_sel
                .clone()
                .and_then(|uid| cfg.widgets.iter().find(|w| w.uid == uid).cloned());
            let mut pk: Vec<AnyElement> = Vec::new();
            match &sel_inst {
                None => {
                    let mut board: Vec<AnyElement> = Vec::new();
                    for w in &cfg.widgets {
                        match self.widget_instance_preview(w, cx) {
                            Some(path) => board.push({
                                let card_el: AnyElement = div()
                                    .id(format!("wgt-board-{}", w.uid))
                                    .w_full()
                                    .rounded(px(8.))
                                    .overflow_hidden()
                                    .border_1()
                                    .border_color(border)
                                    .cursor_pointer()
                                    .child(img(path).w_full())
                                    .into_any_element();
                                if self.animations() {
                                    if let Some((_, exit_gen, _)) = self.widget_dying.get(&w.uid) {
                                        let eg = *exit_gen;
                                        div()
                                            .w_full()
                                            .child(card_el)
                                            .with_animation(
                                                (gpui::SharedString::from(w.uid.clone()), eg + usize::MAX / 2),
                                                Animation::new(Duration::from_millis(180))
                                                    .with_easing(motion::ease_out_quint()),
                                                |el, tt| el.opacity(1.0 - tt).mt(px(6.0 * tt)),
                                            )
                                            .into_any_element()
                                    } else if let Some(aid) = self.widget_anim_id(&w.uid) {
                                        div()
                                            .w_full()
                                            .child(card_el)
                                            .with_animation(
                                                aid,
                                                Animation::new(Duration::from_millis(motion::ENTRANCE_MS))
                                                    .with_easing(motion::ease_out_quint()),
                                                |el, tt| el.opacity(tt).mt(px(6.0 * (1.0 - tt))),
                                            )
                                            .into_any_element()
                                    } else {
                                        card_el
                                    }
                                } else {
                                    card_el
                                }
                            }),
                            None => board.push(
                                div()
                                    .w_full()
                                    .h(px(56.))
                                    .rounded(px(8.))
                                    .border_1()
                                    .border_color(border)
                                    .bg(p.tile_bg)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_sm()
                                    .text_color(muted)
                                    .child(litewall_core::widgets::find_catalog(&w.kind).map(|e| crate::i18n::t(e.name).to_string()).unwrap_or_else(|| w.kind.clone()))
                                    .into_any_element(),
                            ),
                        }
                    }
                    pk.push(Self::wgt_heading(&p, crate::i18n::t("Your widgets")));
                    if board.is_empty() {
                        pk.push(
                            div()
                                .id("wgt-empty-board")
                                .w_full()
                                .h(px(110.))
                                .rounded(px(8.))
                                .border_1()
                                .border_color(border)
                                .bg(p.tile_bg)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(glyph('\u{E8A9}', 22., muted))
                                .tooltip(crate::ui::tip::tip(
                                    &p,
                                    crate::i18n::t("Nothing placed yet. Add a widget from the catalog on the left, or press Add starter pack."),
                                ))
                                .into_any_element(),
                        );
                    } else {
                        pk.push(v_flex().w_full().gap_2().children(board).into_any_element());
                    }
                }
                Some(w) => {
                    let entry = litewall_core::widgets::find_catalog(&w.kind);
                    let hires_path = self.widget_instance_preview(w, cx);
                    let (nw, nh) = entry
                        .map(|e| widget_native_px(e, w))
                        .unwrap_or((240, 120));
                    let label_txt = self
                        .widget_profiles
                        .labels
                        .get(&w.uid)
                        .filter(|s| !s.is_empty())
                        .cloned()
                        .unwrap_or_else(|| {
                            litewall_core::widgets::find_catalog(&w.kind)
                                .map(|e| crate::i18n::t(e.name).to_string())
                                .unwrap_or_else(|| w.kind.clone())
                        });
                    pk.push(
                        div()
                            .text_sm()
                            .text_color(p.text)
                            .child(crate::i18n::tf(
                                "{label} · {uid} · native {w}x{h} px",
                                &[
                                    ("label", label_txt),
                                    ("uid", w.uid.clone()),
                                    ("w", nw.to_string()),
                                    ("h", nh.to_string()),
                                ],
                            ))
                            .into_any_element(),
                    );
                    if let Some(path) = hires_path {
                        let drag_x = w.x;
                        let drag_y = w.y;
                        let native_w = nw as f32;
                        let bounds_store = self.widget_preview_bounds.clone();
                        pk.push(
                            div()
                                .id("wgt-preview-img")
                                .relative()
                                .w_full()
                                .rounded(px(8.))
                                .overflow_hidden()
                                .border_1()
                                .border_color(border)
                                .bg(p.tile_bg)
                                .child(
                                    canvas(
                                        move |b, _, _| {
                                            *bounds_store.borrow_mut() = Some(b);
                                        },
                                        |_, _, _, _| {},
                                    )
                                    .absolute()
                                    .top_0()
                                    .left_0()
                                    .size_full(),
                                )
                                .child(img(path).w_full().h_auto())
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, ev: &MouseDownEvent, _window, cx| {
                                        let disp_w = this
                                            .widget_preview_bounds
                                            .borrow()
                                            .map(|b| f32::from(b.size.width))
                                            .unwrap_or(0.0);
                                        if disp_w > 1.0 && native_w > 0.0 {
                                            this.widget_preview_drag = Some((
                                                drag_x,
                                                drag_y,
                                                f32::from(ev.position.x),
                                                f32::from(ev.position.y),
                                                native_w / disp_w,
                                            ));
                                            cx.stop_propagation();
                                            cx.notify();
                                        }
                                    }),
                                )
                                .into_any_element(),
                        );
                    } else {
                        pk.push(
                            div()
                                .text_sm()
                                .text_color(muted)
                                .child(crate::i18n::t("Rendering preview…"))
                                .into_any_element(),
                        );
                    }
                    // A delete here too, same one-click as the row X.
                    let uid_del = w.uid.clone();
                    let del_name = litewall_core::widgets::find_catalog(&w.kind)
                        .map(|e| crate::i18n::t(e.name).to_string())
                        .unwrap_or_else(|| w.kind.clone());
                        pk.push(
                            div()
                                .id("wgt-delete")
                                .h(px(32.))
                                .px_4()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(6.))
                                .text_sm()
                                .cursor_pointer()
                                .tab_index(0)
                                .active(|s| s.opacity(0.8))
                                .bg(p.hover)
                                .border_1()
                                .border_color(p.border)
                                .text_color(p.danger)
                                .hover(|s| s.bg(p.pressed))
                                .child(crate::i18n::tf("Delete {del_name}", &[("del_name", format!("{}", del_name))]))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    // One click, same as the row X (with its exit fade).
                                    this.mark_widget_dying(&uid_del);
                                    if let Some(c) = this.widgets_cfg.as_mut() {
                                        c.widgets.retain(|x| x.uid != uid_del);
                                    }
                                    if this.widget_delete_armed.as_deref() == Some(uid_del.as_str()) {
                                        this.widget_delete_armed = None;
                                    }
                                    if this.widget_sel.as_deref() == Some(uid_del.as_str()) {
                                        this.widget_sel = None;
                                    }
                                    this.send_widgets_config(cx);
                                    this.toast(crate::i18n::t("Widget deleted"), cx);
                                    cx.notify();
                                }))
                                .into_any_element(),
                        );
                }
            }
            div()
                .relative()
                .flex_1()
                .min_w_0()
                .h_full()
                .min_h_0()
                .rounded(px(10.))
                .border_1()
                .border_color(border)
                .bg(p.content_bg)
                .child(
                    v_flex()
                        .id("widget-preview-body")
                        .size_full()
                        .overflow_y_scroll()
                        .track_scroll(&self.widget_preview_scroll)
                        .px_4()
                        .py_3()
                        .gap_2()
                        .children(pk),
                )
                .child(
                    Scrollbar::vertical(&self.widget_preview_scroll)
                        .id("widget-preview-scrollbar")
                        .mode(ScrollbarMode::Scrolling),
                )
                .into_any_element()
        };


        let left_pane = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .min_h_0()
            .rounded(px(10.))
            .border_1()
            .border_color(border)
            .bg(p.content_bg)
            .child(
                v_flex()
                    .id("widgets-body")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.widgets_scroll)
                    .px_4()
                    .py_3()
                    .gap_2()
                    .children(left_kids),
            )
            .child(
                Scrollbar::vertical(&self.widgets_scroll)
                    .id("widgets-scrollbar")
                    .mode(ScrollbarMode::Scrolling),
            )
            .into_any_element();
        // ---- right column: selected instance editor ----
        let sel_inst = self
            .widget_sel
            .as_ref()
            .and_then(|uid| cfg.widgets.iter().find(|w| &w.uid == uid).cloned());
        let mut rk: Vec<AnyElement> = Vec::new();
        rk.push(Self::wgt_heading(&p, crate::i18n::t("Widget editor")));
        match &sel_inst {
            None => rk.push(
                div()
                    .id("wgt-empty-editor")
                    .w_full()
                    .h(px(110.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(border)
                    .bg(p.tile_bg)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(glyph('\u{E70F}', 22., muted))
                    .tooltip(crate::ui::tip::tip(
                        &p,
                        crate::i18n::t("Pick a widget on the left to edit it here. Its preview shows in the middle."),
                    ))
                    .into_any_element(),
            ),
                        Some(w) => {
                    let name = self
                        .widget_profiles
                        .labels
                        .get(&w.uid)
                        .filter(|s| !s.is_empty())
                        .cloned()
                        .unwrap_or_else(|| {
                            litewall_core::widgets::find_catalog(&w.kind)
                                .map(|e| crate::i18n::t(e.name).to_string())
                                .unwrap_or_else(|| w.kind.clone())
                        });
                    let eff_locked = w.locked || cfg.global_locked;
                    rk.push(
                        v_flex()
                            .gap_0p5()
                            .child(div().text_sm().child(format!("{name} ({})", w.uid)))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted)
                                    .child(crate::i18n::tf(
                                        "{state} · {lock} · @{x},{y}{label}",
                                        &[
                                            ("state", crate::i18n::t(if w.enabled { "shown" } else { "hidden" }).to_string()),
                                            ("lock", if eff_locked { crate::i18n::t("locked").to_string() } else { crate::i18n::t("unlocked · drag on desktop").to_string() }),
                                            ("x", w.x.to_string()),
                                            ("y", w.y.to_string()),
                                            (
                                                "label",
                                                if self.widget_profiles.labels.get(&w.uid).map(|s| !s.is_empty()).unwrap_or(false) {
                                                    crate::i18n::tf(
                                                        " · {name}",
                                                        &[(
                                                            "name",
                                                            litewall_core::widgets::find_catalog(&w.kind)
                                                                .map(|e| crate::i18n::t(e.name).to_string())
                                                                .unwrap_or_else(|| w.kind.clone()),
                                                        )],
                                                    )
                                                } else {
                                                    String::new()
                                                },
                                            ),
                                        ],
                                    )),
                            )
                            .into_any_element(),
                    );
                    rk.push(Self::card_block(
                        &p,
                        "Name",
                        "",
                        div()
                            .w_full()
                            .h(px(28.))
                            .px_2()
                            .rounded(px(6.))
                            .border_1()
                            .border_color(border)
                            .bg(p.tile_bg)
                            .flex()
                            .items_center()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(Input::new(&self.widget_label_state).appearance(false).px_0())
                            .into_any_element(),
                    ));
                            // Position: numeric X/Y (Enter to save) + snap presets below.
                // One card: title/desc left, the two fields right; the
                // drag hint stays as the card description's second line
                // by appending it under the hint div below the card.
                let pos_desc: String = if eff_locked {
                    crate::i18n::t("Type X and Y, then press Enter. Unlock it (padlock in the list) to drag it on the desktop instead.").to_string()
                } else {
                    crate::i18n::t("Drag it on the desktop, or type X and Y and press Enter.").to_string()
                };
                let axis_field = |state: &gpui::Entity<InputState>, letter: &'static str| {
                    h_flex()
                        .gap_1()
                        .items_center()
                        .child(div().text_sm().text_color(muted).child(letter))
                        .child(
                            div()
                                .w(px(64.))
                                .h(px(28.))
                                .px_2()
                                .rounded(px(6.))
                                .border_1()
                                .border_color(border)
                                .bg(p.tile_bg)
                                .flex()
                                .items_center()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .child(Input::new(state).appearance(false).px_0()),
                        )
                        .into_any_element()
                };
                rk.push(Self::card(
                    &p,
                    None,
                    "Position",
                    &pos_desc,
                    h_flex()
                        .gap_2()
                        .child(axis_field(&self.widget_x_state, "X"))
                        .child(axis_field(&self.widget_y_state, "Y"))
                        .into_any_element(),
                ));
                // Monitor assignment: the engine places widgets by virtual-
                // desktop x/y, so picking a monitor translates the widget's
                // current offset into that monitor's coordinate space.
                // "" = auto (leave coordinates alone).
                let monitors: Vec<(String, u32, u32, bool, i32, i32)> = self
                    .playing
                    .as_ref()
                    .map(|n| n.monitors.clone())
                    .unwrap_or_default();
                let mon_label = |m: &(String, u32, u32, bool, i32, i32), i: usize| -> String {
                    crate::i18n::tf(
                        "Monitor {n} {w}x{h}{primary}",
                        &[
                            ("n", (i + 1).to_string()),
                            ("w", m.1.to_string()),
                            ("h", m.2.to_string()),
                            ("primary", if m.3 { crate::i18n::t(" (primary)").to_string() } else { String::new() }),
                        ],
                    )
                };
                let mut mon_btns: Vec<AnyElement> = Vec::new();
                {
                    let uid_a = w.uid.clone();
                    let on_auto = w.monitor.is_empty();
                    mon_btns.push(Self::wgt_button(&p, "wgt-mon-auto", "Auto".into(), on_auto, cx, move |this, cx| {
                        let uid = uid_a.clone();
                        if let Some(c) = this.widgets_cfg.as_mut() {
                            if let Some(inst) = c.widgets.iter_mut().find(|x| x.uid == uid) {
                                inst.monitor = String::new();
                            }
                        }
                        this.send_widgets_config(cx);
                        cx.notify();
                    }));
                    for (i, m) in monitors.iter().enumerate() {
                        let m_name = m.0.clone();
                        let (ml, mt, mw, mh) = (m.4, m.5, m.1 as i32, m.2 as i32);
                        let on_m = w.monitor == m.0;
                        let uid_b = w.uid.clone();
                        mon_btns.push(Self::wgt_button(&p, format!("wgt-mon-{i}"), mon_label(m, i), on_m, cx, move |this, cx| {
                            let uid = uid_b.clone();
                            if let Some(c) = this.widgets_cfg.as_mut() {
                                if let Some(inst) = c.widgets.iter_mut().find(|x| x.uid == uid).cloned() {
                                    let rel_x = (inst.x - ml).max(0);
                                    let rel_y = (inst.y - mt).max(0);
                                    if let Some(m2) = c.widgets.iter_mut().find(|x| x.uid == uid) {
                                        m2.monitor = m_name.clone();
                                        m2.x = ml + rel_x.min((mw - 64).max(0));
                                        m2.y = mt + rel_y.min((mh - 36).max(0));
                                    }
                                }
                            }
                            this.send_widgets_config(cx);
                            cx.notify();
                        }));
                    }
                }
                rk.push(Self::card(
                    &p,
                    None,
                    "Monitor",
                    crate::i18n::t("The display this widget sits on."),
                    h_flex().flex_wrap().gap_1().children(mon_btns).into_any_element(),
                ));
                let mut surf_row: Vec<AnyElement> = Vec::new();
                for (id, label) in litewall_core::widgets::WIDGET_SURFACES {
                    let id_s = id.to_string();
                    let on = w.surface == id_s;
                    let uid = w.uid.clone();
                    surf_row.push(
                        div()
                            .id(format!("{}-{}", "wgt-surf", id_s))
                            .flex_1()
                            .h(px(28.))
                            .px_2()
                            .rounded(px(6.))
                            .border_1()
                            .border_color(border)
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_sm()
                            .bg(if on { p.accent } else { p.tile_bg })
                            .text_color(if on { p.accent_text } else { p.text_secondary })
                            .when(on, |d| d.font_weight(gpui::FontWeight::SEMIBOLD))
                            .when(!on, |d| d.hover(|s| s.bg(p.tile_hover)))
                            .child(crate::i18n::t(if *label == "Clear" { "Transparent" } else { *label }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                if let Some(c) = this.widgets_cfg.as_mut() {
                                    if let Some(inst) = c.widgets.iter_mut().find(|x| x.uid == uid) {
                                        inst.surface = id_s.clone();
                                    }
                                }
                                this.send_widgets_config(cx);
                                cx.notify();
                            }))
                            .into_any_element(),
                    );
                }
                rk.push(Self::card(
                    &p,
                    None,
                    "Surface",
                    crate::i18n::t("Auto matches the wallpaper. Glass, Nothing, Clear and Obsidian set the backing."),
                    h_flex().flex_1().min_w_0().flex_wrap().gap_1().children(surf_row).into_any_element(),
                ));

                let mut acc_row: Vec<AnyElement> = Vec::new();
                for (label, rgb) in litewall_core::widgets::WIDGET_ACCENT_PRESETS {
                    let rgb = *rgb;
                    let on = w.accent_rgb == rgb;
                    let uid = w.uid.clone();
                    let sw = gpui_kit::rgb(rgb);
                    acc_row.push(
                        div()
                            .id(format!("wgt-acc-{}", label))
                            .flex_1()
                            .h(px(32.))
                            .gap_1()
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .text_xs()
                            .text_color(if on { p.text } else { p.text_secondary })
                            .child(
                                div()
                                    .size(px(18.))
                                    .rounded_full()
                                    .border_2()
                                    .border_color(if on { p.accent } else { border })
                                    .bg(sw),
                            )
                            .child(crate::i18n::t(*label))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                if let Some(c) = this.widgets_cfg.as_mut() {
                                    if let Some(inst) = c.widgets.iter_mut().find(|x| x.uid == uid) {
                                        inst.accent_rgb = rgb;
                                    }
                                }
                                this.send_widgets_config(cx);
                                cx.notify();
                            }))
                            .into_any_element(),
                    );
                }
                rk.push(Self::card(
                    &p,
                    None,
                    "Accent",
                    "",
                    h_flex()
                        .flex_1().min_w_0().flex_wrap()
                        .gap_1()
                        .items_center()
                        .children(acc_row)
                        .child(
                            div()
                                .w(px(76.))
                                .h(px(28.))
                                .px_2()
                                .rounded(px(6.))
                                .border_1()
                                .border_color(border)
                                .bg(p.tile_bg)
                                .flex()
                                .items_center()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .child(Input::new(&self.widget_accent_state).appearance(false).px_0()),
                        )
                        .into_any_element(),
                ));

                let mut ink_row: Vec<AnyElement> = Vec::new();
                for (id, label) in [("auto", "Auto"), ("light", "Light"), ("dark", "Dark")] {
                    let on = w.text_mode == id;
                    let uid = w.uid.clone();
                    ink_row.push(
                        div()
                            .id(format!("{}-{}", "wgt-ink", id))
                            .flex_1()
                            .h(px(28.))
                            .px_2()
                            .rounded(px(6.))
                            .border_1()
                            .border_color(border)
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_sm()
                            .bg(if on { p.accent } else { p.tile_bg })
                            .text_color(if on { p.accent_text } else { p.text_secondary })
                            .when(on, |d| d.font_weight(gpui::FontWeight::SEMIBOLD))
                            .when(!on, |d| d.hover(|s| s.bg(p.tile_hover)))
                            .child(label)
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                if let Some(c) = this.widgets_cfg.as_mut() {
                                    if let Some(inst) = c.widgets.iter_mut().find(|x| x.uid == uid) {
                                        inst.text_mode = id.to_string();
                                    }
                                }
                                this.send_widgets_config(cx);
                                cx.notify();
                            }))
                            .into_any_element(),
                    );
                }
                rk.push(Self::card(
                    &p,
                    None,
                    crate::i18n::t("Text ink"),
                    crate::i18n::t("Auto picks ink that reads on the surface."),
                    h_flex().flex_1().min_w_0().flex_wrap().gap_1().children(ink_row).into_any_element(),
                ));

                let mut snap_row: Vec<AnyElement> = Vec::new();
                for (id, label) in litewall_core::widgets::WIDGET_SNAP_PRESETS {
                    let id_s = id.to_string();
                    let on = false;
                    let uid = w.uid.clone();
                    snap_row.push(
                        div()
                            .id(format!("{}-{}", "wgt-snap", id_s))
                            .flex_1()
                            .h(px(28.))
                            .px_2()
                            .rounded(px(6.))
                            .border_1()
                            .border_color(border)
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_xs()
                            .bg(p.tile_bg)
                            .text_color(p.text_secondary)
                            .hover(|s| s.bg(p.tile_hover))
                            .child(crate::i18n::t(*label))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                if let Some(c) = this.widgets_cfg.as_mut() {
                                    if let Some(inst) = c.widgets.iter_mut().find(|x| x.uid == uid).cloned() {
                                        let entry = litewall_core::widgets::find_catalog(&inst.kind);
                                        let (ew, eh) = entry
                                            .map(|e| (i32::from(e.default_w), i32::from(e.default_h)))
                                            .unwrap_or((240, 120));
                                        // Snap within the widget's own monitor
                                        // (1920x1080 fallback when unknown).
                                        let (ox, oy, vw, vh) = this
                                            .playing
                                            .as_ref()
                                            .and_then(|n| {
                                                n.monitors
                                                    .iter()
                                                    .find(|m| m.0 == inst.monitor)
                                                    .or_else(|| n.monitors.first())
                                            })
                                            .map(|m| (m.4, m.5, m.1 as i32, m.2 as i32))
                                            .unwrap_or((0, 0, 1920, 1080));
                                        let (nx, ny) = litewall_core::widgets::snap_position(
                                            &id_s, ew, eh, ox, oy, vw, vh,
                                        );
                                        if let Some(m) = c.widgets.iter_mut().find(|x| x.uid == uid) {
                                            m.x = nx;
                                            m.y = ny;
                                        }
                                    }
                                }
                                this.send_widgets_config(cx);
                                cx.notify();
                            }))
                            .into_any_element(),
                    );
                }
                rk.push(Self::card(
                    &p,
                    None,
                    crate::i18n::t("Snap position"),
                    crate::i18n::t("Jump it to a corner or edge of its monitor."),
                    h_flex().flex_wrap().gap_1().children(snap_row).into_any_element(),
                ));

                let param_entry = litewall_core::widgets::find_catalog(&w.kind);
                let param_label = param_entry.map(|e| e.param_label).unwrap_or("Option");
                // Real controls per param kind — the old design was ONE
                // free-text box whose meaning silently changed per widget
                // (24h/12h? cities? cpu/gpu/ram?), Enter-to-save with no
                // validation and no feedback. Known-choice params get
                // segments; numbers get +/- steppers; free text stays a
                // field but saves on blur too (InputEvent::Blur) with a
                // toast. Unknown-city typos previously fell back to
                // London silently; world_clock now validates (see below).
                let param_control: AnyElement = match w.kind.as_str() {
                    // time format toggle (all clocks)
                    "mond_clock" | "valli_clock" | "glass_pill_clock" | "flip_clock"
                    | "nothing_clock" => {
                        let cur = if w.param.trim().eq_ignore_ascii_case("12h") { "12h" } else { "24h" };
                        Self::pref_segment(
                            &p,
                            "wgt-fmt",
                            &[("24h", "24-hour"), ("12h", "12-hour")],
                            cur,
                            cx,
                            |this, v| {
                                if let (Some(uid), Some(cfg)) = (this.widget_sel.clone(), this.widget_cfg_mut()) {
                                    if let Some(inst) = cfg.widgets.iter_mut().find(|x| x.uid == uid) {
                                        inst.param = v.to_string();
                                    }
                                }
                                this.widget_send_pending = true;
                            },
                        )
                    }
                    // twin dials metric
                    "nothing_twin_dials" => {
                        let cur = w.param.trim().to_ascii_lowercase();
                        let cur = if ["cpu", "gpu", "ram"].contains(&cur.as_str()) { cur.as_str() } else { "cpu" };
                        Self::pref_segment(
                            &p,
                            "wgt-metric",
                            &[("cpu", "CPU"), ("gpu", "GPU"), ("ram", "RAM")],
                            cur,
                            cx,
                            |this, v| {
                                if let (Some(uid), Some(cfg)) = (this.widget_sel.clone(), this.widget_cfg_mut()) {
                                    if let Some(inst) = cfg.widgets.iter_mut().find(|x| x.uid == uid) {
                                        inst.param = v.to_string();
                                    }
                                }
                                this.widget_send_pending = true;
                            },
                        )
                    }
                    // sparkline metric
                    "sparkline_graph" => {
                        let cur = w.param.trim().to_ascii_lowercase();
                        let cur = if ["cpu", "gpu", "ram", "net"].contains(&cur.as_str()) { cur.as_str() } else { "cpu" };
                        Self::pref_segment(
                            &p,
                            "wgt-spark",
                            &[("cpu", "CPU"), ("gpu", "GPU"), ("ram", "RAM"), ("net", "Net")],
                            cur,
                            cx,
                            |this, v| {
                                if let (Some(uid), Some(cfg)) = (this.widget_sel.clone(), this.widget_cfg_mut()) {
                                    if let Some(inst) = cfg.widgets.iter_mut().find(|x| x.uid == uid) {
                                        inst.param = v.to_string();
                                    }
                                }
                                this.widget_send_pending = true;
                            },
                        )
                    }
                    // calendar first-day
                    "month_calendar" => {
                        let cur = if w.param.trim().eq_ignore_ascii_case("sun") { "sun" } else { "mon" };
                        Self::pref_segment(
                            &p,
                            "wgt-cal",
                            &[("mon", "Monday"), ("sun", "Sunday")],
                            cur,
                            cx,
                            |this, v| {
                                if let (Some(uid), Some(cfg)) = (this.widget_sel.clone(), this.widget_cfg_mut()) {
                                    if let Some(inst) = cfg.widgets.iter_mut().find(|x| x.uid == uid) {
                                        inst.param = v.to_string();
                                    }
                                }
                                this.widget_send_pending = true;
                            },
                        )
                    }
                    // focus goal minutes stepper
                    "nothing_uptime" => {
                        let cur: i32 = w.param.trim().parse().unwrap_or(25);
                        let minus = Self::pref_button(&p, "wgt-focus-minus", "−".into(), false, cx, |this, cx| {
                            if let (Some(uid), Some(cfg)) = (this.widget_sel.clone(), this.widget_cfg_mut()) {
                                if let Some(inst) = cfg.widgets.iter_mut().find(|x| x.uid == uid) {
                                    let v: i32 = inst.param.trim().parse().unwrap_or(25);
                                    inst.param = (v - 5).clamp(5, 180).to_string();
                                }
                            }
                            this.send_widgets_config(cx);
                            cx.notify();
                        });
                        let plus = Self::pref_button(&p, "wgt-focus-plus", "+".into(), false, cx, |this, cx| {
                            if let (Some(uid), Some(cfg)) = (this.widget_sel.clone(), this.widget_cfg_mut()) {
                                if let Some(inst) = cfg.widgets.iter_mut().find(|x| x.uid == uid) {
                                    let v: i32 = inst.param.trim().parse().unwrap_or(25);
                                    inst.param = (v + 5).clamp(5, 180).to_string();
                                }
                            }
                            this.send_widgets_config(cx);
                            cx.notify();
                        });
                        h_flex()
                            .w_full()
                            .gap_1()
                            .items_center()
                            .child(minus)
                            .child(div().flex_1().min_w_0().truncate().text_sm().text_color(p.text).child(crate::i18n::tf("{n} minutes", &[("n", cur.to_string())])))
                            .child(plus)
                            .into_any_element()
                    }
                    // world clock: city pickers. A search field filters the
                    // known-city list and the list sits in a short scrolled
                    // box — the old inline dump of every city flooded the page.
                    "world_clock" => {
                        let cities = litewall_core::widgets::parse_world_cities(&w.param);
                        let query = self.widget_city_query.read(cx).value().trim().to_lowercase();
                        let mut rows: Vec<AnyElement> = Vec::new();
                        for slot in 0..3usize {
                            let cur = cities.get(slot).map(|(l, _)| l.clone()).unwrap_or_default();
                            let slotv = cur.clone();
                            let menu_open = self.widget_wx_menu == Some(slot);
                            let btn = div()
                                .id(format!("wgt-wx-btn-{slot}"))
                                .h(px(28.))
                                .px_2()
                                .flex()
                                .items_center()
                                .gap_2()
                                .rounded(px(6.))
                                .bg(p.tile_bg)
                                .border_1()
                                .border_color(border)
                                .cursor_pointer()
                                .hover(|s| s.bg(p.tile_hover))
                                .child(div().flex_1().min_w_0().truncate().text_sm().text_color(p.text).child(if cur.is_empty() { crate::i18n::tf("City {n}", &[("n", (slot + 1).to_string())]) } else { cur.clone() }))
                                .child(glyph('\u{E70D}', 10., muted))
                                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    let open = this.widget_wx_menu != Some(slot);
                                    this.widget_wx_menu = if open { Some(slot) } else { None };
                                    if open {
                                        this.widget_city_query.update(cx, |st, cx| st.set_value("", window, cx));
                                    }
                                    cx.notify();
                                }));
                            let mut col = v_flex().gap_1().child(h_flex().gap_1().items_center().child(div().w(px(56.)).flex_none().text_xs().text_color(muted).child(crate::i18n::tf("City {n}", &[("n", (slot + 1).to_string())]))).child(btn));
                            if menu_open {
                                let mut items: Vec<AnyElement> = Vec::new();
                                let mut add_city = |name: String, label: String| {
                                    let sel = !name.is_empty() && name.eq_ignore_ascii_case(&slotv);
                                    items.push(
                                        div()
                                            .id(format!("wgt-wx-{slot}-{}", if name.is_empty() { "clear".to_string() } else { name.replace(' ', "_") }))
                                            .h(px(24.))
                                            .px_2()
                                            .flex()
                                            .items_center()
                                            .rounded(px(4.))
                                            .cursor_pointer()
                                            .text_xs()
                                            .when(sel, |d| d.bg(p.selection).text_color(p.text))
                                            .when(!sel, |d| d.text_color(muted).hover(|s| s.bg(p.hover)))
                                            .child(crate::i18n::t(&label).to_string())
                                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                                if let (Some(uid), Some(cfg)) = (this.widget_sel.clone(), this.widget_cfg_mut()) {
                                                    if let Some(inst) = cfg.widgets.iter_mut().find(|x| x.uid == uid) {
                                                        let mut parts: Vec<String> = litewall_core::widgets::parse_world_cities(&inst.param).iter().map(|(l, _)| l.clone()).collect();
                                                        while parts.len() <= slot { parts.push(String::new()); }
                                                        parts[slot] = name.clone();
                                                        let kept: Vec<String> = parts.into_iter().filter(|s| !s.is_empty()).collect();
                                                        inst.param = kept.join(",");
                                                    }
                                                }
                                                this.widget_wx_menu = None;
                                                this.widget_city_query.update(cx, |st, cx| st.set_value("", window, cx));
                                                this.send_widgets_config(cx);
                                                cx.notify();
                                            }))
                                            .into_any_element(),
                                    );
                                };
                                if !slotv.is_empty() {
                                    add_city(String::new(), crate::i18n::t("Clear").to_string());
                                }
                                let mut shown = 0usize;
                                for k in litewall_core::widgets::WORLD_CITY_NAMES.iter() {
                                    if !query.is_empty() && !k.to_lowercase().contains(&query) {
                                        continue;
                                    }
                                    shown += 1;
                                    add_city((*k).to_string(), (*k).to_string());
                                }
                                if shown == 0 {
                                    items.push(div().h(px(24.)).px_2().flex().items_center().text_xs().text_color(muted).child(crate::i18n::t("No city matches")).into_any_element());
                                }
                                let list = div()
                                    .id(format!("wgt-wx-list-{slot}"))
                                    .w_full()
                                    .max_h(px(160.))
                                    .overflow_y_scroll()
                                    .child(v_flex().gap_0p5().children(items));
                                col = col.child(
                                    v_flex()
                                        .w_full()
                                        .gap_1()
                                        .rounded(px(6.))
                                        .border_1()
                                        .border_color(border)
                                        .bg(p.card_bg)
                                        .p(px(2.))
                                        .child(
                                            div()
                                                .w_full()
                                                .h(px(26.))
                                                .px_2()
                                                .rounded(px(4.))
                                                .bg(p.tile_bg)
                                                .flex()
                                                .items_center()
                                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                                .child(Input::new(&self.widget_city_query).appearance(false).px_0()),
                                        )
                                        .child(list),
                                );
                            }
                            rows.push(col.into_any_element());
                        }
                        v_flex().w_full().gap_2().children(rows).into_any_element()
                    }
                    // weather / summary city: Auto follows this PC, or a city from the list
                    "nothing_weather" | "smart_summary" => {
                        let cur = w.param.trim().to_string();
                        let is_auto = cur.is_empty() || cur.eq_ignore_ascii_case("auto");
                        let query = self.widget_city_query.read(cx).value().trim().to_lowercase();
                        let menu_open = self.widget_wx_menu == Some(0);
                        let btn = div()
                            .id("wgt-wc-city-btn")
                            .h(px(28.))
                            .px_2()
                            .flex()
                            .items_center()
                            .gap_2()
                            .rounded(px(6.))
                            .bg(p.tile_bg)
                            .border_1()
                            .border_color(border)
                            .cursor_pointer()
                            .hover(|s| s.bg(p.tile_hover))
                            .child(div().flex_1().min_w_0().truncate().text_sm().text_color(p.text).child(if is_auto { crate::i18n::t("Auto").to_string() } else { cur.clone() }))
                            .child(glyph('\u{E70D}', 10., muted))
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                let open = this.widget_wx_menu != Some(0);
                                this.widget_wx_menu = if open { Some(0) } else { None };
                                if open {
                                    this.widget_city_query.update(cx, |st, cx| st.set_value("", window, cx));
                                }
                                cx.notify();
                            }));
                        let mut col = v_flex().w_full().gap_1().child(btn);
                        if menu_open {
                            let mut items: Vec<AnyElement> = Vec::new();
                            items.push(
                                div()
                                    .id("wgt-wc-auto")
                                    .h(px(24.))
                                    .px_2()
                                    .flex()
                                    .items_center()
                                    .rounded(px(4.))
                                    .cursor_pointer()
                                    .text_xs()
                                    .when(is_auto, |d| d.bg(p.selection).text_color(p.text))
                                    .when(!is_auto, |d| d.text_color(muted).hover(|s| s.bg(p.hover)))
                                    .child(crate::i18n::t("Auto (this PC)"))
                                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                        if let (Some(uid), Some(cfg)) = (this.widget_sel.clone(), this.widget_cfg_mut()) {
                                            if let Some(inst) = cfg.widgets.iter_mut().find(|x| x.uid == uid) {
                                                inst.param = "auto".to_string();
                                            }
                                        }
                                        this.widget_wx_menu = None;
                                        this.widget_city_query.update(cx, |st, cx| st.set_value("", window, cx));
                                        this.send_widgets_config(cx);
                                        cx.notify();
                                    }))
                                    .into_any_element(),
                            );
                            let mut shown = 0usize;
                            for k in litewall_core::widgets::WORLD_CITY_NAMES.iter() {
                                if !query.is_empty() && !k.to_lowercase().contains(&query) {
                                    continue;
                                }
                                shown += 1;
                                let sel = !is_auto && cur.eq_ignore_ascii_case(k);
                                let name = (*k).to_string();
                                items.push(
                                    div()
                                        .id(format!("wgt-wc-{}", k.replace(' ', "_")))
                                        .h(px(24.))
                                        .px_2()
                                        .flex()
                                        .items_center()
                                        .rounded(px(4.))
                                        .cursor_pointer()
                                        .text_xs()
                                        .when(sel, |d| d.bg(p.selection).text_color(p.text))
                                        .when(!sel, |d| d.text_color(muted).hover(|s| s.bg(p.hover)))
                                        .child(name.clone())
                                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                            if let (Some(uid), Some(cfg)) = (this.widget_sel.clone(), this.widget_cfg_mut()) {
                                                if let Some(inst) = cfg.widgets.iter_mut().find(|x| x.uid == uid) {
                                                    inst.param = name.clone();
                                                }
                                            }
                                            this.widget_wx_menu = None;
                                            this.widget_city_query.update(cx, |st, cx| st.set_value("", window, cx));
                                            this.send_widgets_config(cx);
                                            cx.notify();
                                        }))
                                        .into_any_element(),
                                );
                            }
                            if shown == 0 {
                                items.push(div().h(px(24.)).px_2().flex().items_center().text_xs().text_color(muted).child(crate::i18n::t("No city matches")).into_any_element());
                            }
                            let list = div()
                                .id("wgt-wc-list")
                                .w_full()
                                .max_h(px(160.))
                                .overflow_y_scroll()
                                .child(v_flex().gap_0p5().children(items));
                            col = col.child(
                                v_flex()
                                    .w_full()
                                    .gap_1()
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(border)
                                    .bg(p.card_bg)
                                    .p(px(2.))
                                    .child(
                                        div()
                                            .w_full()
                                            .h(px(26.))
                                            .px_2()
                                            .rounded(px(4.))
                                            .bg(p.tile_bg)
                                            .flex()
                                            .items_center()
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                            .child(Input::new(&self.widget_city_query).appearance(false).px_0()),
                                    )
                                    .child(list),
                            );
                        }
                        col.into_any_element()
                    }
                    // photo frame: path field plus a one-click library folder
                    "photo_frame" => {
                        let lib = crate::state::library_dir().to_string_lossy().into_owned();
                        v_flex()
                            .w_full()
                            .gap_1()
                            .child(
                                div()
                                    .w_full()
                                    .h(px(28.))
                                    .px_2()
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(border)
                                    .bg(p.tile_bg)
                                    .flex()
                                    .items_center()
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                    .child(Input::new(&self.widget_param_state).appearance(false).px_0()),
                            )
                            .child(Self::card_button(
                                &p,
                                "wgt-photo-lib",
                                crate::i18n::t("Use library folder").into(),
                                cx,
                                move |this, cx| {
                                    if let (Some(uid), Some(cfg)) = (this.widget_sel.clone(), this.widget_cfg_mut()) {
                                        if let Some(inst) = cfg.widgets.iter_mut().find(|x| x.uid == uid) {
                                            inst.param = lib.clone();
                                        }
                                    }
                                    this.send_widgets_config(cx);
                                    cx.notify();
                                },
                            ))
                            .into_any_element()
                    }
                    // default_param empty (free labels etc.) and everything else: text field
                    _ => div()
                        .w_full()
                        .h(px(28.))
                        .px_2()
                        .rounded(px(6.))
                        .border_1()
                        .border_color(border)
                        .bg(p.tile_bg)
                        .flex()
                        .items_center()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(Input::new(&self.widget_param_state).appearance(false).px_0())
                        .into_any_element(),
                };
                // Kinds whose renderer never reads `param` (checked in
                // widget_render.rs / widgets.rs): an Option field there was
                // a dead input, so the card is skipped.
                let param_dead = matches!(
                    w.kind.as_str(),
                    "word_clock" | "nothing_toggles" | "control_center" | "hw_spec_card"
                        | "thermal_power_pill" | "display_fps_badge" | "monstercat_eq"
                );
                if !param_dead {
                    rk.push(Self::card_block(&p, param_label, "", param_control));
                }

                rk.push(Self::card_block(
                    &p,
                    "Scale",
                    &crate::i18n::tf("{pct}% of native size.", &[("pct", w.scale_pct.to_string())]),
                    div()
                        .w_full()
                        .min_w_0()
                        .child(self.slider_for(14, self.widget_scale_slider.clone(), &p, cx))
                        .into_any_element(),
                ));
                rk.push(Self::card_block(
                    &p,
                    "Opacity",
                    &crate::i18n::tf("{pct}% opaque.", &[("pct", w.opacity_pct.to_string())]),
                    div()
                        .w_full()
                        .min_w_0()
                        .child(self.slider_for(15, self.widget_opacity_slider.clone(), &p, cx))
                        .into_any_element(),
                ));
            }
        }
        if let Some(wsel) = &sel_inst {
            let wdup = wsel.clone();
            rk.push(
                h_flex()
                    .w_full()
                    .gap_1()
                    .child(
                        div()
                            .id("wgt-duplicate")
                            .h(px(32.))
                            .px_4()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(6.))
                            .text_sm()
                            .cursor_pointer()
                            .tab_index(0)
                            .active(|s| s.opacity(0.8))
                            .bg(p.hover)
                            .border_1()
                            .border_color(p.border)
                            .text_color(p.text)
                            .hover(|s| s.bg(p.pressed))
                            .child(crate::i18n::t("Duplicate"))
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                if let Some(entry) = litewall_core::widgets::find_catalog(&wdup.kind) {
                                    let mut new_uid: Option<String> = None;
                                    if let Some(c) = this.widgets_cfg.as_mut() {
                                        if c.widgets.len() < litewall_core::widgets::MAX_WIDGETS {
                                            let uid = c.next_uid(entry.slug);
                                            let mut copy = wdup.clone();
                                            copy.uid = uid.clone();
                                            copy.x += 28;
                                            copy.y += 28;
                                            c.widgets.push(copy);
                                            new_uid = Some(uid);
                                        }
                                    }
                                    if let Some(uid) = new_uid {
                                        this.mark_widget_born(&uid);
                                        this.widget_delete_armed = None;
                                        this.widget_sel = Some(uid.clone());
                                        if let Some(inst) = this.widgets_cfg.as_ref().and_then(|c| c.widgets.iter().find(|x| x.uid == uid).cloned()) {
                                            this.widget_sync_fields(&inst, window, cx);
                                        }
                                        this.toast(crate::i18n::t("Widget duplicated"), cx);
                                    }
                                }
                                this.send_widgets_config(cx);
                                cx.notify();
                            }))
                            .into_any_element(),
                    )
                    .child(
                        div()
                            .id("wgt-reset-one")
                            .h(px(32.))
                            .px_4()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(6.))
                            .text_sm()
                            .cursor_pointer()
                            .tab_index(0)
                            .active(|s| s.opacity(0.8))
                            .bg(p.hover)
                            .border_1()
                            .border_color(p.border)
                            .text_color(p.text)
                            .hover(|s| s.bg(p.pressed))
                            .child(crate::i18n::t("Reset to defaults"))
                            .on_click({
                                let uidr = wsel.uid.clone();
                                cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    let kind = this
                                        .widgets_cfg
                                        .as_ref()
                                        .and_then(|c| c.widgets.iter().find(|w| w.uid == uidr).map(|w| w.kind.clone()));
                                    if let (Some(kind), Some(entry)) = (kind.clone(), kind.as_deref().and_then(litewall_core::widgets::find_catalog)) {
                                        if let Some(c) = this.widgets_cfg.as_mut() {
                                            if let Some(inst) = c.widgets.iter_mut().find(|w| w.uid == uidr) {
                                                inst.surface = entry.default_surface.to_string();
                                                inst.accent_rgb = entry.default_accent;
                                                inst.text_mode = "auto".into();
                                                inst.param = entry.default_param.to_string();
                                                inst.scale_pct = 100;
                                                inst.opacity_pct = 100;
                                            }
                                        }
                                        if let Some(inst) = this.widgets_cfg.as_ref().and_then(|c| c.widgets.iter().find(|w| w.uid == uidr).cloned()) {
                                            this.widget_sync_fields(&inst, window, cx);
                                        }
                                        this.toast(crate::i18n::t("Widget reset to defaults"), cx);
                                    }
                                    this.send_widgets_config(cx);
                                    cx.notify();
                                })
                            })
                            .into_any_element(),
                    )
                    .into_any_element(),
            );
        }

        let right_pane = div()
            .relative()
            .w(px(sc.right.w))
            .flex_none()
            .h_full()
            .min_h_0()
            .rounded(px(10.))
            .border_1()
            .border_color(border)
            .bg(p.content_bg)
            .child(
                v_flex()
                    .id("widget-editor-body")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.widget_editor_scroll)
                    .px_4()
                    .py_3()
                    .gap_2()
                    .children(rk),
            )
            .child(
                Scrollbar::vertical(&self.widget_editor_scroll)
                    .id("widget-editor-scrollbar")
                    .mode(ScrollbarMode::Scrolling),
            )
            .into_any_element();

        // Three panes, three jobs: list/add (left), see it (middle
        // preview), edit it (right editor). No tab switch — the old
        // Widgets/Preview buttons switched nothing.
        h_flex()
            .w_full()
            .h_full()
            .gap(px(12.))
            .child(left_pane)
            .child(preview_pane)
            .child(right_pane)
            .into_any_element()
    }
}