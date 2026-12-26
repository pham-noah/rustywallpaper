//! Where each Preferences card lives: six categories in the left rail,
//! the pages inside them (icon, name, one-line blurb) and the index the
//! search box reads.
//!
//! WHY (2026-12-25): Preferences was one scrolled page behind three tabs
//! (Behavior, Automation, Links). Finding a setting meant remembering its
//! tab and then scrolling; nothing was searchable. Each card now has one
//! page and one search box reaches every card, the way rustyfiles'
//! settings does (its `settings_nav.rs`). Pure data: `pages_preferences`
//! draws it and places its cards by `Card::key`.

/// One category in the rail.
pub(crate) struct Cat {
    pub name: &'static str,
    pub icon: char,
}

pub(crate) const CATS: [Cat; 6] = [
    Cat { name: "Appearance", icon: '\u{E71A}' },
    Cat { name: "Playback", icon: '\u{E768}' },
    Cat { name: "Desktop", icon: '\u{E7F0}' },
    Cat { name: "Automation", icon: '\u{E76E}' },
    Cat { name: "Advanced settings", icon: '\u{E713}' },
    Cat { name: "About", icon: '\u{E946}' },
];

/// One card on a page: what the search matches ("title" and "desc") and
/// the key `pages_preferences` looks the built card up by.
pub(crate) struct Card {
    pub key: &'static str,
    pub title: &'static str,
    pub desc: &'static str,
}

/// One page inside a category.
pub(crate) struct Page {
    pub id: &'static str,
    /// Index into `CATS`.
    pub cat: usize,
    pub icon: char,
    pub name: &'static str,
    pub blurb: &'static str,
    pub cards: &'static [Card],
}

pub(crate) const PAGES: [Page; 15] = [
    Page {
        id: "theme",
        cat: 0,
        icon: '\u{E71A}',
        name: "Theme",
        blurb: "",
        cards: &[
            Card { key: "accent", title: "Accent colour", desc: "" },
            Card { key: "font", title: "UI font", desc: "" },
            Card { key: "textsize", title: "Text size", desc: "" },
        ],
    },
    Page {
        id: "motion",
        cat: 0,
        icon: '\u{E9A1}',
        name: "Motion",
        blurb: "",
        cards: &[
            Card { key: "animations", title: "Animations", desc: "" },
            Card { key: "transition", title: "Transition", desc: "" },
        ],
    },
    Page {
        id: "performance",
        cat: 1,
        icon: '\u{E9E9}',
        name: "Frame rate, size and memory",
        blurb: "",
        cards: &[
            Card { key: "preset", title: "Quality preset", desc: "" },
            Card { key: "fps", title: "Frame rate", desc: "" },
            Card { key: "render-size", title: "Render size", desc: "" },
            Card { key: "battery-fps", title: "Frame rate on battery", desc: "" },
            Card { key: "governor", title: "Quality governor", desc: "" },
            Card { key: "waiting-frames", title: "Waiting frames (RAM)", desc: "" },
            Card { key: "preload", title: "Preload the next wallpaper", desc: "" },
            Card { key: "return-memory", title: "Return memory when paused", desc: "" },
            Card { key: "main-display", title: "Only the main display animates", desc: "" },
            Card { key: "live-cost", title: "Live cost", desc: "" },
        ],
    },
    Page {
        id: "lighten",
        cat: 1,
        icon: '\u{E8A7}',
        name: "Lighter copies",
        blurb: "",
        cards: &[
            Card { key: "lighten", title: "Lighter copies", desc: "" },
        ],
    },
    Page {
        id: "audio",
        cat: 1,
        icon: '\u{E767}',
        name: "Wallpaper audio",
        blurb: "",
        cards: &[
            Card { key: "audio", title: "Wallpaper audio", desc: "" },
        ],
    },
    Page {
        id: "desktop",
        cat: 2,
        icon: '\u{E7F0}',
        name: "Show on desktop",
        blurb: "",
        cards: &[
            Card { key: "taskbar", title: "Taskbar styling", desc: "" },
            Card { key: "widgets", title: "Desktop widgets", desc: "" },
            Card { key: "start-menu", title: "Start Menu styling", desc: "" },
            Card { key: "hud", title: "Taskbar HUD stats", desc: "" },
            Card { key: "icons", title: "Desktop icons & files", desc: "" },
        ],
    },
    Page {
        id: "sources",
        cat: 2,
        icon: '\u{E8E4}',
        name: "Profiles & sources",
        blurb: "",
        cards: &[
            Card { key: "we-library", title: "Wallpaper Engine library", desc: "" },
        ],
    },
    Page {
        id: "hotkeys",
        cat: 3,
        icon: '\u{E76E}',
        name: "Hotkeys",
        blurb: "",
        cards: &[
            Card { key: "hotkeys", title: "Hotkeys", desc: "" },
        ],
    },
    Page {
        id: "daynight",
        cat: 3,
        icon: '\u{E7E8}',
        name: "Day / night auto-switch",
        blurb: "",
        cards: &[
            Card { key: "daynight", title: "Day / night auto-switch", desc: "" },
        ],
    },
    Page {
        id: "pause",
        cat: 3,
        icon: '\u{E7C4}',
        name: "Pause",
        blurb: "",
        cards: &[
            Card { key: "pause-apps", title: "Pause while running", desc: "" },
            Card { key: "pause-fullscreen", title: "Pause when a fullscreen app is open", desc: "" },
            Card { key: "pause-covered", title: "Pause when covered by windows", desc: "" },
            Card { key: "pause-focus", title: "Pause when this monitor loses focus", desc: "" },
            Card { key: "power-mode", title: "On battery / power saving", desc: "" },
        ],
    },
    Page {
        id: "startup",
        cat: 4,
        icon: '\u{E895}',
        name: "Startup",
        blurb: "",
        cards: &[
            Card { key: "startup", title: "Start with Windows", desc: "" },
        ],
    },
    Page {
        id: "updates",
        cat: 4,
        icon: '\u{E8EE}',
        name: "Updates",
        blurb: "",
        cards: &[
            Card { key: "updates", title: "Updates", desc: "" },
        ],
    },
    Page {
        id: "diagnostics",
        cat: 4,
        icon: '\u{E71D}',
        name: "Diagnostics",
        blurb: "",
        cards: &[
            Card { key: "logs", title: "Log files", desc: "" },
            Card { key: "report", title: "Report a problem", desc: "" },
            Card { key: "reset", title: "Reset defaults", desc: "" },
        ],
    },
    Page {
        id: "backup",
        cat: 4,
        icon: '\u{E8FC}',
        name: "Backup",
        blurb: "",
        cards: &[
            Card { key: "setup", title: "Export or import a setup", desc: "" },
        ],
    },
    Page {
        id: "links",
        cat: 5,
        icon: '\u{E8F4}',
        name: "Links",
        blurb: "",
        cards: &[
            Card { key: "links", title: "Links", desc: "" },
        ],
    },
];

