//! rustyfiles' `look.json` (docs/addons.md, "the look"): the theme and its resolved colours,
//! the accent, the interface font and its size, the window material (HyperGlass with its five
//! values) and the language, written beside the add-ons' folders and rewritten on every change.
//! Since 2026-12-24 an add-on in the list follows it: read it when starting, watch it while
//! running, and look like rustyfiles.
//!
//! Where it is: the path in `RUSTYFILES_LOOK` when rustyfiles started the add-on, otherwise
//! `look.json` two folders above the program's folder (`<add-ons folder>\<id>\<version>\` ->
//! `<add-ons folder>`). Without it the studio keeps its own settings and follows the system's
//! light/dark preference.
//!
//! The language picks the studio's UI translation (Turkish, German, Spanish, French,
//! Portuguese, Russian, Chinese, Japanese, Korean, Hindi, Malayalam, Gujarati or
//! Ukrainian); English is the fallback when the file names a language the studio does not
//! have.
//!
//! A RustyFiles from before the file existed (1.3.3 and earlier) writes none: then the
//! handful of top-level keys in `%APPDATA%\rustyfiles\settings.toml` that make up the look
//! are read instead, so an add-on on today's installed RustyFiles still follows the theme,
//! accent, material and HyperGlass numbers it was given.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use gpui_kit::{rgb, Hsla, WindowBackgroundAppearance};

use crate::palette::Palette;
use crate::state::Settings;

/// Windows 11 22H2 is the first with DWM system backdrops (`DWMWA_SYSTEMBACKDROP_TYPE`); before
/// it (Windows 10 and Windows 11 21H2) the material falls back to Solid, as in rustyfiles.
const MATERIALS_BUILD: u32 = 22621;

/// rustyfiles' own defaults for the HyperGlass look numbers, for a file that omits them.
pub const DEFAULT_HG: [u8; 5] = [52, 50, 67, 62, 50];

#[derive(Debug, Clone, Default, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct GlassValues {
    #[serde(default)]
    pub frost: Option<u8>,
    #[serde(default)]
    pub tint: Option<u8>,
    #[serde(default)]
    pub refraction: Option<u8>,
    #[serde(default)]
    pub saturation: Option<u8>,
    #[serde(default)]
    pub surface: Option<u8>,
}

#[derive(Debug, Clone, Default, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct LookColors {
    #[serde(default)]
    pub window: Option<String>,
    #[serde(default)]
    pub sidebar: Option<String>,
    #[serde(default)]
    pub content: Option<String>,
    #[serde(default)]
    pub card: Option<String>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub text_secondary: Option<String>,
    #[serde(default)]
    pub text_tertiary: Option<String>,
    #[serde(default)]
    pub border: Option<String>,
    #[serde(default)]
    pub divider: Option<String>,
    #[serde(default)]
    pub accent: Option<String>,
    #[serde(default)]
    pub accent_text: Option<String>,
    #[serde(default)]
    pub hover: Option<String>,
    #[serde(default)]
    pub pressed: Option<String>,
    #[serde(default)]
    pub selection: Option<String>,
    #[serde(default)]
    pub danger: Option<String>,
}

/// The file's layout; a new field does not raise `version`, a changed meaning does. Read what
/// is known, ignore the rest.
#[derive(Debug, Clone, Default, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct LookFile {
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub theme: Option<String>,
    #[serde(default)]
    pub theme_setting: Option<String>,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub accent: Option<String>,
    #[serde(default)]
    pub font: Option<String>,
    #[serde(default)]
    pub text_percent: Option<u16>,
    #[serde(default)]
    pub material: Option<String>,
    #[serde(default)]
    pub glass: Option<GlassValues>,
    #[serde(default)]
    pub colors: Option<LookColors>,
}

