//! Preferences page, in RustyFiles' card language (`ui/cards.rs`):
//! one card per setting — 18px icon + title + muted description left,
//! control right — grouped by section, and filtered by the three
//! tabs (`preferences_tab`): Behavior | Automation | Links. A tab
//! name says what is inside: Behavior holds appearance + playback +
//! show-on-desktop + startup; Automation holds rules that react
//! (hotkeys, day/night, pause-apps) and nothing else; Links holds
//! outbound links only. A tab switch changes which sections render;
//! no section
//! repeats its tab name, and there is no summary dump (status lives
//! as one muted line inside its card). Every click writes
//! `settings.json` at once; the footer Apply sends them to the
//! engine. The body scrolls as one pane (scroll contract: view-owned
//! handle + sibling overlay scrollbar, see `Studio::preferences_scroll`).

use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::scroll::{Scrollbar, ScrollbarMode};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::engine;
use crate::palette::Palette;
use crate::state::{automation_summary, save_settings, Settings};
use crate::{glyph, Studio};

/// Fluent icon codepoints for the card rows (Segoe Fluent Icons —
/// the glyphs the studio already draws with, `studio.rs::glyph`).
const IC: [char; 32] = [
    '\u{E8A9}', // grid — quality preset (tile view)
    '\u{E71A}', // palette-ish paint — accent (block? warm-up)
    '\u{E8D2}', // Aa — font (text case)
    '\u{E8CE}', // text size (font size glyph family)
    '\u{E9A1}', // animations (cycle arrows); E7B9 is in neither icon font
    '\u{E8FF}', // transition (slide show)
    '\u{E799}', // pause behaviour (video)
    '\u{E8B7}', // focus (eye? focus)
    '\u{E7F4}', // covered (window)
    '\u{E9F9}', // power (battery saver family)
    '\u{E945}', // adaptive (gauge)
    '\u{E767}', // audio (speaker fill family)
    '\u{E895}', // startup (launch rocket family)
    '\u{E7C4}', // pause apps (window list)
    '\u{E76E}', // hotkeys (keyboard)
    '\u{E7E8}', // day/night (brightness)
    '\u{E8F1}', // monitors (devices)
    '\u{E7F0}', // visibility (display)
    '\u{E8D2}', // links reuse
    '\u{E71D}', // github-ish link family
    '\u{E8FC}', // downloads (sources)
    '\u{E8B2}', // volume
    '\u{E8EE}', // reset
    '\u{E740}', // fullscreen
    '\u{E8A7}', // speed
    '\u{E9E9}', // quality
    '\u{E8E4}', // globe
    '\u{E8F0}', // clock
    '\u{E8F2}', // calendar
    '\u{E8F3}', // key
    '\u{E8F4}', // link
    '\u{E8F5}', // heart
];

