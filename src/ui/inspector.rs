//! Inspector pane: the Fluent SettingsCard stack (Playback/Adjust).
//! Per-wallpaper look only (fit, speed, colour); display targeting
//! and layout live on the Displays page, links on Preferences.
//! Extracted from studio.rs during the foundation split — methods
//! stay on `Studio`; only the file moved.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::slider::SliderValue;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::time::Duration;

use crate::fit::Fit;
use crate::layout;
use crate::motion;
use crate::palette::Palette;
use crate::Studio;

impl Studio {
fn settings_card(p: &Palette, title: &str, desc: &str, control: AnyElement) -> AnyElement {
    // Entrance (rustyfiles settings-card choreography): 160 ms fade + rise
    // on mount, keyed by title so re-renders don't replay it. GPUI renders
    // the end state when reduce-motion is set (our AnimPref gate), so this
    // is unconditional here.
    let card = v_flex()
        .relative()
        .w_full()
        .px_4()
        .pt_3()
        .pb_3()
        .gap_2()
        .rounded(px(8.))
        .bg(p.tile_bg)
        .border_1()
        .border_color(p.border)
        .hover(|s| s.bg(p.tile_hover))
        .when(p.liquid, |d| {
            // Glass chrome: depth shadow + a specular wash falling from the
            // top edge (Whatnot/RF glass look: light catches the upper
            // surface). Over Mica the flat card is right.
            d.shadow_lg()
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .h(px(28.))
                        .rounded_t(px(8.))
                        .bg(linear_gradient(
                            180.,
                            linear_color_stop(Hsla { a: 0.07, ..p.text }, 0.),
                            linear_color_stop(Hsla { a: 0.0, ..p.text }, 1.),
                        )),
                )
        })
        .child(
            // edge light: rustyfiles cards catch light on their top edge;
            // a 1 px inset strip at low alpha reads as that bevel without
            // a second material pass.
            div()
                .absolute()
                .top(px(1.))
                .left(px(8.))
                .right(px(8.))
                .h(px(1.))
                .rounded_full()
                .bg(Hsla { a: 0.10, ..p.text }),
        )
        .child(
            v_flex()
                .w_full()
                .gap_0p5()
                .text_sm()
                .text_color(p.text)
                .child(crate::i18n::t(title).to_string())
                .child(
                    div()
                        .text_xs()
                        .text_color(p.text_secondary)
                        .child(crate::i18n::t(desc).to_string()),
                ),
        )
        .child(h_flex().w_full().justify_end().child(control));
    div()
        .child(card)
        .with_animation(
            ("card-in", Self::title_hash(title)),
            Animation::new(Duration::from_millis(160)).with_easing(motion::ease_out_quint()),
            |el, t| el.opacity(t).mt(px(6.0 * (1.0 - t))),
        )
        .into_any_element()
}

    /// Stable small hash of a card title, for animation element ids.
    fn title_hash(title: &str) -> usize {
        title.bytes().fold(0usize, |h, b| h.wrapping_mul(31).wrapping_add(b as usize))
    }

/// Section heading inside the inspector body (small, semibold, above its cards).
fn settings_section(p: &Palette, title: &str) -> AnyElement {
    div()
        .pt_5()
        .pb_1()
        .text_sm()
        .text_color(p.text)
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .child(crate::i18n::t(title).to_string())
        .into_any_element()
}

/// One segment of a segmented control (no colour from the kit's Button):
/// chosen = raised card fill (rustyfiles' `prompt::segmented`), idle =
/// quiet with a hover wash.
fn segment(p: &Palette, id: impl Into<ElementId>, label: &str, on: bool, cx: &mut Context<Self>, pick: impl Fn(&mut Self, &mut Context<Self>) + 'static) -> AnyElement {
    let mut seg = div()
        .id(id)
        .flex_1()
        .h(px(28.))
        .rounded(px(4.))
        .border_1()
        .border_color(hsla(0., 0., 0., 0.))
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
    let out = seg.child(crate::i18n::t(label).to_string())
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| pick(this, cx)));
    if on {
        out.with_animation(
            format!("seg-in-{}", label),
            Animation::new(Duration::from_millis(motion::GLIDE_MS))
                .with_easing(motion::ease_out_quint()),
            |el, t| el.opacity(0.35 + 0.65 * t),
        )
        .into_any_element()
    } else {
        out.into_any_element()
    }
}