/// The resolved look the studio draws with.
#[derive(Clone)]
pub struct Resolved {
    pub dark: bool,
    /// 0xRRGGBB for the brand mark and the window/tray icons.
    pub accent_base: u32,
    pub hg: [u8; 5],
    /// Ask HyperGlass (`rf-glass`) for the window.
    pub glass: bool,
    /// What GPUI is asked for while the glass is not up (and for good when `glass` is false).
    pub material: WindowBackgroundAppearance,
    pub palette: Palette,
    /// The family the file names, resolved against what is installed at startup.
    pub font_family: Option<String>,
    pub text_percent: Option<u16>,
    /// `language` from the file; names the UI language the studio follows.
    pub language: Option<String>,
}

fn parse_hex(text: &str) -> Option<u32> {
    crate::state::parse_hex_color(text)
}

/// `#RRGGBB` or `#RRGGBBAA` (rustyfiles' `addon_look::hex`). Alpha is kept: the window, content
/// and wash colours are meant to lie over the material.
pub fn parse_css_hex(text: &str) -> Option<Hsla> {
    let t = text.trim().trim_start_matches('#');
    let hex_part = |s: &str| u32::from_str_radix(s, 16).ok();
    match t.len() {
        6 => hex_part(t).map(|c| rgb(c).into()),
        8 => {
            // `get`: eight bytes may be fewer letters, and a cut inside one would panic.
            let c = hex_part(t.get(..6)?)?;
            let a = u8::from_str_radix(t.get(6..)?, 16).ok()?;
            let mut h: Hsla = rgb(c).into();
            h.a = f32::from(a) / 255.0;
            Some(h)
        }
        3 => parse_hex(t).map(|c| rgb(c).into()),
        _ => None,
    }
}

/// Composite `over` onto an opaque `ground` (0xRRGGBB), the way a solid window shows it.
fn over_ground(over: Hsla, ground: u32) -> Hsla {
    let c: gpui_kit::Rgba = rgb(ground).into();
    let o: gpui_kit::Rgba = over.into();
    let a = o.a.clamp(0.0, 1.0);
    let mix = |x: f32, y: f32| x * (1.0 - a) + y * a;
    let g = gpui_kit::Rgba { r: mix(c.r, o.r), g: mix(c.g, o.g), b: mix(c.b, o.b), a: 1.0 };
    let mut out: Hsla = g.into();
    out.a = 1.0;
    out
}

/// Where the look file is: `RUSTYFILES_LOOK` when set, else `look.json` two folders above the
/// program's folder (`<add-ons folder>\<id>\<version>` -> `<add-ons folder>`). Pure.
pub fn resolve_path(env: Option<&OsStr>, exe_dir: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = env.filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(p));
    }
    let dir = exe_dir?;
    Some(dir.parent()?.parent()?.join("look.json"))
}

/// Reads and parses `path`. `None` when the file is missing or is not a look file (an add-on
/// accepts what it knows and ignores the rest; a broken file must not take the studio down).
pub fn load(path: &Path) -> Option<LookFile> {
    let text = std::fs::read_to_string(path).ok()?;
    match serde_json::from_str::<LookFile>(&text) {
        Ok(f) => Some(f),
        Err(e) => {
            log::warn!("look.json at {} ignored: {e}", path.display());
            None
        }
    }
}

/// Where a RustyFiles older than `look.json` keeps its settings, given `%APPDATA%`. Pure.
pub fn legacy_path(appdata: Option<&Path>) -> Option<PathBuf> {
    appdata.map(|a| a.join("rustyfiles").join("settings.toml"))
}

