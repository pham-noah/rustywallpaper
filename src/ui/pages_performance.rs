//! Performance page: read-only engine numbers — big tiles on top,
//! then one bordered card per stat group (rows inside), the
//! autostart switch card and the version card. Its own page now
//! (header "Performance"), not the Desktop page's Live Stats tab.
//! `perf_stats_body` stays a pure body so the hidden Desktop page
//! can still compose it. The page-level Apply is the header's.
//! The autostart card mirrors Preferences: state from
//! `query_startup()` (cached in `startup_known`), toggled via
//! register/unregister on the background executor.

use gpui_kit::component::scroll::{Scrollbar, ScrollbarMode};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::engine;
use crate::palette::Palette;
use crate::Studio;

/// Numeric top-level status field, formatted or `–`.
fn top_num(raw: &serde_json::Value, key: &str) -> String {
    raw.get(key)
        .and_then(|v| v.as_f64())
        .map(|x| format!("{x:.0}"))
        .unwrap_or_else(|| "–".into())
}

impl Studio {
    /// Unbiased (Mica) delegate; see the doc on the `wgt_` helper.
    pub(crate) fn perf_heading(p: &Palette, text: &str) -> AnyElement {
        Self::pref_heading(p, text)
    }

    /// Unbiased (Mica) delegate; see the doc on the `wgt_` helper.
    pub(crate) fn perf_caption(p: &Palette, text: &str) -> AnyElement {
        Self::pref_caption(p, text)
    }

    /// One stat row inside a group card: label left (secondary),
    /// value right (text), 26px, full width, no own tile fill — the
    /// card shell carries the fill now.
    pub(crate) fn perf_row(p: &Palette, label: &str, value: String) -> AnyElement {
        h_flex()
            .w_full()
            .min_h(px(26.))
            .px_1()
            .items_center()
            .justify_between()
            .gap_3()
            .child(div().flex_1().min_w_0().truncate().text_sm().text_color(p.text_secondary).child(crate::i18n::t(label).to_string()))
            .child(div().min_w_0().truncate().text_sm().font_weight(gpui::FontWeight::MEDIUM).text_color(p.text).child(value))
            .into_any_element()
    }

    /// One stat group: heading INSIDE the card shell (small semibold
    /// caps label over the rows), so groups read as labelled panels,
    /// not heading-plus-loose-box pairs. Same shell language as
    /// `cards::card` (radius 8, hover fill, 1px border).
    fn perf_group(p: &Palette, title: &str, sub: &str, rows: Vec<AnyElement>) -> AnyElement {
        let mut col = v_flex()
            .w_full()
            .gap(px(2.))
            .px_3()
            .py_2()
            .child(
                div()
                    .text_xs()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .child(crate::i18n::t(title).to_string()),
            );
        if !sub.is_empty() {
            col = col.child(div().text_xs().text_color(p.text_secondary).child(crate::i18n::t(sub).to_string()));
        }
        col = col.gap(px(4.)).children(rows);
        div()
            .w_full()
            .rounded(px(8.))
            .bg(p.hover)
            .border_1()
            .border_color(p.border)
            .child(col)
            .into_any_element()
    }

    /// Bare metric tile (no border of its own — sits inside a light
    /// group card): small caps label over a large semibold number,
    /// optional unit. Numbers first, words second.
    fn perf_metric(p: &Palette, label: &str, value: String, unit: &str) -> AnyElement {
        let mut row = h_flex().items_center().gap_1();
        row = row.child(
            div()
                .text_lg()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(p.text)
                .truncate()
                .child(value),
        );
        if !unit.is_empty() {
            row = row.child(div().text_xs().text_color(p.text_secondary).child(unit.to_string()));
        }
        v_flex()
            .flex_1()
            .min_w(px(110.))
            .gap(px(1.))
            .child(
                div()
                    .text_xs()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(p.text_secondary)
                    .child(crate::i18n::t(label).to_string()),
            )
            .child(row)
            .into_any_element()
    }

    /// Thin bar under a metric: accent fill = `frac` of the track,
    /// track = faint tile wash. Only for bounded 0..=100 percents.
    fn perf_bar(p: &Palette, frac: f32) -> AnyElement {
        let f = frac.clamp(0.0, 1.0);
        div()
            .w_full()
            .h(px(4.))
            .rounded_full()
            .bg(p.tile_bg)
            .child(
                div()
                    .h_full()
                    .w(px((140.0 * f).max(0.0)))
                    .max_w_full()
                    .rounded_full()
                    .bg(p.accent),
            )
            .into_any_element()
    }