/// Fit as four icon segments: the picture frame (outer box) with the
/// wallpaper's shape inside it (inner box) — fill = image overflows the
/// frame, fit = fully inside, stretch = fills exactly, center = centred
/// native size. Drawn divs, not glyphs: no font icon says "fill" clearly.
fn fit_segment(p: &Palette, kind: Fit, on: bool, label: &str, cx: &mut Context<Self>) -> AnyElement {
    let inner = if on { p.accent_text } else { p.accent };
    let inner = match kind {
        // frame 14x9; fill image 16x11 (overflows), fit 10x6, stretch 14x9 exact, center 9x6
        Fit::Fill => div().w(px(16.)).h(px(11.)).rounded(px(1.)).bg(inner),
        Fit::Fit => div().w(px(10.)).h(px(6.)).rounded(px(1.)).bg(inner),
        Fit::Stretch => div().w(px(14.)).h(px(9.)).rounded(px(1.)).bg(inner),
        Fit::Center => div().w(px(9.)).h(px(6.)).rounded(px(1.)).bg(inner),
    };
    div()
        .id(ElementId::Name(format!("fitseg-{label}").into()))
        .flex_1()
        .h(px(28.))
        .rounded(px(4.))
        .border_1()
        .border_color(hsla(0., 0., 0., 0.))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_0p5()
        .cursor_pointer()
        .when(on, |d| d.bg(p.accent).shadow_sm())
        .when(!on, |d| d.hover(|s| s.bg(p.hover)))
        .child(
            div()
                .w(px(14.))
                .h(px(9.))
                .border_1()
                .border_color(if on { p.accent_text } else { p.text_tertiary })
                .flex()
                .items_center()
                .justify_center()
                .overflow_hidden()
                .child(inner),
        )
        .child(
            div()
                .text_xs()
                .text_color(if on { p.accent_text } else { p.text_secondary })
                .child(crate::i18n::t(label).to_string()),
        )
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
            this.fit = kind;
            cx.notify();
        }))
        .into_any_element()
}