/// RustyFiles' `settings.toml` top-level look keys read as the `look.json` they stand for,
/// for a RustyFiles that does not write the file yet. Only the global section before the
/// first `[table]` is read; unknown keys, wrong types and values out of range are skipped
/// the way rustyfiles itself keeps a good value beside a bad one. Pure.
pub fn legacy_look(text: &str, system_dark: bool) -> LookFile {
    let mut f = LookFile::default();
    let mut glass = GlassValues::default();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            break;
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        let (key, value) = (key.trim(), value.trim());
        let text_value = || -> Option<String> {
            let unquoted = value.strip_prefix('"')?.strip_suffix('"')?;
            (!unquoted.is_empty()).then(|| unquoted.to_string())
        };
        let number = || -> Option<i64> { value.parse::<i64>().ok() };
        let percent = || number().map(|n| n.clamp(0, 100) as u8);
        match key {
            "theme" => {
                // "system" is settled here because a file has no window to ask.
                f.theme = Some(match value {
                    "\"system\"" => if system_dark { "dark" } else { "light" }.to_string(),
                    _ => match text_value() {
                        Some(t) => t,
                        None => continue,
                    },
                });
                f.theme_setting = Some(text_value().unwrap_or_else(|| "system".into()));
            }
            "backdrop" => f.material = text_value(),
            "accent_color" => f.accent = text_value(),
            "font" => f.font = text_value(),
            "text_percent" => f.text_percent = number().map(|n| n.clamp(75, 125) as u16),
            "language" => f.language = text_value(),
            "hg_frost" => glass.frost = percent(),
            "hg_tint" => glass.tint = percent(),
            "hg_refraction" => glass.refraction = percent(),
            "hg_saturation" => glass.saturation = percent(),
            "hg_surface" => glass.surface = percent(),
            _ => {}
        }
    }
    if glass != GlassValues::default() {
        f.glass = Some(glass);
    }
    f
}

/// Reads `%APPDATA%\rustyfiles\settings.toml` into a resolved look; `None` when the file is
/// missing or carries no look at all. For a RustyFiles that predates `look.json`.
pub fn legacy_resolved(system_dark: bool, build: u32) -> Option<Resolved> {
    let appdata = std::env::var_os("APPDATA").map(PathBuf::from);
    let path = legacy_path(appdata.as_deref())?;
    let text = std::fs::read_to_string(path).ok()?;
    let f = legacy_look(&text, system_dark);
    let any = f.theme.is_some()
        || f.material.is_some()
        || f.accent.is_some()
        || f.glass.is_some()
        || f.font.is_some()
        || f.text_percent.is_some();
    any.then(|| resolve(&f, build))
}

/// The material a look file names, on this Windows build. Mica and Mica Alt are Windows 11
/// 22H2's; without them (Windows 10) those fall to Solid, while Acrylic is the old blur-behind
/// that still works there. `glass` returns Acrylic as the fallback material: HyperGlass is
/// attached separately, and if it cannot start the window is Acrylic instead. Pure.
pub fn material_for(name: &str, build: u32) -> (WindowBackgroundAppearance, bool) {
    match name.trim().to_ascii_lowercase().as_str() {
        "glass" => (WindowBackgroundAppearance::Blurred, true),
        "acrylic" => (WindowBackgroundAppearance::Blurred, false),
        "mica_alt" if build >= MATERIALS_BUILD => {
            (WindowBackgroundAppearance::MicaAltBackdrop, false)
        }
        "mica" if build >= MATERIALS_BUILD => (WindowBackgroundAppearance::MicaBackdrop, false),
        _ => (WindowBackgroundAppearance::Opaque, false),
    }
}

fn build_palette(theme: &str, accent_base: Option<u32>) -> (bool, Palette) {
    let dark = !theme.eq_ignore_ascii_case("light");
    let p = match (dark, accent_base) {
        (true, Some(b)) => Palette::dark_accent(b),
        (true, None) => Palette::dark(),
        (false, Some(b)) => Palette::light_accent(b),
        (false, None) => Palette::light(),
    };
    (dark, p)
}

