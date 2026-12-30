# For AI coding agents working on RustyWallpaper

Short rules for a tool that writes code here (and for the person driving it). The human version
is [CONTRIBUTING.md](CONTRIBUTING.md); where the two differ, this file is the stricter one.

## Before you write anything

1. **Work from today's `main`**, not a release zip or an old checkout.
2. **Read the code around the change.** The studio (`src/`) and the vendored engine
   (`vendor/`) are two halves of one product: `rustywallpaper.exe` draws the interface and
   talks to `rustywallpaper-engine.exe` over a named pipe. Say which half a change is in.
3. **Find the cause before the fix**, and say in the pull request what it was.
4. **Try it, or say you did not.** "Compiles and tests pass" is not "works on a desktop". A
   change seen on a real window is merged much sooner than one that only builds.

## Layout

- `src/studio.rs`, `src/ui/`, `src/state.rs`, `src/engine.rs`: the studio window
  (`rustywallpaper.exe`, GPUI through `gpui-kit` and `rf-glass`), its library, settings,
  pages, selector, tray and the pipe to the engine.
- `src/look_file.rs`: follows rustyfiles' `look.json` (theme, colours, accent, font, text
  size, language, material and HyperGlass values) when the add-on runs under rustyfiles.
- `vendor/rustywall/{core,win,media,runtime}`: the engine. Its binary lives in
  `rustywallpaper-runtime` (`rustywallpaper-engine.exe`), not in the root package. Video, stills,
  GIFs, media sessions and the desktop host are here.
- `vendor/frame-rust/{scene,web,audio,pkg,script,render}`: Wallpaper Engine scene support
  and the WebView2 wallpaper host.
- `vendor/` is vendored third-party code. Change it only when the fix must live there, keep
  the change small, and never reformat it (see `THIRD_PARTY_NOTICES.md` and the `ORIGIN.md`
  files).
- `installer/`, `tools/`, `.github/workflows/ci.yml`: packaging and CI. `addons.json` is the
  entry sent to rustyfiles' add-on list; `release/identity.json` carries the update URL.
- User data lives in `%LOCALAPPDATA%\RustyWallpaper` (`settings.json`, `library.json`,
  `state.json`, posters, logs). The library folder is the user's, not the repository's.

## Rules

- **Never run `cargo fmt`** and do not reformat lines you did not change: this tree is
  hand-formatted and a reformatted file cannot be reviewed.
- **One change per commit and per pull request.** No refactoring, renaming or tidying beside
  it. Commit titles are short plain English, under 72 characters.
- **No new dependency** without asking in an issue first. Prefer what the workspace already
  has (`windows`, `image`, `serde_json`, GPUI, `rf-glass`).
- **A new setting is off by default**, gets its default in `src/state.rs` and a switch or
  control where it belongs. Data files are written with `serde_json` and stay compatible
  with older files: read what you know, ignore the rest.
- **Nothing blocks the interface thread.** Disk, process, shell or network work belongs on
  the background executor; the studio polls engine state and files off the paint path.
- **Copy is plain words.** Every string a person reads (labels, toasts, descriptions, docs,
  commit bodies) avoids em-dash asides and slogans. Fixed-width chrome (menus, headers,
  cards) ellipsizes long text and puts the full string in a tooltip. The interface speaks
  English, Turkish, German, Spanish, French, Brazilian Portuguese, Russian, Ukrainian,
  Simplified and Traditional Chinese, Japanese, Korean, Hindi, Malayalam and Gujarati. Every visible string goes
  through `src/i18n.rs` (`t`/`tf`); a raw literal falls back to English and is a bug.
- **Comments say why**, in plain English, with the issue number where there is one, the way
  the code around them does.
- **Keep your own files out of the tree** (screenshots, plans, notes, tool settings).
- **Windows 10 (2004 or newer) and Windows 11, x64, Direct3D 11.** Windows 10 has no Mica:
  `mica`/`mica_alt` fall to the Solid look there, while Acrylic and HyperGlass still work.
  Do not assume a Windows 11-only API without a fallback.
- **Publishing, tags, version bumps, release uploads and `addons.json` updates are the
  maintainer's call.** Do not tag, release or push a live change unless asked.

## Building and trying

The workspace builds both binaries (the engine belongs to `rustywallpaper-runtime`):

```
cargo build --release -p rustywallpaper -p rustywallpaper-runtime
```

The suites CI runs:

```
cargo test -p rustywall-core
cargo test-studio
cargo test --release -p frame-web --lib
```

CI runs the core tests with the `--skip` test argument for
`playback_settings_validation_and_round_trip` (passed after cargo's `--` separator). That test
is a known pre-existing failure: the defaults and the Balanced preset disagree on
`battery_fps_cap` 0 vs 24 and `buffered_frames` 4 vs 2. Do not "fix" it or drop the skip in an
unrelated change.

- The studio's own tests (`cargo test-studio`, e.g. `cargo test-studio store::tests::`) run the
  `studio_logic` integration target in `tests/studio_logic.rs`, over the tested modules without
  `studio.rs`. `[[bin]] test = false` because `studio.rs` glob-imports `gpui_kit::*`, whose
  `test` attribute macro shadows Rust's `#[test]`; the bin's `--test` build expanded every
  unit test through that macro and overflowed rustc's stack (0xc00000fd). CI runs the studio
  tests with `cargo test-studio`.
- **Try it on a real window with its own data**: launch the studio with `LOCALAPPDATA` set to
  an empty folder (it then writes `%LOCALAPPDATA%\RustyWallpaper` there, not the user's), and
  `RW_STUDIO_ALLOW_MULTI=1` to allow a second studio. Close any running studio and engine
  first: there is one engine per user, and the studio talks to it.
- `rustywallpaper-engine.exe --status` prints the engine state and baked version/commit
  without starting it. `--stop`, `--pause` and `--resume` do what they say.
- The version and commit baked into the engine come from `vendor/rustywall/core/build.rs`.
  Cargo reruns it only when `build.rs` or `release/identity.json` changes, so after a commit
  whose hash should show in `--status`, touch that file and rebuild.
- Add a test for logic that can break (parsing, layout math, transitions, file formats).
  Never loosen a test's limit to make it pass.
- **A test fails?** Run it on clean `main` first. If it fails there too, it is not yours:
  say so in the pull request and do not fix, skip or delete it on the way.

## The add-on side

RustyWallpaper is listed as a community add-on in rustyfiles. The list's rules that shape this
repository:

- Release zips and installers are built by this repository's CI from a `vX.Y.Z` tag and
  attached to the release (`.github/workflows/ci.yml`); the list entry pins the zip's SHA-256
  and size. Never upload a hand-built archive over them.
- `rustywallpaper.exe --uninstall` undoes what the program put outside its add-on folder (the
  Start with Windows entry and the engine's startup task). Keep it working.
- Rustyfiles starts the add-on with `--theme <system|light|dark|black> --lang <code>` and
  `RUSTYFILES_LOOK` pointing at `look.json`. A look file wins for the look; without one the
  `--theme` argument and Windows' light/dark decide. Unknown arguments must be accepted
  quietly.

## Pull request text

- Say what was wrong, what changed, and **how you tried it** (Windows version, the steps; a
  screenshot or short GIF for anything visible).
- Say what you did **not** try (for example "not run on a Windows 10 machine").
- Test counts come from the run you just did, not from an earlier draft.