impl Studio {
    /// A segment row: one track with equal segments inside, the chosen
    /// one raised (rustyfiles' `prompt::segmented`): `content_bg`
    /// track with a border, chosen = card fill + small shadow + medium
    /// weight. `pick` has no `cx` (see `native-app-iteration`): it
    /// mutates + the caller saves/notifies in the same closure via
    /// the built-in save + notify below.
    /// One day/night slot row: label left, a library-video picker on the
    /// right. The picker is a button showing the current pick (or
    /// "Follow shared wallpaper" when empty); clicking it opens a menu
    /// anchored under the button listing every library video + the
    /// follow-shared entry. Picking writes the slot path + poster and
    /// flags the engine settings for the next send (slot logic is
    /// engine-side). This replaces the raw "type a path, press Enter"
    /// fields Noah flagged as brain-dead.
    pub(crate) fn daynight_slot_row(
        p: &Palette,
        label: &str,
        cur: &str,
        is_day: bool,
        cx: &mut Context<Self>,
        this_ref: &Self,
    ) -> AnyElement {
        let cur_label = if cur.is_empty() {
            crate::i18n::t("Follow shared wallpaper").to_string()
        } else {
            this_ref
                .videos
                .iter()
                .find(|v| v.to_string_lossy() == cur)
                .map(|v| v.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())
                .unwrap_or_else(|| cur.to_string())
        };
        let open = this_ref.slot_menu == Some(is_day);
        let btn_id = if is_day { "pref-day-path-btn" } else { "pref-night-path-btn" };
        let mut col = v_flex().w_full().gap_1();
        let btn = div()
            .id(btn_id)
            .h(px(28.))
            .px_3()
            .flex()
            .items_center()
            .gap_2()
            .rounded(px(6.))
            .bg(p.hover)
            .border_1()
            .border_color(p.border)
            .cursor_pointer()
            .hover(|s| s.bg(p.pressed))
            .child(
                div()
                    .w(px(170.))
                    .flex_none()
                    .text_xs()
                    .text_color(p.text_secondary)
                    .child(crate::i18n::t(label).to_string()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .text_color(if cur.is_empty() { p.text_secondary } else { p.text })
                    .child(cur_label),
            )
            .child(glyph('\u{E70D}', 10., p.text_secondary))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.slot_menu = if this.slot_menu == Some(is_day) { None } else { Some(is_day) };
                cx.notify();
            }));
        col = col.child(btn);
        if open {
            let mut menu = v_flex()
                .w_full()
                .gap_0p5()
                .rounded(px(6.))
                .border_1()
                .border_color(p.border)
                .bg(p.card_bg)
                .p(px(4.));
            let mut items: Vec<AnyElement> = Vec::new();
            let mut add_item = |val: String, text: String, sel: bool, is_day_it: bool| {
                items.push(
                    div()
                        .id(format!("pref-slot-{}-{}", if is_day_it { "day" } else { "night" }, text.replace(' ', "_").replace('/', "_")))
                        .h(px(26.))
                        .px_2()
                        .flex()
                        .items_center()
                        .rounded(px(4.))
                        .cursor_pointer()
                        .text_sm()
                        .when(sel, |d| d.bg(p.selection).text_color(p.text))
                        .when(!sel, |d| d.text_color(p.text_secondary).hover(|s| s.bg(p.hover)))
                        .child(text)
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if is_day_it {
                                this.settings.day_path = val.clone();
                                this.settings.day_poster = if val.is_empty() { String::new() } else { crate::state::poster_path_for(std::path::Path::new(&val)) };
                            } else {
                                this.settings.night_path = val.clone();
                                this.settings.night_poster = if val.is_empty() { String::new() } else { crate::state::poster_path_for(std::path::Path::new(&val)) };
                            }
                            crate::state::save_settings(&this.settings);
                            this.send_engine_settings_pending = true;
                            this.slot_menu = None;
                            cx.notify();
                        }))
                        .into_any_element(),
                );
            };
            add_item(
                String::new(),
                crate::i18n::t("Follow shared wallpaper").to_string(),
                cur.is_empty(),
                is_day,
            );
            for v in &this_ref.videos {
                let val = v.to_string_lossy().into_owned();
                let text = v
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| val.clone());
                add_item(val.clone(), text, val == cur, is_day);
            }
            menu = menu.children(items);
            col = col.child(menu);
        }
        col.into_any_element()
    }

    pub(crate) fn pref_segment(
        p: &Palette,
        id_prefix: &str,
        options: &[(&str, &str)],
        current: &str,
        cx: &mut Context<Self>,
        pick: impl Fn(&mut Self, &str) + 'static,
    ) -> AnyElement {
        let pick = std::rc::Rc::new(pick);
        let mut row: Vec<AnyElement> = Vec::new();
        for (value, label) in options {
            let value = value.to_string();
            let pick = pick.clone();
            let on = current == value;
            let mut seg = div()
                .id(format!("{}-{}", id_prefix, value))
                .flex_1()
                .h(px(28.))
                .px_2()
                .rounded(px(4.))
                .border_1()
                .border_color(gpui_kit::hsla(0., 0., 0., 0.))
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .cursor_pointer()
                .focus_visible(|s| s.border_color(Hsla { a: 0.85, ..p.accent }));
            if on {
                seg = seg
                    .bg(p.accent)
                    .shadow_sm()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(p.accent_text);
            } else {
                seg = seg
                    .text_color(p.text_secondary)
                    .hover(|s| s.bg(p.hover))
                    .active(|s| s.bg(p.pressed));
            }
            let seg = seg
                .child(crate::i18n::t(label).to_string())
                .on_click(cx.listener({
                    let value = value.clone();
                    move |this, _: &ClickEvent, _, cx| {
                        pick(this, &value);
                        save_settings(&this.settings);
                        cx.notify();
                    }
                }));
            row.push(if on {
                seg.with_animation(
                    format!("seg-in-{}-{}", id_prefix, value),
                    Animation::new(std::time::Duration::from_millis(crate::motion::GLIDE_MS))
                        .with_easing(crate::motion::ease_out_quint()),
                    |el, t| el.opacity(0.35 + 0.65 * t),
                )
                .into_any_element()
            } else {
                seg.into_any_element()
            });
        }
        h_flex()
            .w_full()
            .p(px(2.))
            .gap(px(2.))
            .rounded(px(6.))
            .bg(p.content_bg)
            .border_1()
            .border_color(p.border)
            .children(row)
            .into_any_element()
    }

    /// A bordered text field (28px, radius 6) — the Preferences input
    /// shape: hotkey fields, paths, hex, pause-apps entry.
    pub(crate) fn pref_field(
        &self,
        p: &Palette,
        id: &str,
        state: Entity<InputState>,
    ) -> AnyElement {
        div()
            .id(id.to_string())
            .w_full()
            .h(px(28.))
            .px_2()
            .rounded(px(6.))
            .border_1()
            .border_color(p.divider)
            .bg(p.tile_bg)
            .flex()
            .items_center()
            // Presses inside the field stay with the field (the root's
            // click-away commit listens for presses that bubble to it).
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(Input::new(&state).appearance(false).px_0())
            .into_any_element()
    }

    /// A wide card whose control is a full-width stack (font picker,
    /// monitor rows, pause-app list): the RF shell with the words on
    /// top and the control beneath, at the card's own width. Used
    /// where a right-side control cannot hold the list.
    pub(crate) fn pref_wide_card(
        p: &Palette,
        icon: char,
        title: &str,
        desc: &str,
        body: Vec<AnyElement>,
    ) -> AnyElement {
        let mut kids: Vec<AnyElement> = vec![
            h_flex()
                .gap_4()
                .items_center()
                .child(
                    div()
                        .size(px(34.))
                        .flex_none()
                        .rounded(px(9.))
                        .border_1()
                        .border_color(p.border)
                        .bg(p.tile_bg)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(glyph(icon, 17., p.text)),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_0p5()
                        .child(div().text_sm().whitespace_normal().child(crate::i18n::t(title).to_string()))
                        .when(!desc.is_empty(), |col| {
                            col.child(
                                div()
                                    .text_xs()
                                    .text_color(p.text_secondary)
                                    .whitespace_normal()
                                    .child(crate::i18n::t(desc).to_string()),
                            )
                        })
                        .into_any_element(),
                )
                .into_any_element(),
        ];
        kids.extend(body);
        v_flex()
            .w_full()
            .gap_2()
            .p_4()
            .rounded(px(8.))
            .bg(p.hover)
            .border_1()
            .border_color(p.border)
            .children(kids)
            .into_any_element()
    }

    /// Opens a URL in the default browser (best effort; never blocks).
    pub(crate) fn open_url(url: &str) {
        let _ = std::process::Command::new("rundll32")
            .args(["url.dll,FileProtocolHandler", url])
            .spawn();
    }

    pub(crate) fn render_preferences(&mut self, cx: &mut Context<Self>) -> AnyElement {
        // Drain a queued day/night send (set by closures that have
        // no Context — segment picks, field Enters, hour steppers).
        if self.send_engine_settings_pending {
            self.send_engine_settings_pending = false;
            self.send_engine_settings(cx);
        }
        let p = self.p;
        let fg = p.text;
        let muted = p.text_secondary;
        let border = p.divider;

        let transition_row = Self::pref_segment(
            &p,
            "pref-transition",
            &[("fade", "Fade"), ("circle", "Circle")],
            &self.settings.transition,
            cx,
            |this, v| this.settings.transition = v.to_string(),
        );
        let transition_time_row = {
            let mut row: Vec<AnyElement> = Vec::new();
            for (ms, label) in [(0u64, "Off"), (300, "0.3s"), (500, "0.5s"), (1000, "1s")] {
                row.push(Self::pref_button(
                    &p,
                    format!("pref-xtime-{ms}"),
                    label.into(),
                    self.settings.transition_ms == ms,
                    cx,
                    move |this, cx| {
                        this.settings.transition_ms = ms;
                        save_settings(&this.settings);
                        cx.notify();
                    },
                ));
            }
            h_flex().w_full().gap_1().children(row).into_any_element()
        };



        let audio_card_body = {
            let volume_row = h_flex()
                .w_full()
                .gap_2()
                .items_center()
                .child(
                    div()
                        .flex_none()
                        .text_xs()
                        .text_color(muted)
                        .child(format!("{}%", self.settings.audio_volume)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(self.slider_for(6, self.volume_slider.clone(), &p, cx)),
                )
                .into_any_element();
            v_flex().w_full().gap_2().children([
                self.switch_control(&p, "pref-audio-muted", self.settings.audio_muted, cx, |this, cx| {
                    this.settings.audio_muted = !this.settings.audio_muted;
                    save_settings(&this.settings);
                    cx.notify();
                }),
                volume_row,
                self.switch_control(&p, "pref-audio-other", self.settings.audio_mute_other, cx, |this, cx| {
                    this.settings.audio_mute_other = !this.settings.audio_mute_other;
                    save_settings(&this.settings);
                    cx.notify();
                }),
                self.switch_control(
                    &p,
                    "pref-audio-fullscreen",
                    self.settings.audio_mute_fullscreen,
                    cx,
                    |this, cx| {
                        this.settings.audio_mute_fullscreen = !this.settings.audio_mute_fullscreen;
                        save_settings(&this.settings);
                        cx.notify();
                    },
                ),
            ]).into_any_element()
        };
        // Lighter copies: the one home for the Lighten switch.
        // Flipping it replays the selected wallpaper through the
        // resolved path so the change is visible immediately, and
        // re-sends day/night slots (which resolve at send time).
        let light_desc = {
            let selected_name = self
                .selected
                .and_then(|i| self.videos.get(i))
                .and_then(|v| v.file_name().map(|n| n.to_string_lossy().into_owned()))
                .unwrap_or_else(|| "the selected wallpaper".into());
            let has = self
                .selected
                .and_then(|i| self.videos.get(i))
                .map(|v| crate::state::light_copy_exists(v))
                .unwrap_or(false);
            if !has {
                crate::i18n::tf("No lighter copy for {selected_name} yet. Make one below, or right-click any wallpaper.", &[("selected_name", format!("{}", selected_name))])
            } else if self.settings.use_light_copies {
                let codec = match self.settings.lighten_codec.as_str() {
                    "hevc" => "HEVC",
                    "av1" => "AV1",
                    _ => "H.264",
                };
                let width = crate::i18n::t(match self.settings.lighten_width.as_str() {
                    "source" => "original size",
                    "1280" => "720p",
                    "1920" => "1080p",
                    "2560" => "1440p",
                    "3840" => "4K",
                    _ => "screen width",
                });
                crate::i18n::tf(
                    "{name} plays its lighter copy ({codec}, {width}).",
                    &[("name", selected_name.clone()), ("codec", codec.to_string()), ("width", width.to_string())],
                )
            } else {
                crate::i18n::tf(
                    "{name} has a lighter copy. Turn on to play it instead; the original file is never changed.",
                    &[("name", selected_name.clone())],
                )
            }
        };
        let light_selected = self
            .selected
            .and_then(|i| self.videos.get(i))
            .cloned();
        let light_has = light_selected
            .as_ref()
            .map(|v| crate::state::light_copy_exists(v))
            .unwrap_or(false);
        let light_preset = self.settings.lighten_preset();
        let screen_w = self
            .playing
            .as_ref()
            .map(|n| n.monitors.iter().map(|m| m.1).max().unwrap_or(2560))
            .unwrap_or(2560);
        let light_video = light_selected
            .as_ref()
            .filter(|v| crate::state::media_kind(v) == "video")
            .cloned();
        // One ffprobe per video feeds the size/time estimate. Inserting into
        // `asked` first means a failed probe is not retried every render.
        if let Some(v) = &light_video {
            let have = self.lighten_meta.borrow().contains_key(v);
            if !have && self.lighten_meta_asked.borrow_mut().insert(v.clone()) {
                let src = v.clone();
                let probe_src = src.clone();
                cx.spawn(async move |this, cx| {
                    let meta = cx
                        .background_executor()
                        .spawn(async move { crate::state::probe_light_meta(&probe_src) })
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        if let Some(m) = meta {
                            this.lighten_meta.borrow_mut().insert(src, m);
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
        }
        let light_meta = light_video
            .as_ref()
            .and_then(|v| self.lighten_meta.borrow().get(v).copied());
        let orig_bytes = light_video
            .as_ref()
            .and_then(|v| std::fs::metadata(v).ok())
            .map(|m| m.len())
            .unwrap_or(0);
        let estimate_opts = self.settings.lighten_opts(screen_w);
        let estimate_row: AnyElement = match (light_video.is_some(), light_meta) {
            (true, Some(m)) => {
                let est = crate::state::estimate_light_copy(&estimate_opts, &m);
                let mb = est.bytes / 1_048_576.0;
                let size_txt = if mb >= 1.0 {
                    format!("≈ {mb:.1} MB")
                } else {
                    format!("≈ {:.0} KB", est.bytes / 1024.0)
                };
                let pct_txt = if orig_bytes > 0 {
                    crate::i18n::tf(
                        "{pct}% of the {mb} MB original",
                        &[
                            ("pct", format!("{:.0}", (est.bytes / orig_bytes as f64 * 100.0).clamp(1.0, 999.0).round())),
                            ("mb", format!("{:.1}", orig_bytes as f64 / 1_048_576.0)),
                        ],
                    )
                } else {
                    String::new()
                };
                let time_txt = if est.encode_secs < 60.0 {
                    crate::i18n::tf("~{s} s to encode", &[("s", format!("{:.0}", est.encode_secs.max(1.0)))])
                } else {
                    crate::i18n::tf("~{m} min to encode", &[("m", format!("{:.1}", est.encode_secs / 60.0))])
                };
                let decode = crate::i18n::t(match estimate_opts.codec {
                    crate::state::LightenCodec::H264 => "plays on any PC",
                    crate::state::LightenCodec::Hevc => "needs HEVC hardware decode",
                    crate::state::LightenCodec::Av1 => "needs AV1 hardware decode",
                });
                v_flex()
                    .w_full()
                    .gap_0p5()
                    .px_2()
                    .py_1p5()
                    .rounded(px(6.))
                    .bg(p.tile_bg)
                    .child(
                        h_flex()
                            .w_full()
                            .gap_2()
                            .items_baseline()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(p.text)
                                    .child(crate::i18n::tf("Estimated copy: {size_txt}", &[("size_txt", format!("{}", size_txt))])),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.text_secondary)
                                    .child(pct_txt),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_secondary)
                            .child(crate::i18n::tf(
                                "{w}×{h} · {fps} fps · {time_txt} · {decode}",
                                &[
                                    ("w", est.width.to_string()),
                                    ("h", est.height.to_string()),
                                    ("fps", format!("{:.0}", est.fps)),
                                    ("time_txt", time_txt.clone()),
                                    ("decode", decode.to_string()),
                                ],
                            )),
                    )
                    .into_any_element()
            }
            (true, None) => div()
                .text_xs()
                .text_color(p.text_secondary)
                .child(crate::i18n::t("Estimating copy size…"))
                .into_any_element(),
            _ => div().into_any_element(),
        };
        let codec_cur = self.settings.lighten_codec.clone();
        let (crf_idx, crf_cur) = match codec_cur.as_str() {
            "hevc" => (1usize, self.settings.lighten_crf_hevc),
            "av1" => (2usize, self.settings.lighten_crf_av1),
            _ => (0usize, self.settings.lighten_crf_h264),
        };
        let codec_desc = match codec_cur.as_str() {
            "hevc" => "Roughly half the size of H.264. Needs a GPU that decodes HEVC (GTX 10-series and newer, recent Intel and AMD).",
            "av1" => "Smallest of the three. Needs a GPU that decodes AV1 (RTX 30-series, Arc, RX 7000 and newer); software decode drops frames.",
            _ => "Plays on any PC. The safe default.",
        };
        let speed_cur = self.settings.lighten_speed.clone();
        let fps_cur = self.settings.lighten_fps.clone();
        let audio_cur = self.settings.lighten_audio.clone();
        let width_cur = self.settings.lighten_width.clone();
        let opt_label = |text: String| {
            div()
                .text_xs()
                .text_color(p.text_secondary)
                .child(text)
        };
        let mut lighten_opts: Vec<AnyElement> = Vec::new();
        lighten_opts.push(
            v_flex()
                .w_full()
                .gap_1()
                .child(opt_label(crate::i18n::tf("Codec · {codec_desc}", &[("codec_desc", format!("{}", codec_desc))])))
                .child(Self::pref_segment(
                    &p,
                    "pref-light-codec",
                    &[("h264", "H.264"), ("hevc", "HEVC"), ("av1", "AV1")],
                    &codec_cur,
                    cx,
                    |this, v| {
                        this.settings.lighten_codec = v.to_string();
                    },
                ))
                .into_any_element(),
        );
        lighten_opts.push(
            v_flex()
                .w_full()
                .gap_1()
                .child(opt_label(crate::i18n::tf("Quality · CRF {crf_cur} (lower looks better, makes a bigger file)", &[("crf_cur", format!("{}", crf_cur))])))
                .child(self.slider_for(
                    16 + crf_idx,
                    self.lighten_crf_sliders[crf_idx].clone(),
                    &p,
                    cx,
                ))
                .into_any_element(),
        );
        lighten_opts.push(
            v_flex()
                .w_full()
                .gap_1()
                .child(opt_label(
                    crate::i18n::t("Encode effort · Faster is quicker, Smaller spends more time for a smaller file").into(),
                ))
                .child(Self::pref_segment(
                    &p,
                    "pref-light-speed",
                    &[("fast", "Faster"), ("balanced", "Balanced"), ("smaller", "Smaller")],
                    &speed_cur,
                    cx,
                    |this, v| {
                        this.settings.lighten_speed = v.to_string();
                    },
                ))
                .into_any_element(),
        );
        if codec_cur == "h264" {
            lighten_opts.push(
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(
                        self.switch_control(
                            &p,
                            "pref-light-anim",
                            self.settings.lighten_tune_animation,
                            cx,
                            |this, cx| {
                                this.settings.lighten_tune_animation =
                                    !this.settings.lighten_tune_animation;
                                save_settings(&this.settings);
                                cx.notify();
                            },
                        )
                        .into_any_element(),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(p.text_secondary)
                            .child(crate::i18n::t("Animation tuning: cleaner lines and gradients on cartoons and flat colour scenes.")),
                    )
                    .into_any_element(),
            );
        }
        lighten_opts.push(
            v_flex()
                .w_full()
                .gap_1()
                .child(opt_label(crate::i18n::t("Frame rate · Source keeps the file's rate").into()))
                .child(Self::pref_segment(
                    &p,
                    "pref-light-fps",
                    &[("source", "Source"), ("60", "60"), ("30", "30"), ("24", "24")],
                    &fps_cur,
                    cx,
                    |this, v| {
                        this.settings.lighten_fps = v.to_string();
                    },
                ))
                .into_any_element(),
        );
        lighten_opts.push(
            v_flex()
                .w_full()
                .gap_1()
                .child(opt_label(crate::i18n::t("Audio · Remove drops the sound track from the copy").into()))
                .child(Self::pref_segment(
                    &p,
                    "pref-light-audio",
                    &[("keep", "Keep"), ("drop", "Remove")],
                    &audio_cur,
                    cx,
                    |this, v| {
                        this.settings.lighten_audio = v.to_string();
                    },
                ))
                .into_any_element(),
        );
        lighten_opts.push(
            h_flex()
                .w_full()
                .gap_2()
                .items_center()
                .child(
                    self.switch_control(
                        &p,
                        "pref-light-denoise",
                        self.settings.lighten_denoise,
                        cx,
                        |this, cx| {
                            this.settings.lighten_denoise = !this.settings.lighten_denoise;
                            save_settings(&this.settings);
                            cx.notify();
                        },
                    )
                    .into_any_element(),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .text_color(p.text_secondary)
                        .child(crate::i18n::t("Denoise: softens grain before encoding. Smaller files on noisy live action, but can smooth fine detail.")),
                )
                .into_any_element(),
        );
        if codec_cur != "h264" {
            lighten_opts.push(
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(
                        self.switch_control(
                            &p,
                            "pref-light-10bit",
                            self.settings.lighten_ten_bit,
                            cx,
                            |this, cx| {
                                this.settings.lighten_ten_bit = !this.settings.lighten_ten_bit;
                                save_settings(&this.settings);
                                cx.notify();
                            },
                        )
                        .into_any_element(),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(p.text_secondary)
                            .child(crate::i18n::t("10-bit colour: smoother gradients, less banding. Needs 10-bit decode in hardware.")),
                    )
                    .into_any_element(),
            );
        }
        lighten_opts.push(
            v_flex()
                .w_full()
                .gap_1()
                .child(opt_label(
                    crate::i18n::t("Width · Screen matches the widest display; Source keeps the original size").into(),
                ))
                .child(Self::pref_segment(
                    &p,
                    "pref-light-width",
                    &[
                        ("screen", "Screen"),
                        ("1280", "720p"),
                        ("1920", "1080p"),
                        ("2560", "1440p"),
                        ("source", "Source"),
                    ],
                    &width_cur,
                    cx,
                    |this, v| {
                        this.settings.lighten_width = v.to_string();
                    },
                ))
                .into_any_element(),
        );
        let preset_row = v_flex()
            .w_full()
            .gap_1()
            .child(opt_label(crate::i18n::t("Preset · how small the copy should be").into()))
            .child(Self::pref_segment(
                &p,
                "pref-light-preset",
                &[
                    ("compatible", crate::i18n::t("Plays anywhere")),
                    ("small", "Small"),
                    ("smallest", "Smallest"),
                    ("custom", "Custom"),
                ],
                light_preset,
                cx,
                |this, v| {
                    // "custom" is a computed state; clicking it changes nothing.
                    if v != "custom" {
                        this.apply_lighten_preset(v);
                    }
                },
            ))
            .child(opt_label(match light_preset {
                "compatible" => {
                    crate::i18n::t("H.264 · plays on any PC, still smaller than the original.").into()
                }
                "small" => {
                    crate::i18n::t("HEVC · about half the H.264 size. Needs a GPU that decodes HEVC.").into()
                }
                "smallest" => {
                    crate::i18n::t("HEVC, lower quality and 30 fps · smallest preset, slowest to encode.").into()
                }
                _ => "Your own mix, using the settings below.".into(),
            }));
        let adv_open = self.lighten_advanced_open;
        let adv_toggle = h_flex()
            .id("pref-light-adv")
            .w_full()
            .gap_1()
            .items_center()
            .cursor_pointer()
            .hover(|s| s.bg(p.hover))
            .child(glyph(
                if adv_open { '\u{E70E}' } else { '\u{E70D}' },
                10.,
                p.text_secondary,
            ))
            .child(
                div()
                    .text_sm()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(p.text)
                    .child(crate::i18n::t("Advanced settings")),
            )
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.lighten_advanced_open = !this.lighten_advanced_open;
                cx.notify();
            }));
        let light_switch = h_flex()
            .w_full()
            .gap_2()
            .items_center()
            .child(
                self.switch_control(
                    &p,
                    "pref-light-copies",
                    self.settings.use_light_copies,
                    cx,
                    |this, cx| {
                        if this.settings.use_light_copies {
                            // Off is safe with no question: the original was never changed.
                            this.settings.use_light_copies = false;
                            save_settings(&this.settings);
                            this.send_engine_settings_pending = true;
                            this.replay_selected(cx);
                        } else {
                            // On starts background encodes, so confirm first (light_confirm_layer).
                            this.light_confirm = true;
                        }
                        cx.notify();
                    },
                )
                .into_any_element(),
            )
            .child(div().flex_1().min_w_0().into_any_element())
            .child(
                Self::card_button(
                    &p,
                    "pref-light-make",
                    if light_has {
                        crate::i18n::t("Re-make lighter copy…").into()
                    } else {
                        crate::i18n::t("Make lighter copy…").into()
                    },
                    cx,
                    move |this, cx| {
                        if let Some(v) = light_selected.clone() {
                            if crate::state::media_kind(&v) == "video" {
                                this.make_light_for(&v, cx);
                            } else {
                                this.toast(crate::i18n::t("Lighter copies are for video files only"), cx);
                            }
                        } else {
                            this.toast(crate::i18n::t("Pick a wallpaper in the library first"), cx);
                        }
                    },
                )
                .into_any_element(),
            )
            .into_any_element();
        let ask_row = h_flex()
            .w_full()
            .gap_3()
            .items_center()
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_sm()
                            .text_color(p.text)
                            .child(crate::i18n::t("Ask before making a copy")),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_secondary)
                            .child(crate::i18n::t("On: you confirm before a video without a lighter copy gets one when you pick it. Off: it starts on its own after you settle on the wallpaper.")),
                    ),
            )
            .child(self.switch_control(
                &p,
                "pref-light-ask",
                self.settings.lighten_ask,
                cx,
                |this, cx| {
                    this.settings.lighten_ask = !this.settings.lighten_ask;
                    save_settings(&this.settings);
                    cx.notify();
                },
            ))
            .into_any_element();
        let ffmpeg_line = if let Some(err) = &self.ffmpeg_error {
            crate::i18n::tf(
                "Could not install ffmpeg: {e}",
                &[("e", format!("{}", err))],
            )
        } else {
            crate::i18n::t("Install it for RustyWallpaper only. About 120 MB.").to_string()
        };
        let ffmpeg_row = h_flex()
            .w_full()
            .gap_3()
            .items_center()
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_sm()
                            .text_color(p.text)
                            .child(crate::i18n::t("Lighter copies need ffmpeg")),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_secondary)
                            .child(ffmpeg_line),
                    ),
            )
            .child(Self::card_button(
                &p,
                "pref-ffmpeg-install",
                if self.ffmpeg_installing {
                    crate::i18n::t("Installing ffmpeg…").into()
                } else {
                    crate::i18n::t("Install ffmpeg").into()
                },
                cx,
                |this, cx| {
                    if this.ffmpeg_installing {
                        return;
                    }
                    this.ffmpeg_installing = true;
                    this.ffmpeg_error = None;
                    cx.notify();
                    cx.spawn(async move |this, cx| {
                        let result = cx
                            .background_executor()
                            .spawn(async { crate::ffmpeg::install() })
                            .await;
                        let _ = this.update(cx, |this, cx| {
                            this.ffmpeg_installing = false;
                            match result {
                                Ok(_) => {
                                    this.ffmpeg_ready = true;
                                    this.ffmpeg_error = None;
                                    // The probe failed while the tool was missing; try again now.
                                    this.lighten_meta_asked.borrow_mut().clear();
                                    this.toast(crate::i18n::t("ffmpeg is ready"), cx);
                                }
                                Err(e) => {
                                    this.ffmpeg_error = Some(e);
                                }
                            }
                            cx.notify();
                        });
                    })
                    .detach();
                },
            ))
            .into_any_element();
        let mut lighten_body = v_flex().w_full().gap_3().child(light_switch);
        if !self.ffmpeg_ready {
            lighten_body = lighten_body.child(ffmpeg_row);
        }
        let lighten_body = lighten_body
            .child(ask_row)
            .child(preset_row)
            .child(estimate_row)
            .child(adv_toggle);
        let lighten_body = if adv_open {
            lighten_body.children(lighten_opts)
        } else {
            lighten_body
        };
        let lighten_card = Self::card_block(
            &p,
            crate::i18n::t("Lighter copies"),
            &light_desc,
            lighten_body.into_any_element(),
        );

        let audio_card = Self::card(
            &p,
            Some(IC[11]),
            crate::i18n::t("Wallpaper audio"),
            crate::i18n::t("Mutes the wallpaper's own sound, quiets it under other audio, or mutes it in fullscreen. Volume follows the slider."),
            audio_card_body,
        );

        let mut app_rows: Vec<AnyElement> = Vec::new();
        if self.settings.pause_apps.is_empty() {
            app_rows.push(
                div()
                    .text_xs()
                    .text_color(muted)
                    .child(crate::i18n::t("No apps yet, so the wallpaper never pauses for one."))
                    .into_any_element(),
            );
        }
        for (i, app) in self.settings.pause_apps.iter().enumerate() {
            let app = app.clone();
            app_rows.push(
                h_flex()
                    .id(format!("{}-{}", "pref-app", i))
                    .w_full()
                    .h(px(26.))
                    .px_2()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(border)
                    .bg(p.tile_bg)
                    .items_center()
                    .justify_between()
                    .text_sm()
                    .child(app)
                    .child(
                        div()
                            .id(format!("{}-{}", "pref-app-x", i))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(muted)
                            .hover(|s| s.text_color(fg))
                            .child(glyph('\u{E711}', 10., muted))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                if i < this.settings.pause_apps.len() {
                                    this.settings.pause_apps.remove(i);
                                    save_settings(&this.settings);
                                }
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
            );
        }
        let pause_apps_card = Self::pref_wide_card(
            &p,
            IC[13],
            crate::i18n::t("Pause while running"),
            crate::i18n::t("Apps that keep the wallpaper paused while they are in front. Type a process name, then press Enter or Add."),
            vec![
                h_flex()
                    .w_full()
                    .gap_1()
                    .items_center()
                    .child(div().flex_1().min_w_0().child(self.pref_field(
                        &p,
                        "pref-pause-app-field",
                        self.pause_app_state.clone(),
                    )))
                    .child(Self::kit_button("pref-add-app", "Add", cx, |this, cx| {
                        let app = this.pause_app_state.read(cx).value().trim().to_string();
                        if !app.is_empty() && !this.settings.pause_apps.contains(&app) {
                            this.settings.pause_apps.push(app);
                            save_settings(&this.settings);
                        }
                    }))
                    .child(Self::kit_button("pref-clear-apps", "Clear", cx, |this, cx| {
                        this.settings.pause_apps.clear();
                        save_settings(&this.settings);
                        cx.notify();
                    }))
                    .into_any_element(),
                v_flex().w_full().gap_1().children(app_rows).into_any_element(),
            ],
        );

        // Show-on-desktop visibility: each switch hides one whole
        // surface via apply_desktop_visibility (engine documents,
        // sent live). Lives on Behavior because these are appearance
        // switches, not automation — Automation is for rules that
        // react to events, and burying appearance there is how the
        // icons switch ended up invisible on the wrong tab.
        let mut vis_cards: Vec<AnyElement> = Vec::new();
        let vis_defs: [(&str, &str, &str, fn(&Settings) -> bool, fn(&mut Settings)); 5] = [
            (
                "pref-vis-taskbar",
                crate::i18n::t("Taskbar styling"),
                crate::i18n::t("The engine's taskbar look over the desktop taskbar."),
                |s| s.show_taskbar,
                |s| s.show_taskbar = !s.show_taskbar,
            ),
            (
                "pref-vis-widgets",
                crate::i18n::t("Desktop widgets"),
                crate::i18n::t("Clock, weather and stat widgets on the desktop."),
                |s| s.show_widgets,
                |s| s.show_widgets = !s.show_widgets,
            ),
            (
                "pref-vis-startmenu",
                crate::i18n::t("Start Menu styling"),
                crate::i18n::t("The engine's Start Menu look."),
                |s| s.show_start_menu,
                |s| s.show_start_menu = !s.show_start_menu,
            ),
            (
                "pref-vis-hud",
                crate::i18n::t("Taskbar HUD stats"),
                crate::i18n::t("Live stats in the taskbar."),
                |s| s.show_hud,
                |s| s.show_hud = !s.show_hud,
            ),
            (
                "pref-vis-icons",
                crate::i18n::t("Desktop icons & files"),
                crate::i18n::t("Off hides every icon and file on the desktop."),
                |s| s.show_desktop_icons,
                |s| s.show_desktop_icons = !s.show_desktop_icons,
            ),
        ];
        for (id, label, desc, get, flip) in vis_defs {
            let on = get(&self.settings);
            vis_cards.push(Self::card(
                &p,
                Some(IC[17]),
                label,
                desc,
                self.switch_control(&p, id, on, cx, move |this, cx| {
                    flip(&mut this.settings);
                    save_settings(&this.settings);
                    this.apply_desktop_visibility(cx);
                    cx.notify();
                }),
            ));
        }

        if self.startup_known.is_none() {
            cx.spawn(async move |this, cx| {
                let got = cx
                    .background_executor()
                    .spawn(async { engine::query_startup().ok() })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    if let Some(v) = got {
                        this.startup_known =
                            Some(v.get("enabled").and_then(|e| e.as_bool()).unwrap_or(false));
                        // Only an answer repaints. The paint asks while the state is
                        // unknown, so repainting for a refusal would never end.
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        // Startup row state: known flips after the engine answers; unknown
        // shows the stored setting so the page never blanks on it.
        let startup_on = self.startup_known.unwrap_or(self.settings.start_with_windows);
        let startup_note = match self.startup_known {
            Some(true) => "Registered. The tray stub and engine start with Windows.",
            Some(false) => "Not registered.",
            None => "Asking the engine…",
        };
        let startup_card = Self::card(
            &p,
            Some(IC[12]),
            crate::i18n::t("Start with Windows"),
            startup_note,
            self.switch_control(&p, "pref-startup", startup_on, cx, |this, cx| {
                let next = !this
                    .startup_known
                    .unwrap_or(this.settings.start_with_windows);
                this.settings.start_with_windows = next;
                this.settings.autostart_declined = !next;
                this.startup_known = Some(next);
                save_settings(&this.settings);
                cx.spawn(async move |this, cx| {
                    let _ = cx
                        .background_executor()
                        .spawn(async move { engine::set_startup(next) })
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        this.playing = engine::status();
                        cx.notify();
                    });
                })
                .detach();
                cx.notify();
            }),
        );

        let hk_field_row = |label: &str, field: &str, state: Entity<InputState>| {
            h_flex()
                .w_full()
                .gap_2()
                .items_center()
                .child(
                    div()
                        .w(px(170.))
                        .flex_none()
                        .text_xs()
                        .text_color(muted)
                        .child(crate::i18n::t(label).to_string()),
                )
                .child(div().flex_1().min_w_0().child(self.pref_field(
                    &p, field, state,
                )))
                .into_any_element()
        };
        // (slot picker helpers are associated fns below; rows built inline)
        // Day/night is ONE rule card (mode + both paths + hours):
        // three loose cards made it look like three unrelated
        // settings and the picks read as inert text fields.
        let daynight_card = Self::pref_wide_card(
            &p,
            IC[15],
            crate::i18n::t("Day / night auto-switch"),
            "Swaps the wallpaper at your day and night hours, or follows the Windows theme. Pick a library video for each slot, or leave it on the shared wallpaper.",
            vec![
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .w(px(170.))
                            .flex_none()
                            .text_xs()
                            .text_color(muted)
                            .child(crate::i18n::t("Mode")),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Self::pref_segment(
                                &p,
                                "pref-auto-switch",
                                &[("off", "Off"), ("theme", "Theme"), ("schedule", "Schedule")],
                                &self.settings.auto_switch_mode,
                                cx,
                                |this, v| {
                                    this.settings.auto_switch_mode = v.to_string();
                                    crate::state::save_settings(&this.settings);
                                    // The slot logic lives engine-side; send now so
                                    // picking Theme/Schedule switches immediately,
                                    // not on the next Apply.
                                    this.send_engine_settings_pending = true;
                                },
                            ))
                            .into_any_element(),
                    )
                    .into_any_element(),
                Self::daynight_slot_row(&p, crate::i18n::t("Day wallpaper"), &self.settings.day_path, true, cx, self),
                Self::daynight_slot_row(&p, crate::i18n::t("Night wallpaper"), &self.settings.night_path, false, cx, self),
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .w(px(170.))
                            .flex_none()
                            .text_xs()
                            .text_color(muted)
                            .child(crate::i18n::t("Switch hours (tap to step)")),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .children([
                                Self::pref_button(
                                    &p,
                                    "pref-day-hour",
                                    crate::i18n::tf("Day {hour}", &[("hour", self.settings.day_hour.to_string())]),
                                    false,
                                    cx,
                                    |this, cx| {
                                        this.settings.day_hour = (this.settings.day_hour + 1) % 24;
                                        save_settings(&this.settings);
                                        this.send_engine_settings_pending = true;
                                        cx.notify();
                                    },
                                )
                                .into_any_element(),
                                Self::pref_button(
                                    &p,
                                    "pref-night-hour",
                                    crate::i18n::tf("Night {hour}", &[("hour", self.settings.night_hour.to_string())]),
                                    false,
                                    cx,
                                    |this, cx| {
                                        this.settings.night_hour = (this.settings.night_hour + 1) % 24;
                                        save_settings(&this.settings);
                                        this.send_engine_settings_pending = true;
                                        cx.notify();
                                    },
                                )
                                .into_any_element(),
                            ])
                            .into_any_element(),
                    )
                    .into_any_element(),
            ],
        );

        let hk_automation_card = Self::pref_wide_card(
            &p,
            IC[14],
            "Hotkeys",
            &crate::i18n::tf(
                "{summary} · Selector: {selector}. Enter applies. An unknown combo keeps the old one.",
                &[
                    (
                        "summary",
                        crate::i18n::tf(
                            "Hotkeys: {hotkeys} · Day: {day} · Night: {night}",
                            &[
                                ("hotkeys", crate::i18n::t(if self.settings.hotkeys { "On" } else { "Disabled" }).to_string()),
                                ("day", crate::i18n::t(if self.settings.day_path.is_empty() { "Unassigned" } else { "Set" }).to_string()),
                                ("night", crate::i18n::t(if self.settings.night_path.is_empty() { "Unassigned" } else { "Set" }).to_string()),
                            ],
                        ),
                    ),
                    ("selector", format!("{}", crate::hotkey::LABEL)),
                ],
            ),
            vec![
                self.switch_control(&p, "pref-hotkeys", self.settings.hotkeys, cx, |this, cx| {
                    this.settings.hotkeys = !this.settings.hotkeys;
                    save_settings(&this.settings);
                    cx.notify();
                }),
                hk_field_row(crate::i18n::t("Wallpaper selector (Win+T always works)"), "pref-selector-hk", self.selector_hotkey_state.clone()),
                hk_field_row(crate::i18n::t("Pause / resume"), "pref-hk-pause", self.hotkey_states[0].clone()),
                hk_field_row(crate::i18n::t("Mute toggle"), "pref-hk-mute", self.hotkey_states[1].clone()),
                hk_field_row(crate::i18n::t("Next wallpaper"), "pref-hk-next", self.hotkey_states[2].clone()),
                hk_field_row(crate::i18n::t("Previous wallpaper"), "pref-hk-prev", self.hotkey_states[3].clone()),
            ],
        );

        // ---- accent (Behavior > Appearance) --------------------------
        let accent_body = {
            let cur = self.accent_base();
            let mut sw: Vec<AnyElement> = Vec::new();
            for c in crate::state::ACCENT_CHOICES {
                let on = c == cur;
                sw.push(
                    div()
                        .id(format!("pref-accent-{:06X}", c))
                        .w(px(24.))
                        .h(px(24.))
                        .flex_none()
                        .rounded(px(12.))
                        .border_2()
                        .border_color(if on { p.text } else { p.divider })
                        .bg(crate::palette::hex_for_pref(c))
                        .hover(|s| s.border_color(p.text_secondary))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.set_accent_color(c, cx);
                        }))
                        .into_any_element(),
                );
            }
            h_flex()
                .w_full()
                .gap_2()
                .items_center()
                .children(sw)
                .child(div().flex_1().min_w_0().child(self.pref_field(&p, "pref-accent-hex", self.accent_state.clone())))
                .child(
                    div()
                        .w(px(32.))
                        .h(px(32.))
                        .flex_none()
                        .rounded(px(8.))
                        .overflow_hidden()
                        .child(match crate::brand::mark_tile(cur) {
                            Some(m) => img(m).w_full().h_full().object_fit(gpui_kit::ObjectFit::Contain).into_any_element(),
                            None => div().w_full().h_full().bg(p.accent).into_any_element(),
                        })
                        .into_any_element(),
                )
                .into_any_element()
        };

        // ---- UI font (Behavior > Appearance) -------------------------
        let font_body = {
            // RF `font_choices`: Inal first, then installed sorted.
            // The picker prepends a Default row ("" = RF default story)
            // and highlights the selected row; Segoe sits at the top
            // of the list, no first-28 alphabetical serif dump.
            let fams = crate::ui_font::system_families(cx);
            let cur = self.settings.font_family.clone();
            let query = self.font_query_state.read(cx).value().trim().to_lowercase();
            let mut entries: Vec<(String, String)> = vec![(String::new(), "Default".to_string())];
            if let Some(i) = fams.iter().position(|f| f == "Segoe UI") {
                entries.push((fams[i].clone(), fams[i].clone()));
            }
            if let Some(i) = fams.iter().position(|f| f == crate::ui_font::BUNDLED_NAME) {
                entries.push((fams[i].clone(), fams[i].clone()));
            }
            for f in &fams {
                if f == "Segoe UI" || f == crate::ui_font::BUNDLED_NAME {
                    continue;
                }
                entries.push((f.clone(), f.clone()));
            }
            let mut rows: Vec<AnyElement> = Vec::new();
            for (value, label) in entries {
                if !query.is_empty() && !label.to_lowercase().contains(&query) {
                    continue;
                }
                let on = cur == value;
                let v = value.clone();
                rows.push(
                    div()
                        .id(format!("pref-font-{}", if value.is_empty() { "default".to_string() } else { value.clone() }))
                        .h(px(26.))
                        .px_2()
                        .rounded(px(6.))
                        .flex()
                        .items_center()
                        .text_sm()
                        .bg(if on { p.selection } else { p.tile_bg })
                        .text_color(if on { p.text } else { p.text_secondary })
                        .hover(|s| s.bg(p.tile_hover))
                        .child(label)
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.set_font_family(v.clone(), cx);
                        }))
                        .into_any_element(),
                );
            }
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
                        .border_color(p.divider)
                        .bg(p.tile_bg)
                        .flex()
                        .items_center()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(Input::new(&self.font_query_state).appearance(false).px_0()),
                )
                .child(
                    v_flex()
                        .id("pref-font-list")
                        .w_full()
                        .h(px(168.))
                        .overflow_y_scroll()
                        .gap_1()
                        .children(rows),
                )
                .into_any_element()
        };

        // ---- text size + animations ----------------------------------
        let textsize_body = {
            let cur = self.settings.text_percent;
            let mut row: Vec<AnyElement> = Vec::new();
            for pct in [87u16, 93, 100, 112, 125] {
                row.push(Self::pref_button(
                    &p,
                    format!("pref-textsize-{}", pct),
                    format!("{}%", pct),
                    cur == pct,
                    cx,
                    move |this, cx| this.set_text_percent(pct, cx),
                ));
            }
            h_flex().w_full().gap_1().children(row).into_any_element()
        };
        let anim_body = {
            let cur = crate::motion::AnimPref::parse(&self.settings.animations);
            h_flex().w_full().gap_1().children([
                Self::pref_button(&p, "pref-anim-system", "System".into(), cur == crate::motion::AnimPref::System, cx, |this, cx| {
                    this.set_anim_pref(crate::motion::AnimPref::System, cx);
                }).into_any_element(),
                Self::pref_button(&p, "pref-anim-on", "On".into(), cur == crate::motion::AnimPref::On, cx, |this, cx| {
                    this.set_anim_pref(crate::motion::AnimPref::On, cx);
                }).into_any_element(),
                Self::pref_button(&p, "pref-anim-off", "Off".into(), cur == crate::motion::AnimPref::Off, cx, |this, cx| {
                    this.set_anim_pref(crate::motion::AnimPref::Off, cx);
                }).into_any_element(),
            ]).into_any_element()
        };

        let reset_card = Self::card(
            &p,
            Some(IC[22]),
            crate::i18n::t("Reset defaults"),
            crate::i18n::t("Every preference back to factory."),
            Self::card_button(&p, "pref-reset", "Reset…".into(), cx, |this, cx| {
                let prev = this.settings.clone();
                this.settings = Settings::default();
                crate::ui_font::prepare(&this.settings.font_family, cx);
                this.look.font_family =
                    crate::ui_font::font(cx, &this.settings.font_family).to_string();
                this.look.text_px = crate::state::rem_for_percent(this.settings.text_percent);
                crate::ui_font::apply_to_theme(cx, &this.look.font_family.clone(), this.look.text_px);
                save_settings(&this.settings);
                this.arm_undo(
                    crate::i18n::t("Preferences reset to defaults"),
                    crate::UndoAction::Settings(prev),
                    cx,
                );
                cx.notify();
            }),
        );

        // ---- Setup backup (Links tab) --------------------------------
        let setup_card = {
            let path = crate::setup_export_path().to_string_lossy().into_owned();
            let desc = crate::i18n::tf(
                "Export writes settings, widget layouts, playlists and favorites to {path}. Import reads that same file back. Library media files stay where they are.",
                &[("path", path.clone())],
            );
            Self::card(
                &p,
                Some(IC[22]),
                crate::i18n::t("Export or import a setup"),
                &desc,
                h_flex().w_full().gap_1().children([
                    Self::card_button(&p, "pref-setup-export", "Export setup".into(), cx, |this, cx| {
                        match this.export_setup() {
                            Ok(path) => this.toast(&crate::i18n::tf("Setup exported to {path}", &[("path", path)]), cx),
                            Err(e) => this.note = Some(e),
                        }
                        cx.notify();
                    })
                    .into_any_element(),
                    Self::card_button(&p, "pref-setup-import", "Import setup".into(), cx, |this, cx| {
                        match this.import_setup(cx) {
                            Ok(summary) => this.toast(&summary, cx),
                            Err(e) => this.note = Some(e),
                        }
                        cx.notify();
                    })
                    .into_any_element(),
                ]).into_any_element(),
            )
        };

        // ---- Updates (Behavior tab) ----------------------------------
        let update_card = {
            let version = crate::updater::CURRENT_VERSION;
            let mut desc = crate::i18n::tf("This build is version {version}. Nothing downloads or installs on its own.", &[("version", format!("{}", version))]);
            let mut buttons: Vec<AnyElement> = Vec::new();
            let mut release_url: Option<String> = None;
            match self.update_result.clone() {
                None => {}
                Some(crate::updater::UpdateCheck::NotConfigured) => {
                    desc = crate::i18n::tf("This build is version {version}. No update channel is configured yet, so there is nothing to check against.", &[("version", format!("{}", version))]);
                }
                Some(crate::updater::UpdateCheck::UpToDate { current }) => {
                    desc = crate::i18n::tf("Version {current} is the latest on the channel.", &[("current", format!("{}", current))]);
                }
                Some(crate::updater::UpdateCheck::Available { current, latest, url, notes }) => {
                    desc = if notes.is_empty() {
                        crate::i18n::tf("Version {latest} is out. This build is {current}.", &[("latest", format!("{}", latest)), ("current", format!("{}", current))])
                    } else {
                        crate::i18n::tf("Version {latest} is out (this build is {current}). {notes}", &[("latest", format!("{}", latest)), ("current", format!("{}", current)), ("notes", format!("{}", notes))])
                    };
                    release_url = Some(url);
                }
                Some(crate::updater::UpdateCheck::Failed { error, .. }) => {
                    desc = crate::i18n::tf("Could not check for updates: {error}", &[("error", format!("{}", error))]);
                }
            }
            buttons.push(Self::card_button(
                &p,
                "pref-update-check",
                if self.update_checking { crate::i18n::t("Checking…").into() } else { crate::i18n::t("Check now").into() },
                cx,
                |this, cx| {
                    if this.update_checking {
                        return;
                    }
                    this.update_checking = true;
                    cx.notify();
                    cx.spawn(async move |this, cx| {
                        let result = cx
                            .background_executor()
                            .spawn(async { crate::updater::check_now() })
                            .await;
                        let _ = this.update(cx, |this, cx| {
                            this.update_checking = false;
                            this.update_result = Some(result);
                            cx.notify();
                        });
                    })
                    .detach();
                },
            ));
            if let Some(url) = release_url {
                buttons.push(Self::card_button(
                    &p,
                    "pref-update-open",
                    crate::i18n::t("Open release page").into(),
                    cx,
                    move |this, cx| {
                        Self::open_url(&url);
                        cx.notify();
                        let _ = this;
                    },
                ));
            }
            Self::card(
                &p,
                Some(IC[22]),
                "Updates",
                &desc,
                h_flex().w_full().gap_1().children(buttons).into_any_element(),
            )
        };

        // ---- Creator Links + sources (Links tab) ---------------------
        let mut link_rows: Vec<AnyElement> = Vec::new();
        for link in crate::social_links::SocialLinks::all {
            let url = link.url.to_string();
            link_rows.push(Self::card(
                &p,
                Some(IC[19]),
                &crate::i18n::tf(
                    "{name} · {subtitle}",
                    &[("name", link.name.to_string()), ("subtitle", crate::i18n::t(link.subtitle).to_string())],
                ),
                link.url,
                Self::card_button(&p, format!("pref-link-{}", link.name), "Open".into(), cx, move |this, cx| {
                    Self::open_url(&url);
                    cx.notify();
                }),
            ));
        }
        for src in crate::social_links::WallpaperSources::all {
            let url = src.url.to_string();
            link_rows.push(Self::card(
                &p,
                Some(IC[20]),
                &crate::i18n::tf("Get wallpapers · {name}", &[("name", src.name.to_string())]),
                src.url,
                Self::card_button(&p, format!("pref-src-{}", src.name), "Open".into(), cx, move |this, cx| {
                    Self::open_url(&url);
                    cx.notify();
                }),
            ));
        }

        // ---- Wallpaper Engine library connection (Links tab, issue #5) ---
        // The toggle lists the user's own Wallpaper Engine wallpapers (Steam
        // Workshop 431960 and the WE projects) in the library, in place; the
        // description is the live answer (off / found / not found here).
        let we_on = self.settings.we_library;
        let we_count = self
            .videos
            .iter()
            .filter(|v| !crate::state::in_library(v))
            .count();
        let we_has_folders = !self.settings.we_folders.is_empty();
        let we_desc: String = if !we_on {
            crate::i18n::t("Shows the wallpapers from your Wallpaper Engine library (Steam Workshop and your WE projects) in the library, in place.").to_string()
        } else if we_count > 0 && we_has_folders {
            crate::i18n::tf(
                "Connected: {count} wallpapers from your Wallpaper Engine library and your folders show in the library and stay where they are.",
                &[("count", we_count.to_string())],
            )
        } else if we_count > 0 {
            crate::i18n::tf(
                "Connected: {count} wallpapers from your Wallpaper Engine library show in the library and stay where Steam keeps them.",
                &[("count", we_count.to_string())],
            )
        } else if we_has_folders {
            crate::i18n::t("No wallpapers were found in your folders yet. Each wallpaper needs its own folder with a project.json inside.").to_string()
        } else {
            crate::i18n::t("No Wallpaper Engine library was found on this PC. Steam keeps Workshop wallpapers under steamapps\\workshop\\content\\431960.").to_string()
        };
        let we_library_card = Self::card(
            &p,
            Some(IC[16]),
            crate::i18n::t("Wallpaper Engine library"),
            &we_desc,
            self.switch_control(&p, "pref-we-library", we_on, cx, |this, cx| {
                this.settings.we_library = !this.settings.we_library;
                save_settings(&this.settings);
                cx.notify();
                // The scan walks the Steam Workshop tree: keep it off the UI thread.
                this.rescan_library_off_thread(cx);
            }),
        );
        // Folders of Wallpaper Engine wallpapers downloaded outside Steam (no
        // Steam or WE install needed): each one is scanned like the WE library
        // and nothing is copied (issue #5).
        let mut we_extra: Vec<AnyElement> = Vec::new();
        if we_on {
            we_extra.push(Self::card(
                &p,
                Some('\u{E8B7}'),
                crate::i18n::t("Downloaded wallpapers"),
                crate::i18n::t("Add any folder of Wallpaper Engine wallpapers you got outside Steam. One folder per wallpaper, with a project.json inside. It is scanned like your WE library and nothing is copied."),
                Self::card_button(
                    &p,
                    "pref-we-add-folder",
                    crate::i18n::t("Add folder…").into(),
                    cx,
                    |this, cx| {
                        cx.spawn(async move |this, cx| {
                            let picked = cx
                                .background_executor()
                                .spawn(async { crate::we_library::pick_folder() })
                                .await;
                            if let Some(dir) = picked {
                                let _ = this.update(cx, |this, cx| {
                                    let folder = dir.to_string_lossy().into_owned();
                                    if !this
                                        .settings
                                        .we_folders
                                        .iter()
                                        .any(|f| f.eq_ignore_ascii_case(&folder))
                                    {
                                        this.settings.we_folders.push(folder);
                                        save_settings(&this.settings);
                                        this.toast(
                                            crate::i18n::t("Folder added to the library"),
                                            cx,
                                        );
                                        this.rescan_library_off_thread(cx);
                                    }
                                    cx.notify();
                                });
                            }
                        })
                        .detach();
                    },
                ),
            ));
            for (index, folder) in self.settings.we_folders.iter().enumerate() {
                let title = std::path::Path::new(folder)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| folder.clone());
                let folder_owned = folder.clone();
                we_extra.push(Self::card(
                    &p,
                    Some('\u{E8B7}'),
                    &title,
                    folder,
                    Self::card_button(
                        &p,
                        format!("pref-we-folder-{index}"),
                        crate::i18n::t("Remove").into(),
                        cx,
                        move |this, cx| {
                            this.settings.we_folders.retain(|f| {
                                !f.eq_ignore_ascii_case(&folder_owned)
                            });
                            save_settings(&this.settings);
                            this.rescan_library_off_thread(cx);
                            cx.notify();
                        },
                    ),
                ));
            }
        }

        // ---- assemble by page ---------------------------------------
        // Every card is filed under one page of `preferences_nav`; the
        // rail, the page cards and the search box all read that table.
        use crate::ui::preferences_nav as nav;

        let accent_card = Self::card(
            &p,
            Some(IC[1]),
            crate::i18n::t("Accent colour"),
            crate::i18n::t("Brand mark, selection and Apply follow instantly."),
            accent_body,
        );
        let font_card = Self::card(
            &p,
            Some(IC[2]),
            crate::i18n::t("UI font"),
            crate::i18n::t("Default is Segoe UI Variable Text. Inal Sans loads only when chosen."),
            font_body,
        );
        let textsize_card = Self::card(
            &p,
            Some(IC[3]),
            crate::i18n::t("Text size"),
            crate::i18n::t("Scales every label in the studio."),
            textsize_body,
        );
        let anim_card = Self::card(
            &p,
            Some(IC[4]),
            "Animations",
            crate::i18n::t("System follows Windows' Animation effects."),
            anim_body,
        );
        let transition_card = Self::card(
            &p,
            Some(IC[5]),
            "Transition",
            crate::i18n::t("Fade or a circle reveal between wallpapers. Reveal length is below."),
            v_flex().w_full().gap_2().children([
                transition_row,
                transition_time_row,
            ]).into_any_element(),
        );
        let performance_card = Self::card(
            &p,
            Some(IC[0]),
            crate::i18n::t("Live cost"),
            crate::i18n::t("Numbers, charts and what the engine costs right now."),
            Self::card_button(&p, "pref-go-performance", crate::i18n::t("Open Performance").into(), cx, |this, cx| {
                this.page = crate::layout::PAGE_PERFORMANCE;
                cx.notify();
            }),
        );
        let build = litewall_win::session::windows_build();
        let theme_word = if self.p.dark { "dark" } else { "light" };
        let material_word = if self.glass_shown {
            "glass"
        } else if self.p.dark {
            "dark"
        } else {
            "light"
        };
        let setup = crate::diagnostics::setup_line(
            build >= 22000,
            build,
            std::env::consts::ARCH,
            material_word,
            theme_word,
            "en",
        );
        let bug_url = crate::diagnostics::bug_report_url_with(
            crate::updater::CURRENT_VERSION,
            &setup,
        );
        let feature_url = crate::diagnostics::feature_request_url_with(
            crate::updater::CURRENT_VERSION,
        );
        let logs_card = Self::card(
            &p,
            Some(IC[18]),
            crate::i18n::t("Log files"),
            "studio.log keeps warnings and errors and rotates at 1 MB, crash.log keeps crashes with a backtrace, and glass.log keeps HyperGlass attach and poll lines. They stay in the RustyWallpaper folder on this PC.",
            Self::card_button(&p, "pref-open-logs", "Open log folder".into(), cx, |_, cx| {
                crate::state::open_folder(&crate::diagnostics::state_dir());
                cx.notify();
            }),
        );
        let report_card = Self::card(
            &p,
            Some(IC[19]),
            crate::i18n::t("Report a problem"),
            "Opens the GitHub issue form with your RustyWallpaper version and Windows details filled in. You see and can change every field before posting; log files are not attached for you.",
            h_flex()
                .gap_2()
                .child(Self::card_button(
                    &p,
                    "pref-report-bug",
                    crate::i18n::t("Report a bug").into(),
                    cx,
                    move |this, cx| {
                        Self::open_url(&bug_url);
                        this.toast(crate::i18n::t("Opened the GitHub bug form in your browser"), cx);
                    },
                ))
                .child(Self::card_button(
                    &p,
                    "pref-report-idea",
                    crate::i18n::t("Suggest a feature").into(),
                    cx,
                    move |this, cx| {
                        Self::open_url(&feature_url);
                        this.toast(crate::i18n::t("Opened the GitHub feature form in your browser"), cx);
                    },
                ))
                .into_any_element(),
        );

        let mut page_cards: Vec<Vec<AnyElement>> =
            (0..nav::PAGES.len()).map(|_| Vec::new()).collect();
        let slot = |id: &str| nav::page_index(id).expect("preferences_nav has the page");
        page_cards[slot("theme")] = vec![accent_card, font_card, textsize_card];
        page_cards[slot("motion")] = vec![anim_card, transition_card];
        let mut playback = self.perf_playback_cards(cx);
        playback.push(performance_card);
        page_cards[slot("performance")] = playback;
        page_cards[slot("lighten")] = vec![lighten_card];
        page_cards[slot("audio")] = vec![audio_card];
        page_cards[slot("desktop")] = vis_cards;
        let mut sources = vec![we_library_card];
        sources.extend(we_extra);
        page_cards[slot("sources")] = sources;
        page_cards[slot("hotkeys")] = vec![hk_automation_card];
        page_cards[slot("daynight")] = vec![daynight_card];
        let mut pause = vec![pause_apps_card];
        pause.extend(self.perf_pause_rule_cards(cx));
        page_cards[slot("pause")] = pause;
        page_cards[slot("startup")] = vec![startup_card];
        page_cards[slot("updates")] = vec![update_card];
        page_cards[slot("diagnostics")] = vec![logs_card, report_card, reset_card];
        page_cards[slot("backup")] = vec![setup_card];
        page_cards[slot("links")] = link_rows;

        // ---- the rail and the pane ----------------------------------
        let query = self.pref_query.read(cx).value().trim().to_string();
        let searching = !query.is_empty();
        let hits = nav::search(&query, |k| crate::i18n::t(k).to_string());
        let cat_ix = self.pref_cat.min(nav::CATS.len() - 1);
        let open_page = self.pref_page.filter(|&pi| pi < nav::PAGES.len() && !searching);
        let rail_cat = match open_page {
            Some(pi) => nav::PAGES[pi].cat,
            None => cat_ix,
        };

        // The scroll pane's children are the scroll targets: item 0 is the
        // heading and each card follows at `1 + card index`, so a search
        // hit can bring its card to the top of the pane.
        let mut body: Vec<AnyElement> = Vec::new();
        if searching {
            if hits.is_empty() {
                body.push(
                    v_flex()
                        .py_2()
                        .gap_1()
                        .child(div().text_sm().child(crate::i18n::t("Nothing matches").to_string()))
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.text_secondary)
                                .child(crate::i18n::t("Try another search, or clear the filter.").to_string()),
                        )
                        .into_any_element(),
                );
            }
            for (hi, hit) in hits.iter().enumerate() {
                let page = &nav::PAGES[hit.page];
                let cat = &nav::CATS[page.cat];
                let card = &page.cards[hit.card];
                let page_ix = hit.page;
                let card_ix = hit.card;
                let hit_cat = page.cat;
                let path = format!("{} / {}", crate::i18n::t(cat.name), crate::i18n::t(page.name));
                body.push(
                    h_flex()
                        .id(("pref-hit", hi))
                        .w_full()
                        .gap_3()
                        .items_center()
                        .px_3()
                        .py_2()
                        .rounded(px(9.))
                        .border_1()
                        .border_color(p.border)
                        .bg(p.card_bg)
                        .cursor_pointer()
                        .hover(|s| s.bg(p.hover))
                        .child(glyph(page.icon, 15., p.accent))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_0p5()
                                .child(div().text_sm().child(crate::i18n::t(card.title).to_string()))
                                .child(div().text_xs().text_color(p.text_secondary).child(path)),
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.pref_cat = hit_cat;
                            this.pref_page = Some(page_ix);
                            this.pref_flash = Some(card_ix);
                            this.pref_query.update(cx, |st, cx| st.set_value("", window, cx));
                            this.preferences_scroll.scroll_to_top_of_item(1 + card_ix);
                            cx.spawn(async move |this, cx| {
                                cx.background_executor()
                                    .timer(std::time::Duration::from_millis(1600))
                                    .await;
                                let _ = this.update(cx, |this, cx| {
                                    this.pref_flash = None;
                                    cx.notify();
                                });
                            })
                            .detach();
                            cx.notify();
                        }))
                        .into_any_element(),
                );
            }
        } else if let Some(pi) = open_page {
            let page = &nav::PAGES[pi];
            let cat = &nav::CATS[page.cat];
            let back_cat = page.cat;
            body.push(
                v_flex()
                    .gap_1()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1()
                            .text_xs()
                            .text_color(p.text_secondary)
                            .child(
                                h_flex()
                                    .id("pref-back")
                                    .px_1()
                                    .py_0p5()
                                    .rounded(px(5.))
                                    .gap_1()
                                    .items_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(p.hover))
                                    .child(glyph('\u{E76B}', 10., p.text_secondary))
                                    .child(crate::i18n::t(cat.name).to_string())
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                                        this.pref_cat = back_cat;
                                        this.pref_page = None;
                                        this.pref_flash = None;
                                        this.preferences_scroll.set_offset(gpui::point(px(0.), px(0.)));
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .text_lg()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(crate::i18n::t(page.name).to_string()),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(p.text_secondary)
                            .whitespace_normal()
                            .child(crate::i18n::t(page.blurb).to_string()),
                    )
                    .into_any_element(),
            );
            for (ci, card) in std::mem::take(&mut page_cards[pi]).into_iter().enumerate() {
                let flash = self.pref_flash == Some(ci);
                body.push(
                    div()
                        .w_full()
                        .when(flash, |d| d.rounded(px(13.)).border_1().border_color(p.accent))
                        .child(card)
                        .into_any_element(),
                );
            }
        } else {
            let cat = &nav::CATS[cat_ix];
            body.push(
                div()
                    .text_lg()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(crate::i18n::t(cat.name).to_string())
                    .into_any_element(),
            );
            for (pi, page) in nav::PAGES.iter().enumerate().filter(|(_, pg)| pg.cat == cat_ix) {
                let cat_here = cat_ix;
                body.push(
                    h_flex()
                        .id(("pref-page-card", pi))
                        .w_full()
                        .gap_3()
                        .items_center()
                        .px_3()
                        .py_2()
                        .rounded(px(10.))
                        .border_1()
                        .border_color(p.border)
                        .bg(p.card_bg)
                        .cursor_pointer()
                        .hover(|s| s.bg(p.hover))
                        .child(
                            div()
                                .size(px(32.))
                                .flex_none()
                                .rounded(px(8.))
                                .border_1()
                                .border_color(p.border)
                                .bg(p.tile_bg)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(glyph(page.icon, 16., p.accent)),
                        )
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_0p5()
                                .child(div().text_sm().child(crate::i18n::t(page.name).to_string()))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(p.text_secondary)
                                        .whitespace_normal()
                                        .child(crate::i18n::t(page.blurb).to_string()),
                                ),
                        )
                        .child(glyph('\u{E76C}', 12., p.text_secondary))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                            this.pref_cat = cat_here;
                            this.pref_page = Some(pi);
                            this.pref_flash = None;
                            this.preferences_scroll.set_offset(gpui::point(px(0.), px(0.)));
                            cx.notify();
                        }))
                        .into_any_element(),
                );
            }
        }

        let rail = v_flex()
            .id("pref-rail")
            .w(px(186.))
            .flex_none()
            .h_full()
            .overflow_y_scroll()
            .px_2()
            .py_3()
            .gap_1()
            .child(
                div()
                    .px_1()
                    .text_base()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(crate::i18n::t("Preferences")),
            )
            .child(
                h_flex()
                    .h(px(32.))
                    .px_2()
                    .mb_1()
                    .gap_1p5()
                    .items_center()
                    .rounded(px(7.))
                    .border_1()
                    .border_color(p.divider)
                    .bg(p.tile_bg)
                    .child(glyph('\u{E721}', 12., p.text_secondary))
                    .child(Input::new(&self.pref_query).appearance(false).px_0()),
            )
            .children((0..nav::CATS.len()).map(|ci| {
                let cat = &nav::CATS[ci];
                let on = !searching && rail_cat == ci;
                h_flex()
                    .id(("pref-cat", ci))
                    .h(px(32.))
                    .w_full()
                    .px_2()
                    .gap_2()
                    .items_center()
                    .rounded(px(7.))
                    .cursor_pointer()
                    .when(on, |d| d.bg(p.selection))
                    .hover(|s| s.bg(p.hover))
                    .child(glyph(cat.icon, 15., if on { p.accent } else { p.text_secondary }))
                    .child(
                        div()
                            .text_sm()
                            .text_color(if on { p.text } else { p.text_secondary })
                            .child(crate::i18n::t(cat.name).to_string()),
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                        this.pref_cat = ci;
                        this.pref_page = None;
                        this.pref_flash = None;
                        this.preferences_scroll.set_offset(gpui::point(px(0.), px(0.)));
                        cx.notify();
                    }))
                    .into_any_element()
            }));

        let pane = div()
            .relative()
            .flex_1()
            .h_full()
            .min_w_0()
            .min_h_0()
            .child(
                v_flex()
                    .id("preferences-body")
                    .size_full()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.preferences_scroll)
                    .px_4()
                    .py_3()
                    .gap_2()
                    .children(body),
            )
            .child(
                Scrollbar::vertical(&self.preferences_scroll)
                    .id("preferences-scrollbar")
                    .mode(ScrollbarMode::Scrolling),
            );

        // `h_flex` aligns its children to the middle by default; this row
        // is a two-column page, so both columns start at the top and fill
        // the pane's height.
        h_flex()
            .size_full()
            .items_start()
            .child(rail)
            .child(pane)
            .into_any_element()
    }
}