/// The studio's look for a parsed `look.json` on a Windows build. Pure.
pub fn resolve(f: &LookFile, build: u32) -> Resolved {
    let theme = f.theme.as_deref().unwrap_or("dark");
    let black = theme.eq_ignore_ascii_case("black");
    let accent_base = f
        .accent
        .as_deref()
        .and_then(parse_hex)
        .or_else(|| f.colors.as_ref().and_then(|c| c.accent.as_deref()).and_then(parse_hex));
    let (dark, mut p) = build_palette(theme, accent_base);
    let mat_name = f.material.as_deref().unwrap_or("solid");
    // (the Black theme is opaque black with no material, whatever a hand-made file names)
    let (material, glass) = if black {
        (WindowBackgroundAppearance::Opaque, false)
    } else {
        material_for(mat_name, build)
    };
    let solid = material == WindowBackgroundAppearance::Opaque;
    let ground = if black {
        0x000000
    } else if dark {
        0x202020
    } else {
        0xF3F3F3
    };
    if black || solid {
        let mut w: Hsla = rgb(ground).into();
        w.a = 1.0;
        p.window_bg = w;
    }
    if let Some(c) = f.colors.as_ref() {
        let set = |field: &mut Hsla, value: &Option<String>| {
            if let Some(h) = value.as_deref().and_then(parse_css_hex) {
                *field = h;
            }
        };
        set(&mut p.sidebar_bg, &c.sidebar);
        set(&mut p.content_bg, &c.content);
        set(&mut p.card_bg, &c.card);
        set(&mut p.text, &c.text);
        set(&mut p.text_secondary, &c.text_secondary);
        set(&mut p.text_tertiary, &c.text_tertiary);
        set(&mut p.border, &c.border);
        set(&mut p.divider, &c.divider);
        set(&mut p.accent, &c.accent);
        set(&mut p.accent_text, &c.accent_text);
        set(&mut p.hover, &c.hover);
        set(&mut p.pressed, &c.pressed);
        set(&mut p.selection, &c.selection);
        set(&mut p.danger, &c.danger);
        p.selection_border = Hsla { a: 0.55, ..p.accent };
        if let Some(w) = c.window.as_deref().and_then(parse_css_hex) {
            p.window_bg = if black || solid { over_ground(w, ground) } else { w };
        }
    }
    let accent_base = accent_base
        .or_else(|| {
            let a: gpui_kit::Rgba = p.accent.into();
            let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
            Some((byte(a.r) << 16) | (byte(a.g) << 8) | byte(a.b))
        })
        .unwrap_or(0x2DD4BF);
    let mut hg = DEFAULT_HG;
    if let Some(g) = f.glass.as_ref() {
        hg = [
            g.frost.unwrap_or(hg[0]),
            g.tint.unwrap_or(hg[1]),
            g.refraction.unwrap_or(hg[2]),
            g.saturation.unwrap_or(hg[3]),
            g.surface.unwrap_or(hg[4]),
        ];
    }
    Resolved {
        dark,
        accent_base,
        hg,
        glass,
        material,
        palette: p,
        font_family: f.font.clone().filter(|s| !s.trim().is_empty()),
        text_percent: f.text_percent.map(|v| v.clamp(75, 125)),
        language: f.language.clone().filter(|s| !s.trim().is_empty()),
    }
}

/// The studio's look without a `look.json`: the `--theme` argument (`light`, `dark`, `black`,
/// or `system`/absent = Windows' own light/dark), the studio's own accent and font settings,
/// and Mica where Windows has materials (Solid on Windows 10). Pure.
pub fn fallback(
    theme_arg: Option<&str>,
    system_dark: bool,
    settings: &Settings,
    build: u32,
) -> Resolved {
    let theme = match theme_arg.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some("light") => "light",
        Some("dark") => "dark",
        Some("black") => "black",
        Some("glass") => "glass",
        _ => match settings.theme.trim().to_ascii_lowercase().as_str() {
            "light" => "light",
            "dark" => "dark",
            "glass" => "glass",
            _ => {
                if system_dark {
                    "dark"
                } else {
                    "light"
                }
            }
        },
    };
    let accent_base = parse_hex(&settings.accent_color);
    let black = theme == "black";
    let (dark, mut p) = build_palette(theme, accent_base);
    // `glass` is the HyperGlass look: the dark palette over the blur, with the fallback
    // material Acrylic when HyperGlass cannot attach.
    let (material, glass) = if theme == "glass" {
        material_for("glass", build)
    } else {
        material_for("mica", build)
    };
    let ground = if black {
        0x000000
    } else if dark {
        0x202020
    } else {
        0xF3F3F3
    };
    if black || material == WindowBackgroundAppearance::Opaque {
        let mut w: Hsla = rgb(ground).into();
        w.a = 1.0;
        p.window_bg = w;
    }
    Resolved {
        dark,
        accent_base: accent_base.unwrap_or(if dark { 0x2DD4BF } else { 0x0F766E }),
        hg: DEFAULT_HG,
        glass,
        material,
        palette: p,
        font_family: (!settings.font_family.trim().is_empty()).then(|| settings.font_family.clone()),
        text_percent: Some(settings.text_percent),
        language: None,
    }
}

