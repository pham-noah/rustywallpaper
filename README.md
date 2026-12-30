<p align="center">
  <b>English</b> ·
  <a href="README.zh-CN.md">简体中文</a> ·
  <a href="README.zh-TW.md">繁體中文</a> ·
  <a href="README.ja.md">日本語</a> ·
  <a href="README.de.md">Deutsch</a> ·
  <a href="README.hi.md">हिंदी</a> ·
  <a href="README.ml.md">മലയാളം</a> ·
  <a href="README.gu.md">ગુજરાતી</a> ·
  <a href="README.es.md">Español</a> ·
  <a href="README.fr.md">Français</a> ·
  <a href="README.pt-BR.md">Português (Brasil)</a> ·
  <a href="README.ru.md">Русский</a> ·
  <a href="README.tr.md">Türkçe</a>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets-logo/rustywallpaper-lockup-for-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="assets-logo/rustywallpaper-lockup-for-light.svg">
    <img src="assets-logo/rustywallpaper-lockup-for-light.svg" alt="RustyWallpaper" width="560">
  </picture>
</p>

<p align="center">
  <b>Live wallpapers for Windows 10 and 11, built from scratch in Rust.</b><br>
  Video, still images, GIFs, web pages and Wallpaper Engine scenes behind your desktop icons.<br>
  A studio for every display, 31 desktop widgets and a live look at what the engine is doing.
</p>

<table align="center">
  <tr>
    <td align="center" width="25%"><h3>272 MB</h3>private memory for 4K video on three displays<br><sub>frame-rust 2.3.3: 1,877 MB</sub></td>
    <td align="center" width="25%"><h3>31</h3>desktop widgets<br><sub>clocks, world time, equalizer, system stats</sub></td>
    <td align="center" width="25%"><h3>14</h3>studio languages<br><sub>Turkish, German, Ukrainian, Hindi, Malayalam, Gujarati and more</sub></td>
    <td align="center" width="25%"><h3>5</h3>wallpaper kinds<br><sub>video, image, GIF, web page, scene</sub></td>
  </tr>
</table>

<p align="center">
  <a href="https://github.com/pham-noah/rustywallpaper/releases/latest"><img src="https://img.shields.io/github/v/release/pham-noah/rustywallpaper?style=for-the-badge&logo=github&color=3F8FE8" alt="Latest release"></a>
  <img src="https://img.shields.io/badge/Windows-10%20%7C%2011-0078D4?style=for-the-badge&logo=windows11&logoColor=white" alt="Windows 10 and 11">
  <img src="https://img.shields.io/badge/Rust-native-171717?style=for-the-badge&logo=rust&logoColor=white" alt="Rust">
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-2EA44F?style=for-the-badge" alt="MIT License"></a>
  <a href="https://discord.gg/tz42eZyNtD"><img src="https://img.shields.io/badge/Discord-join-5865F2?style=for-the-badge&logo=discord&logoColor=white" alt="Join the Discord"></a>
  <a href="https://rustyard.store/apps/rustywallpaper/"><img src="https://rustyard.store/badge.svg" alt="Listed on Rustyard" height="28"></a>
</p>

<p align="center">
  <a href="https://github.com/pham-noah/rustywallpaper/releases/download/v0.6.3/rustywallpaper-0.6.3-setup-x64.exe"><img src="https://img.shields.io/badge/Download_for_Windows-3F8FE8?style=for-the-badge&logo=windows11&logoColor=white" alt="Download the installer"></a>
  <a href="https://github.com/pham-noah/rustywallpaper/releases/download/v0.6.3/rustywallpaper-0.6.3-x64.zip"><img src="https://img.shields.io/badge/Portable_zip-232326?style=for-the-badge" alt="Download the portable zip"></a>
</p>

<p align="center">
  <img src="docs/screenshots/studio-installed.png" alt="RustyWallpaper studio: the installed wallpaper library, the active video wallpaper and its inspector" width="100%">
</p>

<p align="center">
  <a href="#install"><b>Install</b></a> ·
  <a href="#what-it-does"><b>What it does</b></a> ·
  <a href="#screenshots"><b>Screenshots</b></a> ·
  <a href="#benchmarks"><b>Benchmarks</b></a> ·
  <a href="#under-the-hood"><b>Under the hood</b></a> ·
  <a href="#update-log"><b>Update log</b></a> ·
  <a href="#build"><b>Build</b></a>
</p>

## Install

> **Needs:** Windows 10 (version 2004 or newer) or Windows 11, x64, and a Direct3D 11 GPU. Web wallpapers use WebView2.