/// The page with this id, by index in `PAGES`.
pub(crate) fn page_index(id: &str) -> Option<usize> {
    PAGES.iter().position(|p| p.id == id)
}

/// A search hit: the page and the card on it, both indices.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Hit {
    pub page: usize,
    pub card: usize,
}

fn words(query: &str) -> Vec<String> {
    query
        .split_whitespace()
        .map(|w| w.to_lowercase())
        .filter(|w| !w.is_empty())
        .collect()
}

/// True when every word of the query appears somewhere in the text.
/// Words rather than the whole phrase, so "mute fullscreen" still finds
/// a card that says "mutes it in fullscreen".
pub(crate) fn text_matches(words: &[String], text: &str) -> bool {
    let lower = text.to_lowercase();
    words.iter().all(|w| lower.contains(w.as_str()))
}

/// Every card whose title, description, page name or category name
/// matches the query. `tr` translates a table string (`crate::i18n::t`);
/// both the English and the translated text are matched, so a Turkish
/// user can type either.
pub(crate) fn search(query: &str, tr: impl Fn(&str) -> String) -> Vec<Hit> {
    let words = words(query);
    if words.is_empty() {
        return Vec::new();
    }
    let mut hits = Vec::new();
    for (pi, page) in PAGES.iter().enumerate() {
        let cat = &CATS[page.cat];
        let mut page_words = vec![
            page.name.to_string(),
            tr(page.name),
            page.blurb.to_string(),
            tr(page.blurb),
            cat.name.to_string(),
            tr(cat.name),
        ];
        page_words.dedup();
        for (ci, card) in page.cards.iter().enumerate() {
            let mut hay: Vec<String> = vec![
                card.title.to_string(),
                tr(card.title),
                card.desc.to_string(),
                tr(card.desc),
            ];
            hay.extend(page_words.iter().cloned());
            if hay.iter().any(|text| text_matches(&words, text)) {
                hits.push(Hit { page: pi, card: ci });
            }
        }
    }
    // Every path to a card reads: page name and card title both matter,
    // so a query that matches a page name lists the whole page once.
    hits
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(s: &str) -> String {
        s.to_string()
    }

    #[test]
    fn every_page_is_in_a_listed_category_and_has_cards() {
        for page in PAGES.iter() {
            assert!(page.cat < CATS.len(), "{} has no category", page.id);
            assert!(!page.cards.is_empty(), "{} has no cards", page.id);
            assert!(!page.name.is_empty(), "{} has no name", page.id);
            assert!(!page.blurb.is_empty(), "{} has no blurb", page.id);
        }
    }

    #[test]
    fn page_ids_and_card_keys_are_unique() {
        for (i, page) in PAGES.iter().enumerate() {
            assert!(PAGES[i + 1..].iter().all(|p| p.id != page.id), "duplicate page {}", page.id);
            for (j, card) in page.cards.iter().enumerate() {
                assert!(
                    !page.cards[j + 1..].iter().any(|c| c.key == card.key),
                    "duplicate key {} on {}",
                    card.key,
                    page.id
                );
            }
        }
    }

    #[test]
    fn every_category_has_a_page() {
        for (i, _) in CATS.iter().enumerate() {
            assert!(PAGES.iter().any(|p| p.cat == i), "category {i} has no page");
        }
    }

    #[test]
    fn search_finds_a_card_by_word_and_ignores_case() {
        let hits = search("ACCENT", plain);
        assert!(hits.contains(&Hit { page: 0, card: 0 }), "{hits:?}");
        let hits = search("mute fullscreen", plain);
        assert!(hits.contains(&Hit { page: 4, card: 0 }), "{hits:?}");
    }

    #[test]
    fn search_covers_every_page_name_and_empty_query_finds_nothing() {
        assert!(search("   ", plain).is_empty());
        for (i, page) in PAGES.iter().enumerate() {
            let hits = search(page.name, plain);
            assert!(hits.iter().any(|h| h.page == i), "page name {} not found", page.name);
        }
        assert!(search("no-such-setting-xyz", plain).is_empty());
    }

    #[test]
    fn a_translated_word_finds_the_card_too() {
        // Queries in the user's language match the translated text.
        let hits = search("muter", |s| if s.contains("Mute") { "Muter le son".to_string() } else { s.to_string() });
        assert!(hits.contains(&Hit { page: 4, card: 0 }), "{hits:?}");
    }
}