/// The look in force right now for a process with no GPUI window (the tray stub):
/// the same lookup the studio runs at startup — `look.json`, else a pre-look
/// RustyFiles `settings.toml`, else the `--theme` argument / Windows' own light or
/// dark with the studio's own accent, font and text size.
pub fn resolve_now(theme_arg: Option<&str>) -> Resolved {
    let build = rustywall_win::session::windows_build();
    let system_dark = !rustywall_win::session::system_uses_light_theme();
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()));
    let look_path = resolve_path(
        std::env::var_os("RUSTYFILES_LOOK").as_deref(),
        exe_dir.as_deref(),
    );
    if let Some(f) = look_path.as_deref().and_then(load) {
        return resolve(&f, build);
    }
    legacy_resolved(system_dark, build).unwrap_or_else(|| {
        let settings = crate::state::load_settings();
        fallback(theme_arg, system_dark, &settings, build)
    })
}

/// One look file watched while the studio runs: its last text, so a rewrite (or a removal) is
/// noticed without re-applying the same look. `ReadDirectoryChangesW` is not needed; the status
/// poll already runs every 1.2 s and a file this small is read in microseconds.
pub struct Watch {
    path: Option<PathBuf>,
    text: Option<String>,
}

impl Watch {
    pub fn new(path: Option<PathBuf>) -> Self {
        let text = path.as_ref().and_then(|p| std::fs::read_to_string(p).ok());
        Self { path, text }
    }

    /// True while a RustyFiles look file exists above this program and supplies the look.
    pub fn follows_file(&self) -> bool {
        self.path.as_ref().is_some_and(|p| p.exists())
    }