    /// Trend card: the last ~36 poll samples as thin bars (fps) over a
    /// memory readout. History is sampled in the status poll
    /// (`perf_hist`), so this render is pure: last N, no computation
    /// beyond scaling for the eye. Plain verdict on top — a normal
    /// user reads "Smooth · 142 MB" before any number table.
    fn perf_trend(&self, p: &Palette) -> AnyElement {
        let n = self.playing.as_ref();
        let verdict = match n {
            Some(n) if n.error.is_empty() && (n.state == "video" || n.state == "playing" || n.state == "static-gpu" || n.state == "web") => {
                crate::i18n::t("Playing smoothly")
            }
            Some(n) if !n.error.is_empty() => crate::i18n::t("Engine error"),
            Some(n) if n.state.is_empty() || n.state == "not-running" => crate::i18n::t("Nothing playing"),
            Some(_) => crate::i18n::t("Engine up, not presenting"),
            None => crate::i18n::t("Polling the engine…"),
        };
        let fps_now = self.perf_last_fps;
        let mem_now = n.map(|n| n.private_mb).unwrap_or(0.0);
        let mem_word = crate::i18n::t(if mem_now > 900.0 {
            "heavy"
        } else if mem_now > 450.0 {
            "healthy"
        } else if mem_now > 0.0 {
            "light"
        } else {
            "–"
        });
        let hist: Vec<(f32, f32)> = self.perf_hist.iter().rev().take(36).cloned().collect();
        let max_fps = hist.iter().map(|(f, _)| *f).fold(1.0f32, f32::max).max(30.0);
        let mut bars: Vec<AnyElement> = Vec::new();
        if hist.is_empty() {
            bars.push(
                div()
                    .text_sm()
                    .text_color(p.text_secondary)
                    .child(crate::i18n::t("Collecting samples. The trend appears in a few seconds."))
                    .into_any_element(),
            );
        } else {
            for (f, _) in hist.iter().rev() {
                let hgt = (f / max_fps * 44.0).clamp(2.0, 44.0);
                bars.push(
                    div()
                        .w(px(5.))
                        .h(px(hgt))
                        .rounded_full()
                        .bg(p.accent)
                        .flex_none()
                        .into_any_element(),
                );
            }
        }
        let mut col = v_flex()
            .w_full()
            .gap(px(4.))
            .px_3()
            .py_2()
            .child(
                div()
                    .text_xs()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .child(crate::i18n::t("Trend")),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(p.text_secondary)
                    .child(crate::i18n::tf(
                        "{verdict} · {fps} fps · {mem} MB ({mem_word}) · last minute",
                        &[
                            ("verdict", verdict.to_string()),
                            ("fps", format!("{fps_now:.0}")),
                            ("mem", format!("{mem_now:.0}")),
                            ("mem_word", mem_word.to_string()),
                        ],
                    )),
            )
            .child(
                h_flex()
                    .w_full()
                    .h(px(48.))
                    .items_end()
                    .gap(px(2.))
                    .children(bars),
            );
        let _ = &mut col;
        div()
            .w_full()
            .rounded(px(8.))
            .bg(p.hover)
            .border_1()
            .border_color(p.border)
            .child(col)
            .into_any_element()
    }

