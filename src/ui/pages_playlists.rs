//! Playlists page: flow layout, two columns (editor | rotation), no `ctl()`
//! rects. Edits write `playlists.json` directly (the file the engine rotates
//! from); Play sends the engine's `playlist` verb. `sc` is only consulted
//! for the right pane's width (shell geometry).

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::scroll::{Scrollbar, ScrollbarMode};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::engine;
use crate::layout;
use crate::palette::Palette;
use crate::state::{save_playlists, this_secs, PlaylistDoc};
use crate::{glyph, playlist_save_form, Studio};

impl Studio {
    /// Unbiased (Mica) delegate; see the doc on the `wgt_` helper.
    pub(crate) fn pl_heading(p: &Palette, text: &str) -> AnyElement {
        Self::pref_heading(p, text)
    }

    /// Unbiased (Mica) delegate; see the doc on the `wgt_` helper.
    pub(crate) fn pl_caption(p: &Palette, text: &str) -> AnyElement {
        Self::pref_caption(p, text)
    }

    /// A full-width bordered field/button row (picker, cyclers, actions).
    /// `build` decorates the (stateful, id'd) row; the click handler is
    /// attached here so callers only supply content + action.
    fn pl_field(
        p: &Palette,
        id: impl Into<ElementId>,
        cx: &mut Context<Self>,
        pick: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        build: impl FnOnce(gpui::Stateful<gpui::Div>) -> gpui::Stateful<gpui::Div>,
    ) -> AnyElement {
        let row = div()
            .id(id)
            .h(px(28.))
            .px_3()
            .rounded(px(6.))
            .border_1()
            .border_color(p.divider)
            .bg(p.tile_bg)
            .hover(|s| s.bg(p.tile_hover))
            .text_sm()
            .flex()
            .items_center();
        build(row)
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| pick(this, cx)))
            .into_any_element()
    }

    pub(crate) fn render_playlists(&self, sc: &layout::Scene, cx: &mut Context<Self>) -> AnyElement {
        let p = self.p;
        let fg = p.text;
        let muted = p.text_secondary;
        let faint = p.text_tertiary;
        let border = p.divider;
        let hover = p.hover;
        let sel = p.selection;
        let accent = p.accent;

        let sel_pl = self.playlist_sel.and_then(|i| self.playlists.get(i).cloned());

        // ---- left column: selection, form, items ----
        let picker: AnyElement = if self.playlists.is_empty() {
            div()
                .id("pl-empty-picker")
                .h(px(28.))
                .px_3()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.))
                .border_1()
                .border_color(border)
                .bg(hover)
                .text_sm()
                .text_color(muted)
                .child(glyph('\u{E946}', 14., muted))
                .tooltip(crate::ui::tip::tip(&p, crate::i18n::t("No playlists yet. Create one below.")))
                .into_any_element()
        } else {
            let label = sel_pl
                .as_ref()
                .map(|pl| crate::i18n::tf("{name} ({n} items)", &[("name", pl.name.clone()), ("n", pl.items.len().to_string())]))
                .unwrap_or_else(|| "Choose a playlist".into());
            Self::pl_field(&p, "pl-pick", cx, |this, cx| {
                if this.playlists.is_empty() {
                    return;
                }
                let next = this.playlist_sel.map(|i| (i + 1) % this.playlists.len());
                this.playlist_sel = Some(next.unwrap_or(0));
                this.playlist_sync_form();
                cx.notify();
            }, move |row| row.justify_between().child(label).child(glyph('\u{E70D}', 10., muted)))
        };

        let iv_label = match self.playlist_secs {
            30 => "Every 30s".to_string(),
            60 => "Every minute".to_string(),
            300 => "Every 5 min".to_string(),
            900 => "Every 15 min".to_string(),
            _ => crate::i18n::tf("Every {n} min", &[("n", (self.playlist_secs / 60).to_string())]),
        };
        let interval = Self::pl_field(&p, "pl-interval", cx, |this, cx| {
            this.playlist_secs = match this.playlist_secs {
                30 => 60,
                60 => 300,
                300 => 900,
                900 => 3600,
                _ => 30,
            };
            cx.notify();
        }, move |row| row.justify_between().child(iv_label).child(glyph('\u{E70D}', 10., muted)));

        let mut toggles: Vec<AnyElement> = Vec::new();
        for (id_name, label, on) in [
            ("pl-toggle-shuffle", "Shuffle", self.playlist_shuffle),
            ("pl-toggle-loop", "Loop", self.playlist_looped),
        ] {
            let is_shuffle = id_name == "pl-toggle-shuffle";
            toggles.push(self.switch_button(
                &p,
                id_name,
                label,
                on,
                cx,
                move |this, cx| {
                    if is_shuffle {
                        this.playlist_shuffle = !this.playlist_shuffle;
                    } else {
                        this.playlist_looped = !this.playlist_looped;
                    }
                    cx.notify();
                },
            ));
        }

        let addable = self.selected.and_then(|i| self.videos.get(i).cloned());
        let add_btn = Self::pl_field(&p, "pl-add", cx, move |this, cx| {
            let Some(path) = addable.clone() else { return };
            let Some(idx) = this.playlist_sel else {
                this.note = Some(crate::i18n::t("Create or pick a playlist first").into());
                cx.notify();
                return;
            };
            if let Some(pl) = this.playlists.get_mut(idx) {
                if !pl.items.contains(&path) {
                    pl.items.push(path);
                    pl.seconds = this.playlist_secs;
                    pl.shuffle = this.playlist_shuffle;
                    pl.looped = this.playlist_looped;
                    let lists = this.playlists.clone();
                    save_playlists(&lists);
                }
            }
            cx.notify();
        }, |row| row.justify_center().gap_2().child(glyph('\u{E710}', 11., muted)).child(crate::i18n::t("Add selected")));

        let mut item_rows: Vec<AnyElement> = Vec::new();
        match &sel_pl {
            Some(pl) if !pl.items.is_empty() => {
                for (i, item) in pl.items.iter().enumerate() {
                    let name = item
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| item.to_string_lossy().into_owned());
                    item_rows.push(
                        h_flex()
                            .id(("pl-item", i))
                            .relative()
                            .w_full()
                            .flex_none()
                            .h(px(28.))
                            .items_center()
                            .gap_2()
                            .px_2()
                            .rounded(px(6.))
                            .hover(|s| s.bg(sel))
                            .child(div().text_xs().text_color(faint).child(format!("{}", i + 1)))
                            .child(div().flex_1().text_sm().truncate().child(name))
                            .child(
                                div()
                                    .id(("pl-item-x", i))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .w(px(22.))
                                    .h(px(22.))
                                    .text_color(muted)
                                    .hover(|s| s.text_color(p.danger))
                                    .child(glyph('\u{E711}', 10., muted))
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        let prev = this.playlists.clone();
                                        if let Some(idx) = this.playlist_sel {
                                            if let Some(pl) = this.playlists.get_mut(idx) {
                                                if i < pl.items.len() {
                                                    pl.items.remove(i);
                                                    let lists = this.playlists.clone();
                                                    save_playlists(&lists);
                                                }
                                            }
                                        }
                                        this.arm_undo(
                                            crate::i18n::t("Removed from playlist"),
                                            crate::UndoAction::Playlists(prev),
                                            cx,
                                        );
                                        cx.notify();
                                    })),
                            )
                            .into_any_element(),
                    );
                }
            }
            Some(_) => item_rows.push(
                div()
                    .id("pl-empty-items")
                    .p_3()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(glyph('\u{E8FD}', 18., muted))
                    .tooltip(crate::ui::tip::tip(&p, crate::i18n::t("Empty. Select a wallpaper on the Installed page, then press Add selected.")))
                    .into_any_element(),
            ),
            None => item_rows.push(
                div()
                    .id("pl-empty-no-selection")
                    .p_3()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(glyph('\u{E8FD}', 18., muted))
                    .tooltip(crate::ui::tip::tip(&p, crate::i18n::t("Create a playlist below, then add wallpapers to it")))
                    .into_any_element(),
            ),
        }

        let mut bottom_btns: Vec<AnyElement> = Vec::new();
        for (id_name, label) in [
            ("pl-new", "New"),
            ("pl-delete", "Delete"),
            ("pl-clear", "Clear"),
            ("pl-save", "Save"),
        ] {
            bottom_btns.push(
                div()
                    .id(id_name)
                    .flex_1()
                    .h(px(28.))
                    .px_3()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(border)
                    .bg(hover)
                    .hover(|s| s.bg(sel))
                    .text_sm()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(label)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        match id_name {
                            "pl-new" => {
                                let n = this.playlists.len() + 1;
                                this.playlists.push(PlaylistDoc {
                                    id: format!("pl-{n}"),
                                    name: crate::i18n::tf("Playlist {n}", &[("n", format!("{}", n))]),
                                    items: Vec::new(),
                                    seconds: this.playlist_secs,
                                    shuffle: this.playlist_shuffle,
                                    looped: this.playlist_looped,
                                });
                                this.playlist_sel = Some(this.playlists.len() - 1);
                                let lists = this.playlists.clone();
                                save_playlists(&lists);
                            }
                            "pl-delete" => {
                                let prev = this.playlists.clone();
                                if let Some(idx) = this.playlist_sel.take() {
                                    if idx < this.playlists.len() {
                                        this.playlists.remove(idx);
                                    }
                                    this.playlist_sel = (!this.playlists.is_empty())
                                        .then_some(this.playlists.len().saturating_sub(1));
                                    this.playlist_sync_form();
                                    let lists = this.playlists.clone();
                                    save_playlists(&lists);
                                    this.arm_undo(
                                        crate::i18n::t("Playlist deleted"),
                                        crate::UndoAction::Playlists(prev),
                                        cx,
                                    );
                                }
                            }
                            "pl-clear" => {
                                let prev = this.playlists.clone();
                                if let Some(idx) = this.playlist_sel {
                                    if let Some(pl) = this.playlists.get_mut(idx) {
                                        pl.items.clear();
                                        let lists = this.playlists.clone();
                                        save_playlists(&lists);
                                        this.arm_undo(
                                            crate::i18n::t("Playlist cleared"),
                                            crate::UndoAction::Playlists(prev),
                                            cx,
                                        );
                                    }
                                }
                            }
                            _ => playlist_save_form(this),
                        }
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }

        let left_body = v_flex()
            .id("playlists-body")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.playlists_scroll)
            .px_4()
            .py_3()
            .gap_2()
            .child(Self::pl_heading(&p, crate::i18n::t("Playlists")))
            .child(Self::pl_caption(&p, crate::i18n::t("PLAYLIST SELECTION")))
            .child(picker)
            .child(interval)
            .child(v_flex().w_full().gap_1().children(toggles))
            .child(add_btn)
            .child(Self::pl_caption(&p, "ITEMS"))
            .child(
                v_flex()
                    .w_full()
                    .p_2()
                    .gap_1()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(border)
                    .bg(hover)
                    .children(item_rows),
            )
            .child(h_flex().w_full().gap_1().children(bottom_btns))
            .into_any_element();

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
            .child(left_body)
            .child(
                Scrollbar::vertical(&self.playlists_scroll)
                    .id("playlists-scrollbar")
                    .mode(ScrollbarMode::Scrolling),
            )
            .into_any_element();

        // ---- right column: rotation controls + summary ----
        let can_play = sel_pl.as_ref().is_some_and(|pl| !pl.items.is_empty());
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
                    .id("rotation-body")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.rotation_scroll)
                    .px_4()
                    .py_3()
                    .gap_2()
                    .child(Self::pl_heading(&p, "Rotation"))
                    .child(Self::pl_caption(&p, crate::i18n::t("ENGINE CONTROL")))
                    .child(
                        Button::new("pl-play")
                            .label(crate::i18n::t("Play playlist"))
                            .when(can_play, |b| b.primary())
                            .w_full()
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                playlist_save_form(this);
                                let Some(pl) =
                                    this.playlist_sel.and_then(|i| this.playlists.get(i).cloned())
                                else {
                                    this.note = Some(crate::i18n::t("Pick a playlist first").into());
                                    cx.notify();
                                    return;
                                };
                                if pl.items.is_empty() {
                                    this.note = Some(crate::i18n::t("Playlist is empty").into());
                                    cx.notify();
                                    return;
                                }
                                let id = pl.id.clone();
                                cx.spawn(async move |this, cx| {
                                    let (result, now) = cx
                                        .background_executor()
                                        .spawn(async move {
                                            let r = engine::call(&["--playlist", &id]);
                                            (r.map(|_| ()), engine::status())
                                        })
                                        .await;
                                    let _ = this.update(cx, |this, cx| {
                                        this.note = result.err();
                                        this.playing = now;
                                        cx.notify();
                                    });
                                })
                                .detach();
                            })),
                    )
                    .children([
                        Button::new("pl-nav-prev")
                            .label(crate::i18n::t("Previous"))
                            .w_full()
                            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                                cx.spawn(async move |this, cx| {
                                    let (result, now) = cx
                                        .background_executor()
                                        .spawn(async move {
                                            let r = engine::call(&["--previous"]);
                                            (r.map(|_| ()), engine::status())
                                        })
                                        .await;
                                    let _ = this.update(cx, |this, cx| {
                                        this.note = result.err();
                                        this.playing = now;
                                        cx.notify();
                                    });
                                })
                                .detach();
                            }))
                            .into_any_element(),
                        Button::new("pl-nav-next")
                            .label(crate::i18n::t("Next"))
                            .w_full()
                            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                                cx.spawn(async move |this, cx| {
                                    let (result, now) = cx
                                        .background_executor()
                                        .spawn(async move {
                                            let r = engine::call(&["--next"]);
                                            (r.map(|_| ()), engine::status())
                                        })
                                        .await;
                                    let _ = this.update(cx, |this, cx| {
                                        this.note = result.err();
                                        this.playing = now;
                                        cx.notify();
                                    });
                                })
                                .detach();
                            }))
                            .into_any_element(),
                    ])

            )
            .child(
                Scrollbar::vertical(&self.rotation_scroll)
                    .id("rotation-scrollbar")
                    .mode(ScrollbarMode::Scrolling),
            )
            .into_any_element();

        h_flex()
            .w_full()
            .h_full()
            .gap(px(12.))
            .child(left_pane)
            .child(right_pane)
            .into_any_element()
    }
}
