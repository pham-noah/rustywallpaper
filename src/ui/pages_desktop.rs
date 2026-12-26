//! Desktop page (Performance nav entry): Taskbar | Live Stats (HUD) |
//! Start Menu tabs. Flow layout; every control edits the in-memory engine
//! cfg and sends the whole document (`send_tool_config`), sliders on Release.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::scroll::{Scrollbar, ScrollbarMode};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::layout;
use crate::palette::Palette;
use crate::Studio;

impl Studio {
    /// Unbiased (Mica) delegate; see the doc on the `wgt_` helper.
    pub(crate) fn desk_heading(p: &Palette, text: &str) -> AnyElement {
        Self::pref_heading(p, text)
    }

    /// Unbiased (Mica) delegate; see the doc on the `wgt_` helper.
    pub(crate) fn desk_caption(p: &Palette, text: &str) -> AnyElement {
        Self::pref_caption(p, text)
    }

    /// Unbiased (Mica) delegate; see the doc on the `wgt_` helper.
    pub(crate) fn desk_button(
        p: &Palette,
        id: impl Into<ElementId>,
        label: String,
        on: bool,
        cx: &mut Context<Self>,
        pick: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        Self::pref_button(p, id, label, on, cx, pick)
    }

    /// One labelled slider row: caption + value, slider beneath.
    pub(crate) fn desk_slider_row(
        p: &Palette,
        caption: &str,
        value: String,
        slider: AnyElement,
    ) -> AnyElement {
        v_flex()
            .w_full()
            .gap_1()
            .child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_secondary)
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(crate::i18n::t(caption).to_string()),
                    )
                    .child(div().text_xs().text_color(p.text_secondary).child(value)),
            )
            .child(slider)
            .into_any_element()
    }

    /// Taskbar tab body (center pane content).
    fn desk_taskbar_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.p;
        let Some(cfg) = self.taskbar_cfg.clone() else {
            return div().child(crate::i18n::t("Taskbar settings unavailable")).into_any_element();
        };
        let mut kids: Vec<AnyElement> = Vec::new();
        kids.push(Self::desk_heading(&p, "Taskbar"));
        kids.push(
            self.switch_button(
                &p,
                "desk-tb-enable",
                crate::i18n::t("Taskbar styling"),
                cfg.enabled,
                cx,
                |this, cx| {
                    if let Some(c) = this.taskbar_cfg.as_mut() { c.enabled = !c.enabled; }
                    this.send_tool_config("taskbar-config", cx);
                    cx.notify();
                },
            ),
        );
        if let Some(note) = self.playing.as_ref().map(|n| n.taskbar_note.clone()) {
            if !note.is_empty() {
                kids.push(div().text_xs().text_color(p.text_secondary).child(note).into_any_element());
            }
        }
        kids.push(Self::desk_caption(&p, "STYLE"));
        let mut style_row: Vec<AnyElement> = Vec::new();
        for (id, label) in litewall_core::taskbar::UI_TASKBAR_STYLES {
            let id = id.to_string();
            let label = label.to_string();
            let on = cfg.style == id;
            style_row.push(
                div()
                    .id(format!("{}-{}", "desk-tb-style", id))
                    .flex_1()
                    .h(px(28.))
                    .px_2()
                    .rounded(px(4.))
                    .border_1()
                    .border_color(hsla(0., 0., 0., 0.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_sm()
                    .cursor_pointer()
                    .focus_visible(|sf| sf.border_color(Hsla { a: 0.85, ..p.accent }))
                    .when(on, |d| d.bg(p.accent).shadow_sm().font_weight(gpui::FontWeight::MEDIUM).text_color(p.accent_text))
                    .when(!on, |d| d.text_color(p.text_secondary).hover(|s| s.bg(p.hover)).active(|s| s.bg(p.pressed)))
                    .child(label)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if let Some(c) = this.taskbar_cfg.as_mut() { c.style = id.clone(); }
                        this.send_tool_config("taskbar-config", cx);
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        kids.push(h_flex().w_full().p(px(2.)).gap(px(2.)).rounded(px(6.)).bg(p.content_bg).border_1().border_color(p.border).children(style_row).into_any_element());
        kids.push(Self::desk_slider_row(
            &p,
            crate::i18n::t("TINT OPACITY"),
            format!("{}%", cfg.opacity),
            self.slider_for(7, self.tb_opacity_slider.clone(), &p, cx),
        ));
        kids.push(Self::desk_slider_row(
            &p,
            "CORNER RADIUS",
            format!("{}px", cfg.corner_radius),
            self.slider_for(8, self.tb_radius_slider.clone(), &p, cx),
        ));
        kids.push(Self::desk_caption(&p, "BEHAVIOR"));
        for (id_name, label, on, apply) in [
            ("desk-tb-hide-border", crate::i18n::t("Hide border"), cfg.hide_border, 0usize),
            ("desk-tb-floating", crate::i18n::t("Floating bar"), cfg.floating, 1usize),
            ("desk-tb-all-monitors", crate::i18n::t("All monitors"), cfg.all_monitors, 2usize),
            ("desk-tb-xaml", crate::i18n::t("Windows 11 XAML tap"), cfg.win11_xaml_tap, 3usize),
        ] {
            kids.push(self.switch_button(
                &p,
                id_name,
                &label,
                on,
                cx,
                move |this, cx| {
                    if let Some(c) = this.taskbar_cfg.as_mut() {
                        match apply {
                            0 => c.hide_border = !c.hide_border,
                            1 => c.floating = !c.floating,
                            2 => c.all_monitors = !c.all_monitors,
                            _ => c.win11_xaml_tap = !c.win11_xaml_tap,
                        }
                    }
                    this.send_tool_config("taskbar-config", cx);
                    cx.notify();
                },
            ));
        }
        kids.push(Self::desk_caption(&p, crate::i18n::t("MAXIMIZED WINDOWS")));
        let mut max_row: Vec<AnyElement> = Vec::new();
        for (id, label) in [("same", "Same"), ("normal", "Normal"), ("acrylic", "Acrylic"), ("blur", "Blur"), ("opaque", "Opaque"), ("clear", "Clear")] {
            let id_s = id.to_string();
            let on = cfg.maximized_style == id_s;
            max_row.push(
                div()
                    .id(format!("{}-{}", "desk-tb-max", id_s))
                    .flex_1()
                    .h(px(28.))
                    .px_2()
                    .rounded(px(4.))
                    .border_1()
                    .border_color(hsla(0., 0., 0., 0.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_sm()
                    .cursor_pointer()
                    .focus_visible(|sf| sf.border_color(Hsla { a: 0.85, ..p.accent }))
                    .when(on, |d| d.bg(p.accent).shadow_sm().font_weight(gpui::FontWeight::MEDIUM).text_color(p.accent_text))
                    .when(!on, |d| d.text_color(p.text_secondary).hover(|s| s.bg(p.hover)).active(|s| s.bg(p.pressed)))
                    .child(label)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if let Some(c) = this.taskbar_cfg.as_mut() { c.maximized_style = id_s.clone(); }
                        this.send_tool_config("taskbar-config", cx);
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        kids.push(h_flex().w_full().p(px(2.)).gap(px(2.)).rounded(px(6.)).bg(p.content_bg).border_1().border_color(p.border).children(max_row).into_any_element());
        kids.push(
            Button::new("desk-tb-restore")
                .label(crate::i18n::t("Restore Windows taskbar"))
                .w_full()
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.send_tool_config("taskbar-restore", cx);
                    if let Some(c) = this.taskbar_cfg.as_mut() { c.enabled = false; }
                    cx.notify();
                }))
                .into_any_element(),
        );
        v_flex().w_full().gap_2().children(kids).into_any_element()
    }

    /// Live Stats (HUD) tab body.
    fn desk_hud_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.p;
        let Some(cfg) = self.hud_cfg.clone() else {
            return div().child(crate::i18n::t("HUD settings unavailable")).into_any_element();
        };
        let mut kids: Vec<AnyElement> = Vec::new();
        kids.push(Self::desk_heading(&p, crate::i18n::t("Live Stats (taskbar HUD)")));
        kids.push(
            self.switch_button(
                &p,
                "desk-hud-enable",
                crate::i18n::t("Taskbar stats"),
                cfg.enabled,
                cx,
                |this, cx| {
                    if let Some(c) = this.hud_cfg.as_mut() { c.enabled = !c.enabled; }
                    this.send_tool_config("taskbar-hud-config", cx);
                    cx.notify();
                },
            ),
        );
        if let Some(note) = self.playing.as_ref().map(|n| n.hud_note.clone()) {
            if !note.is_empty() {
                kids.push(div().text_xs().text_color(p.text_secondary).child(note).into_any_element());
            }
        }
        kids.push(Self::desk_caption(&p, "METRICS"));
        for (id_name, label, on, which) in [
            ("desk-hud-cpu", "CPU", cfg.show_cpu, 0usize),
            ("desk-hud-ram", "RAM", cfg.show_ram, 1usize),
            ("desk-hud-gpu", "GPU", cfg.show_gpu, 2usize),
            ("desk-hud-net", "Network", cfg.show_net, 3usize),
            ("desk-hud-ssd", "Drive", cfg.show_ssd, 4usize),
        ] {
            kids.push(self.switch_button(
                &p,
                id_name,
                &label,
                on,
                cx,
                move |this, cx| {
                    if let Some(c) = this.hud_cfg.as_mut() {
                        match which {
                            0 => c.show_cpu = !c.show_cpu,
                            1 => c.show_ram = !c.show_ram,
                            2 => c.show_gpu = !c.show_gpu,
                            3 => c.show_net = !c.show_net,
                            _ => c.show_ssd = !c.show_ssd,
                        }
                    }
                    this.send_tool_config("taskbar-hud-config", cx);
                    cx.notify();
                },
            ));
        }
        kids.push(Self::desk_caption(&p, "UNITS"));
        for (id_name, label, cur, which) in [
            ("desk-hud-cpu-unit", crate::i18n::t("CPU unit"), cfg.cpu_unit.clone(), 0usize),
            ("desk-hud-ram-unit", crate::i18n::t("RAM unit"), cfg.ram_unit.clone(), 1usize),
            ("desk-hud-gpu-unit", crate::i18n::t("GPU unit"), cfg.gpu_unit.clone(), 2usize),
            ("desk-hud-net-unit", crate::i18n::t("Network unit"), cfg.net_unit.clone(), 3usize),
            ("desk-hud-ssd-unit", crate::i18n::t("Drive unit"), cfg.ssd_unit.clone(), 4usize),
        ] {
            let units: &[(&str, &str)] = match which {
                0 => litewall_core::taskbar_hud::CPU_UNITS,
                1 => litewall_core::taskbar_hud::RAM_UNITS,
                2 => litewall_core::taskbar_hud::GPU_UNITS,
                3 => litewall_core::taskbar_hud::NET_UNITS,
                _ => litewall_core::taskbar_hud::SSD_UNITS,
            };
            let label_txt = units
                .iter()
                .find(|(id, _)| *id == cur.as_str())
                .map(|(_, l)| l.to_string())
                .unwrap_or_else(|| cur.clone());
            let mut row: Vec<AnyElement> = Vec::new();
            for (uid, ulabel) in units {
                let uid = uid.to_string();
                row.push(
                    div()
                        .id(format!("{}-{}", id_name, uid))
                        .flex_1()
                        .h(px(26.))
                        .px_2()
                        .rounded(px(6.))
                        .border_1()
                        .border_color(p.divider)
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_xs()
                        .bg(if *uid == cur { p.selection } else { p.tile_bg })
                        .text_color(if *uid == cur { p.text } else { p.text_secondary })
                        .hover(|s| s.bg(p.tile_hover))
                        .child(ulabel.to_string())
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if let Some(c) = this.hud_cfg.as_mut() {
                                match which {
                                    0 => c.cpu_unit = uid.clone(),
                                    1 => c.ram_unit = uid.clone(),
                                    2 => c.gpu_unit = uid.clone(),
                                    3 => c.net_unit = uid.clone(),
                                    _ => c.ssd_unit = uid.clone(),
                                }
                            }
                            this.send_tool_config("taskbar-hud-config", cx);
                            cx.notify();
                        }))
                        .into_any_element(),
                );
            }
            kids.push(Self::desk_caption(&p, &crate::i18n::tf("{name} · {target}", &[("name", crate::i18n::t(label).to_string()), ("target", label_txt)])));
            kids.push(h_flex().w_full().gap_1().children(row).into_any_element());
        }
        kids.push(Self::desk_caption(&p, crate::i18n::t("REFRESH & LAYOUT")));
        let mut rate_row: Vec<AnyElement> = Vec::new();
        for (ms, label) in litewall_core::taskbar_hud::REFRESH_RATES {
            let ms_s = ms.to_string();
            let on = cfg.refresh_ms == *ms;
            rate_row.push(
                div()
                    .id(format!("{}-{}", "desk-hud-refresh", ms_s))
                    .flex_1()
                    .h(px(28.))
                    .px_2()
                    .rounded(px(4.))
                    .border_1()
                    .border_color(hsla(0., 0., 0., 0.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_sm()
                    .cursor_pointer()
                    .focus_visible(|sf| sf.border_color(Hsla { a: 0.85, ..p.accent }))
                    .when(on, |d| d.bg(p.accent).shadow_sm().font_weight(gpui::FontWeight::MEDIUM).text_color(p.accent_text))
                    .when(!on, |d| d.text_color(p.text_secondary).hover(|s| s.bg(p.hover)).active(|s| s.bg(p.pressed)))
                    .child(*label)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if let Some(c) = this.hud_cfg.as_mut() { c.refresh_ms = *ms; }
                        this.send_tool_config("taskbar-hud-config", cx);
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        kids.push(h_flex().w_full().p(px(2.)).gap(px(2.)).rounded(px(6.)).bg(p.content_bg).border_1().border_color(p.border).children(rate_row).into_any_element());
        for (id_name, label, on, which) in [
            ("desk-hud-compact", "Compact", cfg.compact, 0usize),
            ("desk-hud-avoid", crate::i18n::t("Avoid widgets"), cfg.avoid_widgets, 1usize),
        ] {
            kids.push(self.switch_button(
                &p,
                id_name,
                &label,
                on,
                cx,
                move |this, cx| {
                    if let Some(c) = this.hud_cfg.as_mut() {
                        if which == 0 { c.compact = !c.compact; } else { c.avoid_widgets = !c.avoid_widgets; }
                    }
                    this.send_tool_config("taskbar-hud-config", cx);
                    cx.notify();
                },
            ));
        }
        kids.push(
            Button::new("desk-hud-restore")
                .label(crate::i18n::t("Restore (stats off)"))
                .w_full()
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.send_tool_config("taskbar-hud-restore", cx);
                    if let Some(c) = this.hud_cfg.as_mut() { c.enabled = false; }
                    cx.notify();
                }))
                .into_any_element(),
        );
        v_flex().w_full().gap_2().children(kids).into_any_element()
    }

    /// Start Menu tab body.
    fn desk_start_menu_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.p;
        let Some(cfg) = self.start_menu_cfg.clone() else {
            return div().child(crate::i18n::t("Start menu settings unavailable")).into_any_element();
        };
        let mut kids: Vec<AnyElement> = Vec::new();
        kids.push(Self::desk_heading(&p, crate::i18n::t("Start Menu")));
        kids.push(
            self.switch_button(
                &p,
                "desk-sm-enable",
                crate::i18n::t("Start styling"),
                cfg.enabled,
                cx,
                |this, cx| {
                    if let Some(c) = this.start_menu_cfg.as_mut() { c.enabled = !c.enabled; }
                    this.send_tool_config("start-menu-config", cx);
                    cx.notify();
                },
            ),
        );
        if let Some(note) = self.playing.as_ref().map(|n| n.start_menu_note.clone()) {
            if !note.is_empty() {
                kids.push(div().text_xs().text_color(p.text_secondary).child(note).into_any_element());
            }
        }
        kids.push(Self::desk_caption(&p, "STYLE"));
        let mut style_row: Vec<AnyElement> = Vec::new();
        for (id, label) in litewall_core::start_menu::START_MENU_THEMES {
            let id_s = id.to_string();
            let on = cfg.style == id_s;
            style_row.push(
                div()
                    .id(format!("{}-{}", "desk-sm-style", id_s))
                    .flex_1()
                    .h(px(28.))
                    .px_2()
                    .rounded(px(4.))
                    .border_1()
                    .border_color(hsla(0., 0., 0., 0.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_sm()
                    .cursor_pointer()
                    .focus_visible(|sf| sf.border_color(Hsla { a: 0.85, ..p.accent }))
                    .when(on, |d| d.bg(p.accent).shadow_sm().font_weight(gpui::FontWeight::MEDIUM).text_color(p.accent_text))
                    .when(!on, |d| d.text_color(p.text_secondary).hover(|s| s.bg(p.hover)).active(|s| s.bg(p.pressed)))
                    .child(*label)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if let Some(c) = this.start_menu_cfg.as_mut() { c.style = id_s.clone(); }
                        this.send_tool_config("start-menu-config", cx);
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        kids.push(h_flex().w_full().p(px(2.)).gap(px(2.)).rounded(px(6.)).bg(p.content_bg).border_1().border_color(p.border).children(style_row).into_any_element());
        kids.push(Self::desk_slider_row(
            &p,
            crate::i18n::t("TINT OPACITY"),
            format!("{}%", cfg.opacity),
            self.slider_for(9, self.sm_opacity_slider.clone(), &p, cx),
        ));
        kids.push(Self::desk_slider_row(
            &p,
            "CORNER RADIUS",
            format!("{}px", cfg.corner_radius),
            self.slider_for(10, self.sm_radius_slider.clone(), &p, cx),
        ));
        kids.push(Self::desk_caption(&p, crate::i18n::t("LAYOUT & SECTIONS")));
        let mut size_row: Vec<AnyElement> = Vec::new();
        for (id, label) in litewall_core::start_menu::START_MENU_SIZES {
            let id_s = id.to_string();
            let on = cfg.size == id_s;
            size_row.push(
                div()
                    .id(format!("{}-{}", "desk-sm-size", id_s))
                    .flex_1()
                    .h(px(28.))
                    .px_2()
                    .rounded(px(4.))
                    .border_1()
                    .border_color(hsla(0., 0., 0., 0.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_sm()
                    .cursor_pointer()
                    .focus_visible(|sf| sf.border_color(Hsla { a: 0.85, ..p.accent }))
                    .when(on, |d| d.bg(p.accent).shadow_sm().font_weight(gpui::FontWeight::MEDIUM).text_color(p.accent_text))
                    .when(!on, |d| d.text_color(p.text_secondary).hover(|s| s.bg(p.hover)).active(|s| s.bg(p.pressed)))
                    .child(*label)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if let Some(c) = this.start_menu_cfg.as_mut() { c.size = id_s.clone(); }
                        this.send_tool_config("start-menu-config", cx);
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        kids.push(h_flex().w_full().gap_1().children(size_row).into_any_element());
        for (id_name, label, on, which) in [
            ("desk-sm-rec", crate::i18n::t("Hide recommended"), cfg.hide_recommended, 0usize),
            ("desk-sm-all", crate::i18n::t("Hide all apps"), cfg.hide_all_apps, 1usize),
            ("desk-sm-search", crate::i18n::t("Hide search"), cfg.hide_search, 2usize),
            ("desk-sm-footer", crate::i18n::t("Hide footer"), cfg.hide_footer, 3usize),
            ("desk-sm-xaml", crate::i18n::t("Windows 11 XAML tap"), cfg.win11_xaml_tap, 4usize),
        ] {
            kids.push(self.switch_button(
                &p,
                id_name,
                &label,
                on,
                cx,
                move |this, cx| {
                    if let Some(c) = this.start_menu_cfg.as_mut() {
                        match which {
                            0 => c.hide_recommended = !c.hide_recommended,
                            1 => c.hide_all_apps = !c.hide_all_apps,
                            2 => c.hide_search = !c.hide_search,
                            3 => c.hide_footer = !c.hide_footer,
                            _ => c.win11_xaml_tap = !c.win11_xaml_tap,
                        }
                    }
                    this.send_tool_config("start-menu-config", cx);
                    cx.notify();
                },
            ));
        }
        kids.push(
            Button::new("desk-sm-restore")
                .label(crate::i18n::t("Restore Windows Start"))
                .w_full()
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.send_tool_config("start-menu-restore", cx);
                    if let Some(c) = this.start_menu_cfg.as_mut() { c.enabled = false; }
                    cx.notify();
                }))
                .into_any_element(),
        );
        v_flex().w_full().gap_2().children(kids).into_any_element()
    }

    pub(crate) fn render_desktop(&self, _sc: &layout::Scene, cx: &mut Context<Self>) -> AnyElement {
        let p = self.p;
        let border = p.divider;

        let tab_btn = |id: i32, label: &str, cx: &mut Context<Self>| {
            let on = self.desktop_tab == id;
            div()
                .id(format!("{}-{}", "desk-tab", id))
                .flex_1()
                .h(px(32.))
                .px_3()
                .rounded(px(6.))
                .border_1()
                .border_color(border)
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .bg(if on { p.selection } else { p.tile_bg })
                .text_color(if on { p.text } else { p.text_secondary })
                .hover(|s| s.bg(p.tile_hover))
                .child(label.to_string())
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.desktop_tab = id;
                    cx.notify();
                }))
                .into_any_element()
        };

        let left_body: AnyElement = match self.desktop_tab {
            layout::DESKTOP_TAB_START_MENU => self.desk_start_menu_body(cx),
            layout::DESKTOP_TAB_STATS => v_flex()
                .w_full()
                .gap_3()
                .child(self.perf_stats_body(cx))
                .child(self.desk_hud_body(cx))
                .into_any_element(),
            _ => self.desk_taskbar_body(cx),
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
                    .id("desktop-body")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.desktop_scroll)
                    .px_4()
                    .py_3()
                    .gap_1()
                    .child(
                        h_flex()
                            .w_full()
                            .gap_1()
                            .children([
                                tab_btn(layout::DESKTOP_TAB_TASKBAR, "Taskbar", cx),
                                tab_btn(layout::DESKTOP_TAB_STATS, crate::i18n::t("Live Stats"), cx),
                                tab_btn(layout::DESKTOP_TAB_START_MENU, crate::i18n::t("Start Menu"), cx),
                            ]),
                    )
                    .child(left_body),
            )
            .child(
                Scrollbar::vertical(&self.desktop_scroll)
                    .id("desktop-scrollbar")
                    .mode(ScrollbarMode::Scrolling),
            )
            .into_any_element();

        h_flex()
            .w_full()
            .h_full()
            .child(left_pane)
            .into_any_element()
    }
}