/// The inspector's Playback / Adjust tabs as Fluent SettingsCards.
pub(crate) fn inspector_cards(&self, p: &Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
    let mut out: Vec<AnyElement> = Vec::new();
    if self.inspector_tab == layout::INSPECTOR_TAB_PLAYBACK {
        // ---- Display ----
        // Target / Monitor mode used to live here as drawer popups.
        // They duplicated the Displays page (two homes for one
        // decision); the inspector now keeps only what describes
        // this wallpaper: fit, speed, colour.
        // Web and scene wallpapers fill their surface; the engine ignores
        // fit for them, so the control would lie — hide it.
        let sel_is_web = self
            .selected
            .and_then(|i| self.videos.get(i))
            .map(|v| matches!(crate::state::media_kind(v), "web" | "scene"))
            .unwrap_or(false);
        if !sel_is_web {
            out.push(Self::settings_card(
                p,
                "Fit",
                "",
                h_flex()
                    .w_full()
                    .p(px(2.))
                    .gap(px(2.))
                    .rounded(px(6.))
                    .bg(p.content_bg)
                    .border_1()
                    .border_color(p.border)
                    .children([
                        Self::fit_segment(p, Fit::Fill, self.fit == Fit::Fill, "Fill", cx),
                        Self::fit_segment(p, Fit::Fit, self.fit == Fit::Fit, "Fit", cx),
                        Self::fit_segment(
                            p,
                            Fit::Stretch,
                            self.fit == Fit::Stretch,
                            "Stretch",
                            cx,
                        ),
                        Self::fit_segment(p, Fit::Center, self.fit == Fit::Center, "Center", cx),
                    ])
                    .into_any_element(),
            ));
        }
        // ---- Web and scene user properties ----
        if let Some(dir) = self
            .selected
            .and_then(|i| self.videos.get(i))
            .cloned()
            .filter(|v| matches!(crate::state::media_kind(v), "web" | "scene") && v.is_dir())
        {
            let defs = crate::state::web_property_defs(&dir);
            if !defs.is_empty() {
                let key = std::fs::canonicalize(&dir)
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_else(|_| dir.to_string_lossy().into_owned());
                let overrides = self.web_props.get(&key).cloned().unwrap_or_default();
                let mut rows: Vec<AnyElement> = Vec::new();
                if let Some(editing) = self.web_prop_editing.clone() {
                    let label = defs
                        .iter()
                        .find(|(n, _)| *n == editing)
                        .and_then(|(_, d)| d.get("text").and_then(|t| t.as_str()))
                        .unwrap_or(&editing)
                        .to_string();
                    rows.push(
                        v_flex()
                            .w_full()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.text_secondary)
                                    .child(label.to_string()),
                            )
                            .child(self.pref_field(
                                p,
                                "web-prop-field",
                                self.web_prop_state.clone(),
                            ))
                            .into_any_element(),
                    );
                }
                for (name, def) in &defs {
                    let label = def
                        .get("text")
                        .and_then(|t| t.as_str())
                        .unwrap_or(name)
                        .to_string();
                    let kind = def
                        .get("type")
                        .and_then(|t| t.as_str())
                        .unwrap_or("")
                        .to_string();
                    let cur = overrides
                        .get(name)
                        .or_else(|| def.get("value"))
                        .cloned()
                        .unwrap_or(serde_json::Value::Null);
                    if kind == "bool" {
                        let on = cur.as_bool().unwrap_or(false);
                        let key_c = key.clone();
                        let name_c = name.clone();
                        let dir_c = dir.clone();
                        rows.push(
                            h_flex()
                                .w_full()
                                .gap_2()
                                .items_center()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_sm()
                                        .text_color(p.text)
                                        .child(label),
                                )
                                .child(
                                    self.switch_control(
                                        p,
                                        ElementId::Name(format!("webprop-bool-{name}").into()),
                                        on,
                                        cx,
                                        move |this, cx| {
                                            this.web_props
                                                .entry(key_c.clone())
                                                .or_default()
                                                .insert(
                                                    name_c.clone(),
                                                    serde_json::Value::Bool(!on),
                                                );
                                            crate::state::save_web_props(&this.web_props);
                                            this.send_web_props(&dir_c, cx);
                                            cx.notify();
                                        },
                                    )
                                    .into_any_element(),
                                )
                                .into_any_element(),
                        );
                    } else if kind == "combo" {
                        let opts: Vec<(String, String)> = def
                            .get("options")
                            .and_then(|o| o.as_array())
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|o| {
                                        let v = o.get("value")?.as_str()?.to_string();
                                        let l = o
                                            .get("label")
                                            .and_then(|l| l.as_str())
                                            .unwrap_or(&v)
                                            .to_string();
                                        Some((v, l))
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        if opts.is_empty() {
                            continue;
                        }
                        let cur_str = cur.as_str().map(|s| s.to_string()).unwrap_or_default();
                        let refs: Vec<(&str, &str)> =
                            opts.iter().map(|(v, l)| (v.as_str(), l.as_str())).collect();
                        let key_c = key.clone();
                        let name_c = name.clone();
                        let dir_c = dir.clone();
                        let seg = Self::pref_segment(
                            p,
                            &format!("webprop-combo-{name}"),
                            &refs,
                            &cur_str,
                            cx,
                            move |this, v| {
                                this.web_props.entry(key_c.clone()).or_default().insert(
                                    name_c.clone(),
                                    serde_json::Value::String(v.to_string()),
                                );
                                crate::state::save_web_props(&this.web_props);
                                this.web_prop_send = Some(dir_c.clone());
                            },
                        );
                        rows.push(
                            v_flex()
                                .w_full()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(p.text_secondary)
                                        .child(label),
                                )
                                .child(seg)
                                .into_any_element(),
                        );
                    } else {
                        let value_txt = match &cur {
                            serde_json::Value::String(s) => s.clone(),
                            other => other.to_string(),
                        };
                        let editing_this = self.web_prop_editing.as_deref() == Some(name.as_str());
                        let name_c = name.clone();
                        let value_init = value_txt.clone();
                        rows.push(
                            h_flex()
                                .id(format!("webprop-{name}"))
                                .w_full()
                                .gap_2()
                                .items_center()
                                .px(px(2.))
                                .py(px(1.))
                                .rounded(px(5.))
                                .cursor_pointer()
                                .when(editing_this, |d| d.bg(p.content_bg))
                                .hover(|s| s.bg(p.hover))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_sm()
                                        .text_color(p.text)
                                        .child(label),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(p.text_secondary)
                                        .child(value_txt),
                                )
                                .on_click(cx.listener(
                                    move |this, _: &ClickEvent, window, cx| {
                                        this.web_prop_editing = Some(name_c.clone());
                                        let v = value_init.clone();
                                        this.web_prop_state
                                            .update(cx, |st, cx| st.set_value(&v, window, cx));
                                        cx.notify();
                                    },
                                ))
                                .into_any_element(),
                        );
                    }
                }
                out.push(Self::settings_card(
                    p,
                    "Properties",
                    crate::i18n::t("Wallpaper Engine user properties for this web wallpaper. Changes are sent to the running wallpaper."),
                    v_flex().w_full().gap_2().children(rows).into_any_element(),
                ));
            }
        }
        // ---- Motion ----
        out.push(Self::settings_section(p, "Motion"));
        out.push(Self::settings_card(
            p,
            crate::i18n::t("Playback speed"),
            "",
            h_flex()
                .w_full()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .w(px(40.))
                        .flex_none()
                        .text_xs()
                        .text_color(p.text_secondary)
                        .child(format!("{:.2}×", self.settings.speed)),
                )
                .child(div().flex_1().min_w_0().child(self.slider_for(0, self.speed_slider.clone(), &p, cx)))
                .child(
                    div()
                        .id("speed-reset")
                        .w(px(28.))
                        .h(px(28.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(p.border)
                        .bg(p.tile_bg)
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_xs()
                        .text_color(p.text_secondary)
                        .hover(|s| s.bg(p.tile_hover))
                        .child("1×")
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.settings.speed = 1.0;
                            this.speed_slider.update(cx, |st, cx| {
                                st.set_value(SliderValue::Single(1.0), window, cx)
                            });
                            cx.notify();
                        })),
                )
                .into_any_element(),
        ));
    } else {
        // ---- Adjust ----
        out.push(Self::settings_section(p, "Color"));
        let names = ["Brightness", "Contrast", "Saturation", "Hue", "Sharpness"];
        for i in 0..5usize {
            let v = self.settings.visual[i];
            out.push(Self::settings_card(
                p,
                names[i],
                "",
                h_flex()
                    .w_full()
                    .items_center()
                    .gap_2()
                    .child(self.slider_for(1 + i, self.visual_sliders[i].clone(), &p, cx))
                    .child(
                        div()
                            .w(px(36.))
                            .flex_none()
                            .text_xs()
                            .text_color(p.text_secondary)
                            .child(format!("{v:.0}")),
                    )
                    .into_any_element(),
            ));
        }
        out.push(
            div()
                .pt_2()
                .child(
                    Button::new("adjust-reset")
                        .label(crate::i18n::t("Reset adjustment"))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.settings.visual = [0.0; 5];
                            for (i, st) in this.visual_sliders.iter().enumerate() {
                                let _ = i;
                                st.update(cx, |st, cx| {
                                    st.set_value(SliderValue::Single(0.0), window, cx)
                                });
                            }
                            cx.notify();
                        })),
                )
                .into_any_element(),
        );
    }
    out
}
}