    /// Reads the file again; returns the new text (`None` = gone or unreadable) only when it
    /// differs from what was last seen. `None` at the outer level means nothing changed.
    pub fn poll(&mut self) -> Option<Option<String>> {
        let path = self.path.as_ref()?;
        let text = std::fs::read_to_string(path).ok();
        if text == self.text {
            return None;
        }
        self.text = text.clone();
        Some(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r##"{
      "version": 1,
      "theme": "dark",
      "theme_setting": "system",
      "language": "tr",
      "accent": "#29F7FF",
      "font": "Segoe UI Variable Text",
      "text_percent": 112,
      "material": "glass",
      "glass": { "frost": 40, "tint": 60, "refraction": 70, "saturation": 80, "surface": 30 },
      "colors": {
        "window": "#20202066", "sidebar": "#00000000", "content": "#14141473",
        "card": "#2C2C2C", "text": "#FFFFFFF0", "text_secondary": "#FFFFFFB3",
        "text_tertiary": "#FFFFFF75", "border": "#FFFFFF14", "divider": "#FFFFFF12",
        "accent": "#29F7FF", "accent_text": "#000000E6", "hover": "#FFFFFF0F",
        "pressed": "#FFFFFF1A", "selection": "#FFFFFF16", "danger": "#FF99A4"
      }
    }"##;

    #[test]
    fn the_documented_file_parses_and_resolves() {
        let f: LookFile = serde_json::from_str(SAMPLE).unwrap();
        assert_eq!(f.version, 1);
        assert_eq!(f.language.as_deref(), Some("tr"));
        let r = resolve(&f, 26100);
        assert!(r.glass);
        assert!(r.dark);
        assert_eq!(r.material, WindowBackgroundAppearance::Blurred);
        assert_eq!(r.hg, [40, 60, 70, 80, 30]);
        assert_eq!(r.accent_base, 0x29F7FF);
        assert_eq!(r.font_family.as_deref(), Some("Segoe UI Variable Text"));
        assert_eq!(r.text_percent, Some(112));
        assert_eq!(r.palette.accent, parse_css_hex("#29F7FF").unwrap());
        // alpha is kept on the washes
        assert!((r.palette.window_bg.a - 0x66 as f32 / 255.0).abs() < 0.01);
        assert_eq!(r.palette.card_bg, parse_css_hex("#2C2C2C").unwrap());
    }

    #[test]
    fn hex_colours_take_an_optional_alpha() {
        assert_eq!(parse_css_hex("#FFFFFF"), Some(rgb(0xFFFFFF).into()));
        let half = parse_css_hex("#FFFFFF80").unwrap();
        assert!((half.a - 0x80 as f32 / 255.0).abs() < 0.01);
        assert_eq!(parse_css_hex("nonsense"), None);
        assert_eq!(parse_css_hex("#12345"), None);
        // eight bytes, but the sixth is inside the last letter
        assert_eq!(parse_css_hex("#12345€"), None);
    }

    #[test]
    fn mica_is_solid_on_windows_10_and_kept_on_windows_11() {
        let (m10, g10) = material_for("mica", 19045);
        assert_eq!(m10, WindowBackgroundAppearance::Opaque);
        assert!(!g10);
        let (m11, _) = material_for("mica", 22621);
        assert_eq!(m11, WindowBackgroundAppearance::MicaBackdrop);
        let (alt, _) = material_for("mica_alt", 19045);
        assert_eq!(alt, WindowBackgroundAppearance::Opaque);
        let (alt11, _) = material_for("mica_alt", 26100);
        assert_eq!(alt11, WindowBackgroundAppearance::MicaAltBackdrop);
        let (ac, _) = material_for("acrylic", 19045);
        assert_eq!(ac, WindowBackgroundAppearance::Blurred);
        let (gl, glass) = material_for("glass", 19045);
        assert_eq!(gl, WindowBackgroundAppearance::Blurred);
        assert!(glass);
        let (so, _) = material_for("solid", 26100);
        assert_eq!(so, WindowBackgroundAppearance::Opaque);
    }

    #[test]
    fn a_solid_material_paints_the_window_opaque_on_windows_10() {
        let f: LookFile = serde_json::from_str(
            r##"{"theme":"dark","material":"mica","colors":{"window":"#20202066","content":"#14141473"}}"##,
        )
        .unwrap();
        let r = resolve(&f, 19045);
        assert_eq!(r.material, WindowBackgroundAppearance::Opaque);
        assert_eq!(r.palette.window_bg.a, 1.0, "solid window is opaque on Windows 10");
        // #202020 over its own ground is #202020
        let w: gpui_kit::Rgba = r.palette.window_bg.into();
        assert!((w.r - 0x20 as f32 / 255.0).abs() < 0.01);
        // the content wash stays translucent over it
        assert!((r.palette.content_bg.a - 0x73 as f32 / 255.0).abs() < 0.01);
        // and the same file on Windows 11 keeps Mica and the translucent window
        let r11 = resolve(&f, 26100);
        assert_eq!(r11.material, WindowBackgroundAppearance::MicaBackdrop);
        assert!((r11.palette.window_bg.a - 0x66 as f32 / 255.0).abs() < 0.01);
    }

    #[test]
    fn the_black_theme_is_opaque_whatever_the_material() {
        let f: LookFile =
            serde_json::from_str(r##"{"theme":"black","material":"glass","colors":{"window":"#112233"}}"##).unwrap();
        let r = resolve(&f, 26100);
        assert!(r.dark);
        assert_eq!(r.material, WindowBackgroundAppearance::Opaque);
        assert!(!r.glass);
        assert_eq!(r.palette.window_bg.a, 1.0);
        let w: gpui_kit::Rgba = r.palette.window_bg.into();
        assert!((w.r - 0x11 as f32 / 255.0).abs() < 0.01, "the theme's own window colour wins over black");
    }

    #[test]
    fn the_path_comes_from_the_environment_or_two_folders_up() {
        let env = resolve_path(Some(OsStr::new(r"C:\x\look.json")), Some(Path::new(r"C:\addons\rw\0.5.2")));
        assert_eq!(env.unwrap(), PathBuf::from(r"C:\x\look.json"));
        let exe = Path::new(r"C:\addons\rustywallpaper\0.5.2");
        assert_eq!(
            resolve_path(None, Some(exe)).unwrap(),
            PathBuf::from(r"C:\addons\look.json")
        );
        assert_eq!(resolve_path(None, None), None);
    }

    #[test]
    fn a_rustyfiles_settings_file_yields_the_same_look_as_its_look_json() {
        let text = "accent_color = \"#0078D4\"\nbackdrop = \"glass\"\nhg_frost = 78\nhg_tint = 81\nhg_refraction = 67\nhg_saturation = 62\nhg_surface = 50\nlanguage = \"system\"\ntheme = \"dark\"\n\n[columns]\ntheme = \"light\"\n";
        let f = legacy_look(text, true);
        assert_eq!(f.theme.as_deref(), Some("dark"));
        assert_eq!(f.material.as_deref(), Some("glass"));
        assert_eq!(f.accent.as_deref(), Some("#0078D4"));
        let r = resolve(&f, 26100);
        assert!(r.glass);
        assert!(r.dark);
        assert_eq!(r.accent_base, 0x0078D4);
        assert_eq!(r.hg, [78, 81, 67, 62, 50]);
        assert_eq!(r.material, WindowBackgroundAppearance::Blurred);
        // system theme follows Windows, and a value outside 0..=100 is cut
        let sys = legacy_look("theme = \"system\"\nhg_tint = 200\nhg_frost = -4\n", false);
        assert_eq!(sys.theme.as_deref(), Some("light"));
        let glass = sys.glass.unwrap();
        assert_eq!(glass.tint, Some(100));
        assert_eq!(glass.frost, Some(0));
        // junk is skipped, a good value beside it kept
        let junk = legacy_look("hg_tint = \"wide\"\ntheme = dark\n", true);
        assert_eq!(junk.glass, None);
        assert_eq!(junk.theme, None);
    }

    #[test]
    fn the_legacy_path_needs_appdata() {
        assert_eq!(
            legacy_path(Some(Path::new(r"C:\Users\me\AppData\Roaming"))),
            Some(PathBuf::from(r"C:\Users\me\AppData\Roaming\rustyfiles\settings.toml"))
        );
        assert_eq!(legacy_path(None), None);
    }

    #[test]
    fn without_a_look_file_the_theme_argument_and_system_decide() {
        let s = Settings::default();
        let dark = fallback(None, true, &s, 26100);
        assert!(dark.dark);
        assert_eq!(dark.material, WindowBackgroundAppearance::MicaBackdrop);
        let light = fallback(Some("light"), true, &s, 19045);
        assert!(!light.dark);
        assert_eq!(light.material, WindowBackgroundAppearance::Opaque);
        assert_eq!(light.palette.window_bg.a, 1.0);
        let forced = fallback(Some("dark"), false, &s, 19045);
        assert!(forced.dark);
    }

    #[test]
    fn the_studio_theme_setting_picks_dark_light_or_glass() {
        let mut s = Settings::default();
        // The default setting is `system`: Windows' light/dark decides, as before.
        assert!(fallback(None, true, &s, 26100).dark);
        assert!(!fallback(None, false, &s, 26100).dark);
        // An explicit setting wins over Windows, and --theme still wins over the setting.
        s.theme = "light".into();
        assert!(!fallback(None, true, &s, 26100).dark);
        assert!(fallback(Some("dark"), true, &s, 26100).dark);
        s.theme = "dark".into();
        assert!(fallback(None, false, &s, 26100).dark);
        // Glass: the dark palette over HyperGlass, Acrylic as the fallback material.
        s.theme = "glass".into();
        let r = fallback(None, false, &s, 26100);
        assert!(r.glass);
        assert!(r.dark);
        assert_eq!(r.material, WindowBackgroundAppearance::Blurred);
        assert_eq!(r.hg, DEFAULT_HG);
        let w10 = fallback(None, false, &s, 19045);
        assert!(w10.glass, "HyperGlass still attaches on Windows 10 over Acrylic");
    }
}