    /// The playback dials: quality preset, frame rate, render size, the
    /// battery cap, the governor, waiting frames and the memory knobs.
    /// Preferences draws these on its Frame rate, size and memory page;
    /// the Performance page keeps the numbers, charts and live cost.
    pub(crate) fn perf_playback_cards(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = self.p;
        let mut cards: Vec<AnyElement> = Vec::new();
        {
            let cur = self.settings.quality_preset.clone();
            let mut preset_cards: Vec<AnyElement> = Vec::new();
            for preset in crate::state::QUALITY_PRESETS {
                let on = cur == preset.name;
                let name = preset.name.to_string();
                preset_cards.push(
                    div()
                        .id(format!("perf-preset-{name}"))
                        .flex_1()
                        .min_w_0()
                        .p(px(10.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(if on { p.accent } else { p.divider })
                        .bg(if on { p.selection } else { p.tile_bg })
                        .cursor_pointer()
                        .hover(|st| st.bg(p.tile_hover))
                        .child(
                            v_flex()
                                .gap_1()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(p.text)
                                        .child(crate::i18n::t(preset.label).to_string()),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(p.text_secondary)
                                        .child(crate::i18n::t(preset.blurb).to_string()),
                                ),
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.apply_quality_preset(&name, cx);
                            this.widget_send_pending = true;
                        }))
                        .into_any_element(),
                );
            }
            cards.push(Self::card(
                &p,
                Some('\u{E945}'),
                crate::i18n::t("Quality preset"),
                crate::i18n::t("Sets frame rate, render size, waiting frames and picture in one click."),
                h_flex().w_full().gap_1().children(preset_cards).into_any_element(),
            ));
        }
        let fps_cur = self
            .settings
            .max_fps
            .map(|v| v.to_string())
            .unwrap_or_else(|| "0".into());
        cards.push(Self::card(
            &p,
            Some('\u{E7F4}'),
            crate::i18n::t("Frame rate"),
            crate::i18n::t("Limits the frame rate. Uncapped follows the video."),
            Self::pref_segment(
                &p,
                "perf-fps",
                &[("0", "Uncapped"), ("15", "15"), ("24", "24"), ("30", "30"), ("60", "60"), ("120", "120")],
                &fps_cur,
                cx,
                |this, v| {
                    this.settings.max_fps = if v == "0" { None } else { v.parse().ok() };
                    this.widget_send_pending = true;
                },
            ),
        ));
        let scale_cur = self.settings.render_scale_pct.to_string();
        cards.push(Self::card(
            &p,
            Some('\u{E781}'),
            crate::i18n::t("Render size"),
            "Renders smaller than the screen to save GPU and RAM. 100% is full size.",
            Self::pref_segment(
                &p,
                "perf-scale",
                &[("50", "50%"), ("75", "75%"), ("85", "85%"), ("100", "100%")],
                &scale_cur,
                cx,
                |this, v| {
                    this.settings.render_scale_pct = v.parse().unwrap_or(100);
                    this.widget_send_pending = true;
                },
            ),
        ));
        let batt_cur = self.settings.battery_fps_cap.to_string();
        cards.push(Self::card(
            &p,
            Some('\u{E83D}'),
            crate::i18n::t("Frame rate on battery"),
            crate::i18n::t("Drops the frame rate when the laptop is unplugged or saving power."),
            Self::pref_segment(
                &p,
                "perf-battery-fps",
                &[("0", "Same"), ("15", "15"), ("24", "24"), ("30", "30")],
                &batt_cur,
                cx,
                |this, v| {
                    this.settings.battery_fps_cap = v.parse().unwrap_or(0);
                    this.widget_send_pending = true;
                },
            ),
        ));
        let adp_cur = self.settings.adaptive_mode.clone();
        cards.push(Self::card(
            &p,
            Some('\u{E950}'),
            crate::i18n::t("Quality governor"),
            crate::i18n::t("Auto lowers size and frame rate only when the GPU is loaded. Quality keeps full size. Eco favours battery."),
            Self::pref_segment(
                &p,
                "perf-adaptive",
                &[("auto", "Auto"), ("quality", "Quality"), ("eco", "Eco")],
                &adp_cur,
                cx,
                |this, v| {
                    this.settings.adaptive_mode = v.to_string();
                    this.widget_send_pending = true;
                },
            ),
        ));
        let buf_cur = self.settings.buffered_frames.to_string();
        cards.push(Self::card(
            &p,
            Some('\u{E8F1}'),
            crate::i18n::t("Waiting frames (RAM)"),
            crate::i18n::t("Decoded frames kept ready to show. More is smoother and costs more RAM; 1 can judder."),
            Self::pref_segment(
                &p,
                "perf-buffered",
                &[("1", crate::i18n::t("1 · Low")), ("2", "2"), ("3", "3"), ("4", crate::i18n::t("4 · Smooth"))],
                &buf_cur,
                cx,
                |this, v| {
                    this.settings.buffered_frames = v.parse().unwrap_or(4);
                    this.widget_send_pending = true;
                },
            ),
        ));
        cards.push(Self::card(
            &p,
            Some('\u{E895}'),
            crate::i18n::t("Preload the next wallpaper"),
            crate::i18n::t("Prepares the next wallpaper while idle, so switching is instant. Off saves RAM."),
            self.switch_control(&p, "perf-preload", self.settings.preload_neighbors, cx, |this, cx| {
                this.settings.preload_neighbors = !this.settings.preload_neighbors;
                crate::state::save_settings(&this.settings);
                this.send_engine_settings(cx);
                cx.notify();
            }),
        ));
        cards.push(Self::card(
            &p,
            Some('\u{E946}'),
            crate::i18n::t("Return memory when paused"),
            crate::i18n::t("Hands memory back as soon as the wallpaper pauses. Off resumes faster."),
            self.switch_control(&p, "perf-trim", self.settings.trim_on_pause, cx, |this, cx| {
                this.settings.trim_on_pause = !this.settings.trim_on_pause;
                crate::state::save_settings(&this.settings);
                this.send_engine_settings(cx);
                cx.notify();
            }),
        ));
        cards.push(Self::card(
            &p,
            Some('\u{E770}'),
            crate::i18n::t("Only the main display animates"),
            "Other displays get no video at all, which saves their memory. The decoder is shared either way; this skips the extra copies.",
            self.switch_control(&p, "perf-single-output", self.settings.single_output, cx, |this, cx| {
                this.settings.single_output = !this.settings.single_output;
                crate::state::save_settings(&this.settings);
                this.send_engine_settings(cx);
                // The filter applies at domain build, so replay
                // the selection to make it take effect now.
                this.replay_selected(cx);
                cx.notify();
            }),
        ));
        cards
    }

    /// When the engine stops working: fullscreen, covered windows,
    /// focus loss and battery / power saving. Preferences draws these on
    /// its Pause page; the Performance page keeps the counters.
    pub(crate) fn perf_pause_rule_cards(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = self.p;
        let fs_on = self.settings.pause_fullscreen;
        let cov_cur = self.settings.covered_mode.clone();
        let foc_cur = self.settings.focus_mode.clone();
        let pow_cur = self.settings.power_mode.clone();
        vec![
            Self::card(
                &p,
                Some('\u{E8F8}'),
                crate::i18n::t("Pause when a fullscreen app is open"),
                crate::i18n::t("The wallpaper pauses while a game or video player is fullscreen."),
                self.switch_control(&p, "perf-pause-fs", fs_on, cx, |this, cx| {
                    this.settings.pause_fullscreen = !this.settings.pause_fullscreen;
                    crate::state::save_settings(&this.settings);
                    this.send_engine_settings(cx);
                    cx.notify();
                }),
            ),
            Self::card(
                &p,
                Some('\u{E91C}'),
                crate::i18n::t("Pause when covered by windows"),
                crate::i18n::t("A window hides the wallpaper anyway, so stop decoding it."),
                Self::pref_segment(
                    &p,
                    "perf-covered",
                    &[("keep", crate::i18n::t("Keep playing")), ("pause", "Pause")],
                    &cov_cur,
                    cx,
                    |this, v| {
                        this.settings.covered_mode = v.to_string();
                        this.widget_send_pending = true;
                    },
                ),
            ),
            Self::card(
                &p,
                Some('\u{E8E7}'),
                crate::i18n::t("Pause when this monitor loses focus"),
                crate::i18n::t("Pauses the wallpaper on monitors you are not using."),
                Self::pref_segment(
                    &p,
                    "perf-focus",
                    &[("keep", "Keep"), ("pause", "Pause")],
                    &foc_cur,
                    cx,
                    |this, v| {
                        this.settings.focus_mode = v.to_string();
                        this.widget_send_pending = true;
                    },
                ),
            ),
            Self::card(
                &p,
                Some('\u{E83D}'),
                crate::i18n::t("On battery / power saving"),
                crate::i18n::t("What the engine does on battery or power saving."),
                Self::pref_segment(
                    &p,
                    "perf-power",
                    &[("normal", "Keep"), ("reduce", "Reduce"), ("pause", "Pause")],
                    &pow_cur,
                    cx,
                    |this, v| {
                        this.settings.power_mode = v.to_string();
                        this.widget_send_pending = true;
                    },
                ),
            ),
        ]
    }

    /// Live-stats body (engine state, counters, memory, adaptive,
    /// tool notes, displays) as grouped cards — used by the
    /// Performance page and the Desktop page's Live Stats tab.
    pub(crate) fn perf_stats_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.p;
        let muted = p.text_secondary;

        let (state_txt, dec_txt, fps_txt, mem_txt, up_txt, out_txt, err_txt) =
            match &self.playing {
                Some(n) => {
                    let per_sec = f64::from(self.perf_last_fps);
                    (
                        if n.state.is_empty() { crate::i18n::t("not running").into() } else { n.state.clone() },
                        format!("{}", n.decoders),
                        format!("{per_sec:.1} /s ({})", n.presents),
                        format!("{:.0} MB", n.private_mb),
                        format!("{:.0}s", n.uptime_s),
                        format!("{}", n.outputs),
                        n.error.clone(),
                    )
                }
                None => (
                    crate::i18n::t("polling…").into(),
                    "–".into(),
                    "–".into(),
                    "–".into(),
                    "–".into(),
                    "–".into(),
                    String::new(),
                ),
            };

        let mut live_rows: Vec<AnyElement> = vec![
            Self::perf_row(&p, crate::i18n::t("Engine state"), state_txt.clone()),
            Self::perf_row(&p, "Decoders", dec_txt),
            Self::perf_row(&p, "Presents", fps_txt),
            Self::perf_row(&p, crate::i18n::t("Engine memory (private)"), mem_txt),
            Self::perf_row(&p, "Outputs", out_txt),
            Self::perf_row(&p, crate::i18n::t("Engine uptime"), up_txt),
        ];
        if !err_txt.is_empty() {
            live_rows.push(
                div()
                    .w_full()
                    .h(px(26.))
                    .px_3()
                    .flex()
                    .items_center()
                    .rounded(px(6.))
                    .bg(p.selection)
                    .text_xs()
                    .text_color(p.danger)
                    .child(err_txt.clone())
                    .into_any_element(),
            );
        }

        let mut body = v_flex().w_full().gap_3();

        // ---- Live cost: the engine's CPU over the last minute + the
        // preset this PC's tier supports. The engine samples itself every
        // two seconds in every state (percent of one core), so this trace
        // is what the engine costs right now, not a guess from the window.
        {
            let raw = self.playing.as_ref().map(|n| &n.raw);
            let hist: Vec<f32> = raw
                .and_then(|r| r.get("cpu_history"))
                .and_then(|a| a.as_array())
                .map(|a| a.iter().filter_map(|v| v.as_f64()).map(|x| x as f32).collect())
                .unwrap_or_default();
            let last_pct: f32 = raw
                .and_then(|r| r.get("cpu_pct_one_core"))
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0) as f32;
            let tier = raw
                .and_then(|r| r.get("adaptive"))
                .and_then(|b| b.get("tier"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let gov_level = raw
                .and_then(|r| r.get("adaptive"))
                .and_then(|b| b.get("governor_level"))
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0) as u64;
            let rec = crate::state::quality_preset(crate::state::recommended_preset(&tier, gov_level));
            let rec_name = rec.name.to_string();
            // The engine's CPU is percent of ONE core; a PC total is cores in the machine.
            // Memory is the engine's private bytes against installed RAM.
            let cores = crate::state::pc_cores();
            let pc_cpu = last_pct / cores as f32;
            let priv_mb = self
                .playing
                .as_ref()
                .map(|n| n.private_mb as f32)
                .unwrap_or(0.0);
            let ram_gb = crate::state::pc_total_ram_bytes() as f32 / (1024.0 * 1024.0 * 1024.0);
            let cost_line = if ram_gb > 0.0 {
                crate::i18n::tf(
                    "RustyWallpaper's engine only: {core_pct}% of one core out of {cores} cores ({pc_cpu}% of this PC's CPU), and {priv_mb} MB private memory, {ram_pct}% of this PC's {ram_gb} GB RAM. The studio and other apps are not counted.",
                    &[
                        ("core_pct", format!("{last_pct:.1}")),
                        ("cores", cores.to_string()),
                        ("pc_cpu", format!("{pc_cpu:.2}")),
                        ("priv_mb", format!("{priv_mb:.0}")),
                        ("ram_pct", format!("{:.1}", priv_mb / (ram_gb * 1024.0) * 100.0)),
                        ("ram_gb", format!("{ram_gb:.1}")),
                    ],
                )
            } else {
                crate::i18n::tf(
                    "RustyWallpaper's engine only: {core_pct}% of one core out of {cores} cores ({pc_cpu}% of this PC's CPU), and {priv_mb} MB private memory. The studio and other apps are not counted.",
                    &[
                        ("core_pct", format!("{last_pct:.1}")),
                        ("cores", cores.to_string()),
                        ("pc_cpu", format!("{pc_cpu:.2}")),
                        ("priv_mb", format!("{priv_mb:.0}")),
                    ],
                )
            };
            let peak = hist.iter().cloned().fold(1.0_f32, f32::max).max(20.0);
            let bars: Vec<AnyElement> = hist
                .iter()
                .map(|v| {
                    let frac = (v / peak).clamp(0.0, 1.0);
                    div()
                        .flex_1()
                        .min_w(px(2.))
                        .h(px((frac * 34.0).max(2.0)))
                        .rounded(px(1.))
                        .bg(p.accent)
                        .into_any_element()
                })
                .collect();
            let trace: AnyElement = if bars.is_empty() {
                div()
                    .text_xs()
                    .text_color(p.text_secondary)
                    .child(crate::i18n::t("Sampling. The trace fills in over the first minute."))
                    .into_any_element()
            } else {
                h_flex().w_full().h(px(38.)).items_end().gap(px(2.)).children(bars).into_any_element()
            };
            let rec_title = if tier.is_empty() {
                crate::i18n::t("Recommended for this PC").to_string()
            } else {
                crate::i18n::tf("Recommended for this PC · {tier}", &[("tier", format!("{}", tier))])
            };
            body = body
                .child(Self::section(&p, crate::i18n::t("Live cost")))
                .child(Self::card(
                    &p,
                    Some('\u{E9D9}'),
                    &crate::i18n::tf(
                        "{pc_cpu}% of this PC's CPU · {priv_mb} MB RAM",
                        &[("pc_cpu", format!("{pc_cpu:.2}")), ("priv_mb", format!("{priv_mb:.0}"))],
                    ),
                    &cost_line,
                    v_flex()
                        .w_full()
                        .gap_2()
                        .child(trace)
                        .child(
                            h_flex()
                                .w_full()
                                .items_center()
                                .gap_2()
                                .justify_between()
                                .child(div().text_xs().text_color(p.text_secondary).child(rec_title))
                                .child(Self::card_button(
                                    &p,
                                    "perf-recommended",
                                    crate::i18n::tf(
                                        "Use {preset} · {blurb}",
                                        &[
                                            ("preset", crate::i18n::t(rec.label).to_string()),
                                            ("blurb", crate::i18n::t(rec.blurb).to_string()),
                                        ],
                                    ),
                                    cx,
                                    move |this, cx| {
                                        this.apply_quality_preset(&rec_name, cx);
                                        this.widget_send_pending = true;
                                    },
                                )),
                        )
                        .into_any_element(),
                ));
        }

        // ---- Plain-words health (condensed summary) ---------------
        // One card a normal user can read: is it playing, how smooth,
        // how heavy, are the screens up. Every number here also lives
        // in the technical details below; this card just translates.
        {
            let playing = self.playing.as_ref();
            let state_word = if err_txt.is_empty() {
                if state_txt == "video" || state_txt == "playing" || state_txt == "static-gpu" || state_txt == "web" { crate::i18n::t("Playing") }
                else if state_txt == "not running" || state_txt == crate::i18n::t("not running") { crate::i18n::t("Stopped") }
                else { crate::i18n::t("Running") }
            } else { crate::i18n::t("Attention needed") };
            let fps_now = self.perf_last_fps;
            let smooth_word = if fps_now >= 55.0 { crate::i18n::t("buttery") }
                else if fps_now >= 28.0 { crate::i18n::t("smooth") }
                else if fps_now > 0.0 { crate::i18n::t("choppy, raise the cap or waiting frames") }
                else { "–" };
            let mem_mb: f64 = playing.map(|n| n.private_mb).unwrap_or(0.0);
            let mem_word = if mem_mb > 900.0 { crate::i18n::t("heavy, try Battery Saver") }
                else if mem_mb > 450.0 { crate::i18n::t("healthy") }
                else if mem_mb > 0.0 { crate::i18n::t("light") } else { "–" };
            let disp_word = playing
                .map(|n| if n.monitors.is_empty() { crate::i18n::t("no screens").to_string() }
                    else {
                        crate::i18n::tf(
                            "{n} screen{plural}",
                            &[
                                ("n", n.monitors.len().to_string()),
                                ("plural", if n.monitors.len() == 1 { String::new() } else { "s".into() }),
                            ],
                        )
                    })
                .unwrap_or_else(|| "–".into());
            let rows = vec![
                Self::perf_row(&p, "Wallpaper", state_word.to_string()),
                Self::perf_row(&p, "Motion", format!("{fps_now:.0} fps · {smooth_word}")),
                Self::perf_row(&p, "Memory", format!("{mem_mb:.0} MB · {mem_word}")),
                Self::perf_row(&p, "Screens", disp_word),
            ];
            body = body.child(Self::perf_group(&p, crate::i18n::t("At a glance"), crate::i18n::t("The short version. Full numbers are below."), rows));
        }

        // ---- Technical details (raw groups, collapsed) --------------
        let details_btn = Self::card_button(&p, "perf-details-toggle",
            if self.perf_details_open { "Hide technical details".into() } else { "Show technical details".into() }, cx, |this, cx| {
                this.perf_details_open = !this.perf_details_open;
                cx.notify();
            });
        body = body.child(Self::perf_group(&p, crate::i18n::t("Technical details"), crate::i18n::t("Counters, handles and governor internals."), vec![details_btn]));

        if self.perf_details_open {
        body = body
            .child(Self::perf_group(&p, crate::i18n::t("Live stats"), crate::i18n::t("Engine state, decoders and presents right now."), live_rows));

        if let Some(n) = &self.playing {
            let raw = &n.raw;
            let num = |block: &str, key: &str| -> String {
                raw.get(block)
                    .and_then(|b| b.get(key))
                    .and_then(|v| v.as_f64())
                    .map(|x| format!("{x:.0}"))
                    .unwrap_or_else(|| "–".into())
            };
            let txt = |block: &str, key: &str| -> String {
                raw.get(block)
                    .and_then(|b| b.get(key))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string()
            };
            let lc = "lifetime_counters";
            let mut counter_rows: Vec<AnyElement> = Vec::new();
            for (label, key) in [
                (crate::i18n::t("Decoded samples"), "decoded_samples"),
                (crate::i18n::t("Dropped stale"), "dropped_stale"),
                (crate::i18n::t("Late frames"), "late_frames"),
                (crate::i18n::t("Decode requests"), "decode_requests"),
                ("Loops", "loops"),
            ] {
                counter_rows.push(Self::perf_row(&p, label, num(lc, key)));
            }
            body = body
                .child(Self::perf_group(&p, crate::i18n::t("Lifetime counters"), crate::i18n::t("Since the engine started."), counter_rows));

            let mut mem_rows: Vec<AnyElement> = Vec::new();
            mem_rows.push(Self::perf_row(&p, crate::i18n::t("GPU memory"), {
                let gb = raw
                    .get("memory_attribution")
                    .and_then(|b| b.get("gpu_memory"))
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0);
                if gb > 0.0 { format!("{:.1} GB", gb / 1_073_741_824.0) } else { "–".into() }
            }));
            mem_rows.push(Self::perf_row(&p, crate::i18n::t("Retained frames"), num("memory_attribution", "retained_distinct_frames")));
            mem_rows.push(Self::perf_row(&p, "Producers", num("memory_attribution", "producer_count")));
            mem_rows.push(Self::perf_row(&p, crate::i18n::t("Adapter domains"), num("memory_attribution", "adapter_domain_count")));
            mem_rows.push(Self::perf_row(&p, crate::i18n::t("Swapchain est."), {
                let mb = raw
                    .get("memory_attribution")
                    .and_then(|b| b.get("swapchain_estimate_bytes"))
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0);
                if mb > 0.0 { format!("{:.1} MB", mb / 1_048_576.0) } else { "–".into() }
            }));
            mem_rows.push(Self::perf_row(&p, "Handles", top_num(raw, "handle_count")));
            mem_rows.push(Self::perf_row(&p, "GDI objects", top_num(raw, "gdi_objects")));
            mem_rows.push(Self::perf_row(&p, "USER objects", top_num(raw, "user_objects")));
            mem_rows.push(Self::perf_row(&p, crate::i18n::t("QoS transitions"), top_num(raw, "qos_transitions")));
            mem_rows.push(Self::perf_row(&p, "Hibernated", {
                let h = raw.get("hibernated").and_then(|v| v.as_bool()).unwrap_or(false);
                let c = raw.get("hibernated_count").and_then(|v| v.as_u64()).unwrap_or(0);
                if h { crate::i18n::tf("yes ({c})", &[("c", format!("{}", c))]) } else { format!("no ({c})") }
            }));
            mem_rows.push(Self::perf_row(&p, crate::i18n::t("Notifications sent"), top_num(raw, "notifications_sent")));
            body = body
                .child(Self::perf_group(&p, crate::i18n::t("Memory & handles"), crate::i18n::t("Private commit, GPU and object counts."), mem_rows));

            let mut gov_rows: Vec<AnyElement> = Vec::new();
            let tier = txt("adaptive", "tier");
            if !tier.is_empty() {
                gov_rows.push(Self::perf_row(&p, "Tier", tier));
            }
            gov_rows.push(Self::perf_row(&p, crate::i18n::t("Governor level"), num("adaptive", "governor_level")));
            let cpu_pct: f32 = raw.get("adaptive").and_then(|b| b.get("last_cpu_pct")).and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
            let scale_pct: f32 = raw.get("adaptive").and_then(|b| b.get("render_scale_pct")).and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
            gov_rows.push(
                v_flex().w_full().gap(px(2.)).px_1()
                    .child(div().text_sm().text_color(p.text_secondary).child(crate::i18n::t("CPU load")))
                    .child(Self::perf_bar(&p, cpu_pct / 100.0))
                    .child(div().text_xs().text_color(p.text).child(format!("{cpu_pct:.0}%")))
                    .into_any_element(),
            );
            gov_rows.push(
                v_flex().w_full().gap(px(2.)).px_1()
                    .child(div().text_sm().text_color(p.text_secondary).child(crate::i18n::t("Render scale")))
                    .child(Self::perf_bar(&p, scale_pct / 100.0))
                    .child(div().text_xs().text_color(p.text).child(crate::i18n::tf("{pct}% of full size", &[("pct", format!("{scale_pct:.0}"))])))
                    .into_any_element(),
            );
            gov_rows.push(Self::perf_row(&p, crate::i18n::t("Adaptive FPS cap"), num("adaptive", "adaptive_fps_cap")));
            body = body
                .child(Self::perf_group(&p, crate::i18n::t("Adaptive governor"), crate::i18n::t("Quality governor tier and caps."), gov_rows));

            let mut tool_rows: Vec<AnyElement> = Vec::new();
            if !n.taskbar_note.is_empty() {
                tool_rows.push(Self::perf_row(&p, "Taskbar", n.taskbar_note.clone()));
            }
            if !n.hud_note.is_empty() {
                tool_rows.push(Self::perf_row(&p, "HUD", n.hud_note.clone()));
            }
            if !n.start_menu_note.is_empty() {
                tool_rows.push(Self::perf_row(&p, crate::i18n::t("Start menu"), n.start_menu_note.clone()));
            }
            if !n.widgets_note.is_empty() {
                tool_rows.push(Self::perf_row(&p, crate::i18n::t("Widgets"), n.widgets_note.clone()));
            }
            if !tool_rows.is_empty() {
                body = body
                    .child(Self::perf_group(&p, crate::i18n::t("Desktop tools"), "", tool_rows));
            }
        }

        // Displays summary: one row per engine output. A held output
        // names its pause reason here instead of reading as a global
        // freeze; empty = presenting.
        let mut display_rows: Vec<AnyElement> = Vec::new();
        match &self.playing {
            Some(n) if !n.monitors.is_empty() => {
                for (i, (name, w, h, primary, _left, _top)) in n.monitors.iter().enumerate() {
                    let short: String = name.chars().take(28).collect();
                    display_rows.push(
                        h_flex()
                            .w_full()
                            .h(px(26.))
                            .px_3()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_sm()
                                    .truncate()
                                    .child(crate::i18n::tf(
                                        "{n} {w}×{h} · {name}",
                                        &[
                                            ("n", (i + 1).to_string()),
                                            ("w", w.to_string()),
                                            ("h", h.to_string()),
                                            ("name", short),
                                        ],
                                    )),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(if *primary { p.accent } else { muted })
                                    .child(if *primary { crate::i18n::t("Primary") } else { "" }),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.danger)
                                    .child(
                                        n.pause_reasons.get(name).map(|r| crate::i18n::t(r).to_string()).unwrap_or_default(),
                                    ),
                            )
                            .into_any_element(),
                    );
                }
            }
            _ => display_rows.push(
                div()
                    .w_full()
                    .h(px(26.))
                    .px_3()
                    .flex()
                    .items_center()
                    .text_sm()
                    .text_color(muted)
                    .child(crate::i18n::t("Engine not running. Displays appear here once it starts."))
                    .into_any_element(),
            ),
        }
        body = body
            .child(Self::perf_group(&p, crate::i18n::t("Displays"), crate::i18n::t("One row per engine output."), display_rows));
        } // perf_details_open

        body.into_any_element()
    }
    /// Standalone Performance page: scroll pane (view-owned handle +
    /// sibling scrollbar, the scroll contract) holding the big-number
    /// tiles over the shared stats body. The Playback group and the
    /// autostart card inside the body write settings live.
    pub(crate) fn render_performance_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.p;
        // Hero strip: the four glance numbers, big and quiet. State gets
        // a live dot (accent when playing, danger on error, secondary
        // otherwise) so the page reads at a glance instead of a wall of
        // identical rows. Tiles are short (76px) and sit inside ONE
        // bordered shell with dividers — not four floating boxes.
        let (state_txt, fps_txt, mem_txt, dec_txt, up_txt, err_txt) = match &self.playing {
            Some(n) => {
                let per_sec = f64::from(self.perf_last_fps);
                (
                    if n.state.is_empty() { crate::i18n::t("not running").to_string() } else { n.state.clone() },
                    format!("{per_sec:.1}"),
                    format!("{:.0}", n.private_mb),
                    format!("{}", n.decoders),
                    format!("{:.0}s", n.uptime_s),
                    n.error.clone(),
                )
            }
            None => (crate::i18n::t("polling…").into(), "–".into(), "–".into(), "–".into(), "–".into(), String::new()),
        };
        let state_dot = if !err_txt.is_empty() {
            p.danger
        } else if state_txt == "video" || state_txt == "playing" || state_txt == "static-gpu" || state_txt == "web" {
            p.accent
        } else {
            p.text_secondary
        };
        let hero = |label: &str, value: String, unit: &str, dot: Option<Hsla>| -> AnyElement {
            let mut col = v_flex().gap(px(1.)).child(
                div()
                    .text_xs()
                    .text_color(p.text_secondary)
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(label.to_string()),
            );
            let mut row = h_flex().items_center().gap_1p5();
            row = row.child(
                div()
                    .text_xl()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .truncate()
                    .child(value),
            );
            if !unit.is_empty() {
                row = row.child(div().text_sm().text_color(p.text_secondary).child(unit.to_string()));
            }
            if let Some(c) = dot {
                row = row.child(div().size(px(8.)).rounded_full().bg(c).flex_none());
            }
            col = col.child(row);
            div().flex_1().min_w(px(120.)).px_3().py_2().child(col).into_any_element()
        };
        let hero_strip = div()
            .w_full()
            .h(px(76.))
            .rounded(px(8.))
            .border_1()
            .border_color(p.border)
            .bg(p.hover)
            .flex()
            .items_stretch()
            .child(hero(crate::i18n::t("Engine state"), state_txt.clone(), "", Some(state_dot)))
            .child(div().w(px(1.)).my(px(10.)).bg(p.border).flex_none())
            .child(hero("Presents", fps_txt, "/s", None))
            .child(div().w(px(1.)).my(px(10.)).bg(p.border).flex_none())
            .child(hero(crate::i18n::t("Engine memory"), mem_txt, "MB", None))
            .child(div().w(px(1.)).my(px(10.)).bg(p.border).flex_none())
            .child(hero("Decoders", dec_txt, "", None))
            .child(div().w(px(1.)).my(px(10.)).bg(p.border).flex_none())
            .child(hero("Uptime", up_txt, "", None))
            .into_any_element();
        // Scroll contract (the Preferences shape, verbatim lesson):
        // outer v_flex size_full -> inner relative flex_1 min_h_0 ->
        // scroll div flex_1 min_h_0 overflow_y_scroll. The old shape
        // (relative flex_1 wrapper + size_full scroll child, and NO
        // h_full/min_h_0 on the wrapper) left the scroll viewport
        // unbounded, so wheel input had nowhere to land and the page
        // sat frozen at the top (Noah: "I still cannot scroll").
        v_flex()
            .size_full()
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .id("performance-body")
                            .flex_1()
                            .min_h_0()
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.performance_scroll)
                            .px_5()
                            .py_4()
                            .child(
                                v_flex()
                                    .w_full()
                                    .max_w(px(1020.))
                                    .mx_auto()
                                    .gap_3()
                                    .child(
                                        v_flex()
                                            .gap_0()
                                            .child(
                                                div()
                                                    .text_lg()
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(p.text)
                                                    .child(crate::i18n::t("Performance")),
                                            )
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .text_color(p.text_secondary)
                                                    .child(crate::i18n::t("What the engine is doing now, and what it costs.")),
                                            ),
                                    )
                                    .child(hero_strip)
                                    .child(self.perf_trend(&p))
                                    .child(self.perf_stats_body(cx)),
                            ),
                    )
                    .child(
                        Scrollbar::vertical(&self.performance_scroll)
                            .id("performance-scrollbar")
                            .mode(ScrollbarMode::Scrolling),
                    ),
            )
            .into_any_element()
    }
}