Download from the [v0.6.3 release](https://github.com/pham-noah/rustywallpaper/releases/tag/v0.6.3):

| [Installer](https://github.com/pham-noah/rustywallpaper/releases/download/v0.6.3/rustywallpaper-0.6.3-setup-x64.exe) | [Portable zip](https://github.com/pham-noah/rustywallpaper/releases/download/v0.6.3/rustywallpaper-0.6.3-x64.zip) |
|---|---|
| `rustywallpaper-0.6.3-setup-x64.exe` | `rustywallpaper-0.6.3-x64.zip` |
| Per-user install to `%LOCALAPPDATA%\Programs\RustyWallpaper`, Start menu shortcut, optional desktop icon and an uninstall entry. No administrator rights. | Unzip anywhere and run `rustywallpaper.exe`. Keep `rustywallpaper.exe` and `rustywallpaper-engine.exe` together; the studio starts the engine itself. |

> Your library and settings in `%LOCALAPPDATA%\RustyWallpaper` survive an uninstall. The binaries are not code-signed, so SmartScreen may ask once.

## Highlights

| Wallpapers and scenes | Displays and playlists | Playback controls |
|---|---|---|
| Video, still images, GIFs, web pages and Wallpaper Engine scenes, in one library. Works behind Explorer and in rustyfiles' shell mode. | Per-display wallpapers and playlists, Clone and Span layouts, a monitor map, and a wallpaper picker on <kbd>Win</kbd>+<kbd>T</kbd> from anywhere. | 31 desktop widgets, 4 fit modes, transitions, speed, audio, frame cap, pause rules, day/night wallpaper and accent colour. |

- **A studio that shows the state.** The title bar pill says which wallpaper is live and why it is paused. Hover it to see each display.
- **Keyboard.** <kbd>Ctrl</kbd>+<kbd>K</kbd>, <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>P</kbd> or <kbd>F1</kbd> opens the command palette; <kbd>Win</kbd>+<kbd>T</kbd> opens the full-screen wallpaper picker.
- **A performance page with real numbers.** Live engine CPU (% of one core), memory, present rate, decoder count and uptime, with a one-minute trace and the preset this PC can handle.
- **Lighter copies for heavy video.** Make a smaller ffmpeg copy, play it in place of the original and keep the original untouched.
- **Scenes that are really editable.** Wallpaper Engine `.pkg` scenes run with their layers, effects, particles and scripts; scene user properties are edited in the Inspector.
- **Memory on 4K video.** A 4K video on three displays uses 272–273 MB private memory here against 1,877 MB for frame-rust's libmpv pipeline; see [Benchmarks](#benchmarks).
- **More controls.** Auto-pause rules, battery and remote-session rules, day/night schedules, playlist shuffle and loop, export and import a setup file.

## Screenshots

| Widgets | Displays |
|:---:|:---:|
| <img src="docs/screenshots/studio-widgets.png" alt="Widgets page: active desktop widgets and live previews" width="100%"> | <img src="docs/screenshots/studio-displays.png" alt="Displays page: monitor map and per-display wallpaper cards" width="100%"> |
| **31 widgets:** clocks, world time, equalizer cards, layout editor and live previews. | **Every monitor on its own:** map the layout, assign a wallpaper per display, then drag wallpapers onto the map. |
| **Preferences** | **Performance** |
| <img src="docs/screenshots/studio-preferences.png" alt="Preferences page: appearance, playback and lighter copies" width="100%"> | <img src="docs/screenshots/studio-performance.png" alt="Performance page: live engine trend and playback presets" width="100%"> |
| Accent colour, font, text size, animations, transitions, playback and lighter copies. | Live CPU and memory trace, quality presets, frame rate, render size and the quality governor. |

## What it does

- **Choose wallpapers.** Video, still images, GIFs, web pages, Shadertoy-style shaders and Wallpaper Engine `.pkg` scenes. Add them with **+ Add** or drop files or folders on the window; they stay in `%LOCALAPPDATA%\RustyWallpaper\library`. A shader can follow the sound (`#iChannel0 "audio"`) or read a helper shader next to it (`#iChannel0 "file://water.glsl"`).
- **Apply and arrange.** Put the selected wallpaper on screen with **Apply**. Each display can have its own wallpaper or playlist, with **Clone** and **Span** modes too.
- **Tune playback.** Fit, fill, stretch and centre; playback speed; crossfade or circle-reveal transitions; five visual adjustments; audio; frame rate cap; pause rules; day/night wallpaper; accent colour.
- **Use widgets.** 31 desktop widgets, including clocks, world time and an equalizer. Choose the shared layout or a wallpaper's own, then edit a widget's preview and position.
- **Match Windows.** Two optional switches under Preferences → Desktop → Show on desktop keep the Windows desktop background and the lock screen on the static frame of the wallpaper you are playing.
- **Control from the keyboard.** <kbd>Ctrl</kbd>+<kbd>K</kbd>, <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>P</kbd> or <kbd>F1</kbd> opens the command palette: type a wallpaper's name and press <kbd>Enter</kbd> to apply it, or pick a studio command such as **Go to Preferences** or **Mute / unmute sounds**. <kbd>Win</kbd>+<kbd>T</kbd> opens the wallpaper picker anywhere.
- **Performance.** The page opens with a live cost card: engine CPU (% of one core) over the last minute, present rate, memory, decoders and uptime, with the quality preset this PC supports.
- **Lighter copies.** Make a lighter ffmpeg copy for oversized videos and play that instead.
- **Undo mistakes.** Deleting or clearing a playlist, removing a playlist item and Reset defaults leave a six-second Undo toast.
- **Keep a setup portable.** Assign wallpapers, save a playlist, export a setup file and import it on another PC.
- **Update itself.** A standalone copy checks for a newer release at start and installs it on its own; copies installed through RustyFiles update through RustyFiles. Every release is listed in [CHANGELOG.md](CHANGELOG.md).

<details>
<summary><b>Every feature in detail</b></summary>

**Wallpapers.** Video files, still images and GIFs; web pages (`.html` or a folder with a `project.json` of type `web`); Wallpaper Engine scenes (a `.pkg` archive or a scene folder). Every entry in the library carries a kind badge and shows its size on hover.

**Displays and playlists.** Each display gets its own wallpaper or playlist; **Clone** fills every display with one wallpaper and **Span** stretches one across them. The Displays page maps every monitor and lists the wallpaper cards; drag a card onto a monitor to give it that wallpaper. Playlists play in order or shuffled.

**Playback.** Fit modes fill, fit, stretch and centre; speed; crossfade or circle-reveal transitions and their length; five visual adjustments (brightness, contrast, saturation, hue, sharpness); audio volume and mute; frame rate cap; pause rules for a fullscreen app, a focused app, a covered display, battery power, a remote session and a day/night schedule.

**Widgets.** 31 desktop widgets, including clocks, world time, an equalizer and system stats. Choose the shared layout or a wallpaper's own, edit the selected widget's properties with a live preview beside the editor, drag its position and lock them in place.

**Performance.** A live cost card shows engine CPU as a share of one core sampled every 2 s over the last minute, private memory against this PC's total, present rate, decoder count, uptime and the quality preset this PC's tier supports.

**Command palette.** <kbd>Ctrl</kbd>+<kbd>K</kbd>, <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>P</kbd> or <kbd>F1</kbd> opens it. Type to filter wallpapers and commands: every page, Apply, pause, mute, restore desktop, refresh library, library folder, add wallpaper, fit modes, the animation setting and reset preferences. Arrow keys move, <kbd>Enter</kbd> runs the row, <kbd>Esc</kbd> closes.

**Lighter copies.** Make a smaller ffmpeg copy of an oversized video with a preset or custom settings, play it in place of the original and keep the original untouched. The encode runs at below-normal priority on half the cores and asks first when asked.

**Scenes and web.** The selected scene or web project lists its `project.json` properties in the Inspector (switches, choices, text, colours, sliders). Edits are saved in `web-props.json` and sent to the engine. Web and scene wallpapers pause while windows cover them.

**Setup files.** Export writes settings, widget profiles, playlists, favourites and the library list to one JSON file; Import loads them back and reports media that is missing.

**Diagnostics.** `studio.log`, `crash.log` and `glass.log` sit in `%LOCALAPPDATA%\RustyWallpaper`; Preferences has **Open log folder**, and the repository carries bug and feature issue forms.

</details>

### New in 0.6.3

- A standalone copy now updates itself: at start it checks for a newer release and installs it. Preferences → Updates turns that off; copies installed through RustyFiles update through RustyFiles.
- Web wallpapers can seek: video and audio inside a page answer Range requests, and mouse wheel turns reach the page under the pointer.
- The Preferences pages fold into sections that remember whether they were open, a Theme setting picks System, Dark, Light or Glass, and buttons press in when clicked.
- An empty library offers Browse Workshop, the download sites and Open library folder, and the studio reopens on the page you left.
- Ctrl+, opens Preferences, Ctrl+F focuses the search on the page in front, and the arrow keys with Enter pick a wallpaper.
- Removing a wallpaper from the library leaves an Undo toast; the removed files stay until it closes.
- Scene fixes: 3D models draw see-through parts after solid ones, text sits where Wallpaper Engine puts it, `systemfont_<family>` loads an installed font, and particles follow Wallpaper Engine's trail and size defaults.
- An OLED on-time limit pauses the wallpaper after the daily hours you set.
- Simplified Chinese wording rewritten throughout.

### New in 0.6.2

- Playback speeds with two decimals like 0.95 apply again instead of failing as an unknown engine command.
- Span and Per Display survive an Apply or a mode click while the engine is stopped: the studio now sends its display mode with every wallpaper.
- When the engine refuses a wallpaper, its reason shows as a toast instead of nothing happening.
- Korean is a studio language now.
- Ctrl+Alt+W is no longer registered always, so AltGr+W types `?` again on ABNT2 and other AltGr layouts. Win+T opens the selector; another shortcut can be set under Preferences → Hotkeys.
- The tab count picks an installed monospace font (Cascadia Mono or Consolas).

### New in 0.6.1

- Clear cache under Preferences → Advanced settings → Diagnostics removes cached posters, Store previews, Workshop thumbnails and the old App Wheel files. Updates from earlier versions offer to clear the wheel files once.
- Two optional switches under Preferences → Desktop → Show on desktop keep the Windows desktop background and the lock screen on the static frame of the wallpaper you are playing.
- Pick a new app icon in Preferences: four designs, six colours, or your own image.
- The Store searches NASA, Wikimedia Commons and Openverse at the same time, with previews that load and installs that work.
- The Workshop grid appears first and fills in thumbnails in the background; subscribed items in your library get an Apply button.
- The ffmpeg download is checked against gyan.dev's published SHA-256 before anything runs.

### New in 0.6.0

- The built-in Store browses and installs wallpapers without leaving the studio.
- Scene options cover the full Wallpaper Engine set, including HDR bloom, height fog and per-bone puppet physics. The inspector edits bloom, fog, wind, gravity and camera settings for a scene.
- Scene and web properties show every `project.json` property, and edits go straight to the running wallpaper.
- Workshop items already in the Steam library show creator, tags, last update and removed state, refreshed on demand.
- HUD settings sit above the live stats so clicks register reliably; switch tracks no longer swallow their own clicks.
- Quitting from the tray stops the engine as well.
- The App Wheel is gone and ffmpeg can be installed from Preferences.

### New in 0.5.3

- Preferences has a category rail in the RustyFiles style: Appearance, Playback, Desktop, Automation, Advanced settings and About, each with pages and cards. The search box in the rail finds a setting by its name or description and jumps to the card.
- Performance shows only the numbers, the charts and the live cost. The playback dials moved to Preferences > Playback > Frame rate, size and memory, and the when-to-pause rules to Preferences > Pause.
- The Displays page scrolls to its lower controls again.
- Dragging a wallpaper onto a display highlights the display under the pointer, and a wallpaper never shown before applies on the first drop.

### New in 0.5.2

- The whole studio speaks 12 languages: Turkish, German, Spanish, French, Brazilian Portuguese, Russian, Simplified and Traditional Chinese, Japanese, Hindi, Malayalam and Gujarati. It follows `look.json`'s `language`, then `--lang`, then Windows; unknown languages fall back to English.
- The studio follows rustyfiles' `look.json`: theme and colours, accent, font and text size, language, window material and HyperGlass. Without a file it still reads an older RustyFiles `settings.toml`. Windows 10 2004 and newer is supported, with a solid window where Mica is not available.
- Web and scene wallpapers pause while windows cover them, and a fully covered output advances no frames. Visible monitors in one renderer share a decode and a single advance.
- The selected glass tab gets a clearer lens and sits flat when the window is maximized.
- Lighter copies encode at below-normal priority on half the cores, and a confirm appears before a copy is made when asked.
- Live cost reports the engine's own CPU and private memory as a share of this PC, with total RAM and core count.
- Diagnostics: `studio.log`, `crash.log` and `glass.log`, an Open log folder button, and GitHub bug and feature forms.
- Windows 10 classic shell detection is fixed, so a Progman that lost its DefView still counts as the shell.
- The README has a new front page with a logo, screenshots and highlights, translated into all 12 languages.

### New in 0.5.1

- The title bar pill says why the wallpaper is paused ("Paused · fullscreen on this display", "Paused · paused by app rule") and lists each display on hover.
- Library tiles wear a kind badge (Video, Scene, Web, GIF, Image) with the file's size on hover.
- **Ctrl+K** opens the command palette beside **Ctrl+Shift+P**; typing a wallpaper's name lists it and Enter applies it. Adds Go to Displays and Mute / unmute sounds.
- Deleting or clearing a playlist, removing a playlist item and Reset defaults leave a toast with an Undo for six seconds.
- On the Displays page the Wallpapers card above the map is draggable: drop a wallpaper on a monitor to give it that display.
- Performance opens with a Live cost card: the engine's own CPU sampled every 2 s as a bar trace over the last minute, and the quality preset this PC's tier supports with one click.
- An empty library invites a drop instead of going blank.

## Benchmarks

Measured 2026-12-25 on this machine: **i7-7700K, GTX 1080, 16 GB RAM, three displays spanning 5040×1920**. Each run settled before a 10 s sample. CPU is the share of one core; memory is private bytes.

| Workload, three outputs | RustyWallpaper CPU | RustyWallpaper private MB | frame-rust 2.3.3 CPU | frame-rust private MB |
|---|--:|--:|--:|--:|
| 4K video | **12.0 / 12.4%** | **272 / 273** | 16.9% | 1,877 |
| Animated 2-layer `.pkg` scene | 2.7 / 2.7% | 157 | 1.4 / 1.6% | 149 |
| Static 2-layer `.pkg` scene | 0.4 / 0.6% | 147 | 0.0 / 0.3% | 145 |

- Two runs each. The frame-rust video row uses its bundled `libmpv-2.dll` (libmpv 2.7), backend `gpu-next-zero-copy`, hardware decode on all three outputs.
- Both park a still scene after its first frame: one paint, GPU idle, working set trimmed, then nothing until something changes. frame-tools waits for events; this engine wakes twice a second to look.

<details>
<summary><b>Every measurement, and how it was taken</b></summary>

Same scenes, working set against private memory (30 fps, 3 outputs):

| Program | Working set MB | Private MB |
|---|---:|---:|
| RustyWallpaper engine, animated `.pkg` | 19 / 20 | 157 |
| RustyWallpaper engine, static `.pkg` | 4.6 | 147 |
| frame-rust 2.3.3 `frame-tools run-scene`, animated `.pkg` | 20 / 20 | 149 |
| frame-rust 2.3.3 `frame-tools run-scene`, static `.pkg` | 2 / 4 | 145 |

Real Wallpaper Engine scene: "Stray Feline" (Workshop 3085606089: 13 layers, 2 effects, 2 particle systems, 1 puppet, 8 scripts), 30 fps, 70 s settled, then 5 samples of 8 s, median (range):

| Program | Displays (resolution) | CPU (% of one core) | Working set MB | Private MB |
|---|---|---:|---:|---:|
| frame-rust 2.3.3 `frame-tools run-scene` | 1 (1920×1080) | 6.2 (1.4-12.6) | 45-46 | 254 |
| RustyWallpaper engine | 1 (1920×1080) | 8.3 (3.9-14.2) | 26-29 | 260 |
| frame-rust 2.3.3 `frame-tools run-scene` | 3 (5040×1920) | 7.4 (5.2-10.3) | 68 | 289 |
| RustyWallpaper engine | 3 (5040×1920) | 6.2 (3.7-11.2) | 37-43 | 290-294 |

- Both cover every display by default. The single-display rows use each engine's own setting: frame-rust `--monitor`, this engine `behavior.only_output` = `"primary"` (the studio's single-output option, which also takes a display's stable identity). Unmatched names fall back to all outputs. frame-tools ran with `--fps 30 --no-pause --mute`, this engine at its default 30 fps.
- The settled wait matters for working set: this engine trims it after startup and then every 60 s, so a sample taken 12 s after launch reads its pre-trim working set (191-195 MB on three displays) rather than its steady 37-40 MB.
- CPU ranges are wide and overlap; the gaps between the two engines are inside the run-to-run spread of this scene. Private memory is close: after the first frame of a new scene this engine collects its script garbage and trims the working set (as frame-tools does at load). That moved the three-display figure from 299-301 MB to 290-294 MB against frame-tools' 289-294 MB; the single-display figure did not move (259 before and after), so treat the three-display gain as small. One display: 260 MB against frame-tools' 254.
- Wallpaper Engine itself (`wallpaper64.exe`) is not installed here, so its row cannot be measured. frame-rust's README puts the same scene on a Ryzen 9 8945H / Radeon 780M at 1080p30 (another machine) at 44.9 MB working set / 226.0 MB private for frame-rust and 202.3 / 308.6 MB for Wallpaper Engine.

</details>

## Use

- **Add wallpapers** with **+ Add** or by dropping files or folders on the window.
- **Apply** puts the selected wallpaper on screen. Each display can have its own wallpaper or a playlist; Clone and Span modes work too.
- <kbd>Win</kbd>+<kbd>T</kbd> opens the full-screen wallpaper picker from anywhere. The tray icon brings the studio back.
- **Preferences:** crossfade or circle-reveal transition, speed, fit, five visual adjustments, audio, fps cap and pause rules, day/night wallpaper, accent colour, startup and updates.
- **Extras:** 31 desktop widgets, scene user properties edited in the Inspector, an ffmpeg "light" copy for oversized videos, quality presets and live counters on the Performance page.
- **Updates:** a standalone copy checks at start and installs a newer release without asking (Preferences → Updates turns that off). A copy installed through RustyFiles is updated by RustyFiles. `update.log` in `%LOCALAPPDATA%\RustyWallpaper` records each install attempt.

## Limits

- The Workshop page lists, searches and previews items, but subscribing and downloading stays in Steam; sharing a setup means sending the media files with an exported setup file.
- Shader files (`.glsl`, `.frag`) need a Shadertoy `mainImage` function and get `iResolution`, `iTime`, `iTimeDelta`, `iFrame`, `iFrameRate`, `iMouse` and `iDate`. `iChannel0` to `iChannel3` can read the sound or a helper shader; pictures, video, cube maps and the raw sound wave do not work yet.
- App-type Wallpaper Engine projects do not run; web and scene projects do.
- Built and tested on Windows 11 x64. On Windows 10 the studio falls back to the Solid look and has not been run on real Windows 10 hardware yet.

## Under the hood

<details>
<summary><b>Keyboard</b></summary>

| Keys | Action |
|---|---|
| <kbd>Win</kbd>+<kbd>T</kbd> | Wallpaper selector, from anywhere. Another shortcut can be set under Preferences → Hotkeys |
| <kbd>Ctrl</kbd>+<kbd>K</kbd>, <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>P</kbd> or <kbd>F1</kbd> | Command palette (wallpapers and studio commands) |
| <kbd>/</kbd> | Focus the library search (outside a text field) |
| <kbd>Space</kbd> | Pause or resume the playing wallpaper (outside a text field) |
| <kbd>Esc</kbd> | Close the palette, a menu or a dialog, and clear the search field |
| <kbd>↑</kbd> <kbd>↓</kbd> <kbd>Enter</kbd> | Move and choose in the command palette |

</details>

<details>
<summary><b>Project layout</b></summary>

| Path | What it holds |
|---|---|
| `src/` | The studio: the GPUI window (`studio.rs`), pages and controls (`ui/`), the 13 UI translations (`i18n.rs`, `i18n/`), the `look.json` reader and the engine client |
| `vendor/rustywall/` | The engine: `runtime/` controller, `core/` shared rules (fit, pause, playlists, widgets), `win/` desktop host and probes, `media/` Media Foundation decoder and D3D11 presenter |
| `vendor/frame-rust/` | Vendored crates for scenes and web wallpapers: `scene`, `render`, `script`, `audio`, `pkg`, `web` |
| `tools/`, `installer/` | `package_addon.py` builds the release zip; `make_installer.py` and `rustywallpaper.iss` build the setup exe |
| `release/identity.json` | Repository and update-check URLs compiled into the engine |

</details>

<details>
<summary><b>Environment variables</b></summary>

| Variable | Effect |
|---|---|
| `RUSTYFILES_LOOK` | Path of the `look.json` to follow; rustyfiles sets it when it launches the add-on |
| `RUSTYWALLPAPER_ENGINE` | Path of the engine exe the studio starts (default: beside the studio exe) |
| `RW_PAGE` | Page the studio opens on: `0` Installed, `1` Playlists, `2` Preferences, `3` Performance |
| `RW_DEBUG` | Debug logging: per-frame timings from the engine and extra lines in `studio.log` |
| `RUST_LOG` | Log filter for the studio (`off`, `error`, `warn`, `info`, `debug`, `trace`) |
| `RUSTYFILES_GLASS_STATS` | HyperGlass statistics lines (also turns debug logging on) |
| `RW_STUDIO_ALLOW_MULTI` | Allow a second studio process |

</details>

<details>
<summary><b>How it is made</b></summary>

The studio is a Rust program drawn with GPUI through gpui-kit. The engine is a separate Rust program that the studio starts and drives over a local pipe. GitHub Actions builds both binaries and runs the core tests and the web host tests on every push; a tag builds the zip and the installer and attaches them to the release.

The benchmarks are runs measured on the one machine named above. The frame-rust rows come from frame-rust's own `frame-tools` binary on the same box; the Wallpaper Engine row is quoted from frame-rust's README, as the Benchmarks note says.

</details>

## Status

0.6.3 is the current release. Built and tested on Windows 11 x64; on Windows 10 the studio falls back to a solid window and has not been run on Windows 10 hardware yet. Bug reports and pull requests are welcome. Release history is in the update log below and in [CHANGELOG.md](CHANGELOG.md).

## Update log

<details>
<summary><b>Every release, newest first</b></summary>

**0.6.3 - 2026-12-30**

- A standalone copy now updates itself: at start it checks for a newer release and installs it. Preferences → Updates turns that off; copies installed through RustyFiles update through RustyFiles.
- Web wallpapers can seek: video and audio inside a page answer Range requests, and mouse wheel turns reach the page under the pointer.
- The Preferences pages fold into sections that remember whether they were open, a Theme setting picks System, Dark, Light or Glass, and buttons press in when clicked.
- An empty library offers Browse Workshop, the download sites and Open library folder, and the studio reopens on the page you left.
- Ctrl+, opens Preferences, Ctrl+F focuses the search on the page in front, and the arrow keys with Enter pick a wallpaper.
- Removing a wallpaper from the library leaves an Undo toast; the removed files stay until it closes.
- Scene fixes: 3D models draw see-through parts after solid ones, text sits where Wallpaper Engine puts it, `systemfont_<family>` loads an installed font, and particles follow Wallpaper Engine's trail and size defaults.
- An OLED on-time limit pauses the wallpaper after the daily hours you set.
- Simplified Chinese wording rewritten throughout.

**0.6.2 - 2026-12-28**

- Playback speeds with two decimals like 0.95 apply again instead of failing as an unknown engine command.
- Span and Per Display survive an Apply or a mode click while the engine is stopped: the studio now sends its display mode with every wallpaper.
- When the engine refuses a wallpaper, its reason shows as a toast instead of nothing happening.
- Korean is a studio language now.
- Ctrl+Alt+W is no longer registered always, so AltGr+W types `?` again on ABNT2 and other AltGr layouts. Win+T opens the selector; another shortcut can be set under Preferences → Hotkeys.
- The tab count picks an installed monospace font (Cascadia Mono or Consolas).

**0.6.1 - 2026-12-27**

- Clear cache under Preferences → Advanced settings → Diagnostics removes cached posters, Store previews, Workshop thumbnails and the old App Wheel files. Updates from earlier versions offer to clear the wheel files once.
- Two optional switches under Preferences → Desktop → Show on desktop keep the Windows desktop background and the lock screen on the static frame of the wallpaper you are playing.
- Pick a new app icon in Preferences: four designs, six colours, or your own image.
- The Store searches NASA, Wikimedia Commons and Openverse at the same time, with previews that load and installs that work.
- The Workshop grid appears first and fills in thumbnails in the background; subscribed items in your library get an Apply button.
- The ffmpeg download is checked against gyan.dev's published SHA-256 before anything runs.

**0.6.0 - 2026-12-26**

- The built-in Store browses and installs wallpapers without leaving the studio.
- Scene options cover the full Wallpaper Engine set, including HDR bloom, height fog and per-bone puppet physics. The inspector edits bloom, fog, wind, gravity and camera settings for a scene.
- Scene and web properties show every `project.json` property, and edits go straight to the running wallpaper.
- Workshop items already in the Steam library show creator, tags, last update and removed state, refreshed on demand.
- HUD settings sit above the live stats so clicks register reliably; switch tracks no longer swallow their own clicks.
- Quitting from the tray stops the engine as well.
- The App Wheel is gone and ffmpeg can be installed from Preferences.

**0.5.3 - 2026-12-25**

- Preferences has a category rail in the RustyFiles style: Appearance, Playback, Desktop, Automation, Advanced settings and About, each with pages and cards. The search box in the rail finds a setting by its name or description and jumps to the card.
- Performance shows only the numbers, the charts and the live cost. The playback dials moved to Preferences > Playback > Frame rate, size and memory, and the when-to-pause rules to Preferences > Pause.
- The Displays page scrolls to its lower controls again.
- Dragging a wallpaper onto a display highlights the display under the pointer, and a wallpaper never shown before applies on the first drop.

**0.5.2 - 2026-12-25**

- The whole studio speaks 12 languages: Turkish, German, Spanish, French, Brazilian Portuguese, Russian, Simplified and Traditional Chinese, Japanese, Hindi, Malayalam and Gujarati. It follows `look.json`'s `language`, then `--lang`, then Windows; unknown languages fall back to English.
- The studio follows rustyfiles' `look.json`: theme and colours, accent, font and text size, language, window material and HyperGlass. Without a file it still reads an older RustyFiles `settings.toml`. Windows 10 2004 and newer is supported, with a solid window where Mica is not available.
- Web and scene wallpapers pause while windows cover them, and a fully covered output advances no frames. Visible monitors in one renderer share a decode and a single advance.
- The selected glass tab gets a clearer lens and sits flat when the window is maximized.
- Lighter copies encode at below-normal priority on half the cores, and a confirm appears before a copy is made when asked.
- Live cost reports the engine's own CPU and private memory as a share of this PC, with total RAM and core count.
- Diagnostics: `studio.log`, `crash.log` and `glass.log`, an Open log folder button, and GitHub bug and feature forms.
- Windows 10 classic shell detection is fixed, so a Progman that lost its DefView still counts as the shell.
- The README has a new front page with a logo, screenshots and highlights, translated into all 12 languages.

**0.5.1 - 2026-12-23**

- The title bar pill says why the wallpaper is paused ("Paused · fullscreen on this display", "Paused · paused by app rule") and lists each display on hover.
- Library tiles wear a kind badge (Video, Scene, Web, GIF, Image) with the file's size on hover.
- **Ctrl+K** opens the command palette beside **Ctrl+Shift+P**; typing a wallpaper's name lists it and Enter applies it. Adds Go to Displays and Mute / unmute sounds.
- Deleting or clearing a playlist, removing a playlist item and Reset defaults leave a toast with an Undo for six seconds.
- On the Displays page the Wallpapers card above the map is draggable: drop a wallpaper on a monitor to give it that display.
- Performance opens with a Live cost card: the engine's own CPU sampled every 2 s as a bar trace over the last minute, and the quality preset this PC's tier supports with one click.
- An empty library invites a drop instead of going blank.

**0.5.0 - 2026-12-23**

First public release.

- Video, image, GIF, web page and scene wallpapers, one shared decoder per file across outputs, fade and circle-reveal transitions.
- Scenes: SceneScript, live user properties, WASAPI audio spectrum, the system media feed and cursor tracking.
- Studio on gpui-kit with the rustyfiles palette and glass, widgets, playlists, tray, global hotkey and Lighten video copies.
- Update check against this repository (check only at that time; the download and install half arrived later).

</details>

## Build

```
cargo build --release
```

Produces `rustywallpaper.exe` (studio, the root package) and `rustywallpaper-engine.exe` (`rustywallpaper-runtime`). `python tools/make_installer.py --version 0.6.3` builds the setup exe from those two binaries (needs Inno Setup 6); `python tools/package_addon.py` builds the zip. `--selector`, `--resident`, `--export-setup` and `--import-setup` are the studio's flags; `rustywallpaper-engine.exe --status` prints the build and state and `--help` lists the engine's verbs.

## Community

Questions, ideas, or a wallpaper worth showing off: [join the Discord](https://discord.gg/tz42eZyNtD).

Want to change something yourself? [CONTRIBUTING.md](CONTRIBUTING.md) has the build, the tests and the pull request rules. Using an AI coding agent? Point it at [AGENTS.md](AGENTS.md) first.

## Thanks

[RustyFiles](https://github.com/gelenmedya/rustyfiles) set the look: the palette, the HyperGlass washes and the `look.json` rule. [GPUI](https://gpui.rs) from the Zed editor draws the studio, and [gpui-kit](https://github.com/longbridge/gpui-kit) supplies its controls. The vendored crates from [frame-rust](https://github.com/aliumutidiz/frame-rust) add scenes, SceneScript, scene audio, `.pkg` reading, the wgpu renderer and web wallpapers; their licenses are in `THIRD_PARTY_NOTICES.md`. Built with [windows-rs](https://github.com/microsoft/windows-rs) and other crates listed in the lockfile.

## License

MIT; see `LICENSE`. Ported crates and their licenses are listed in `THIRD_PARTY_NOTICES.md`.
