//! UI language, from rustyfiles' look.json `language` value (or `--lang`, or Windows).
//!
//! English plus fourteen translations: Turkish, German, Spanish, French, Portuguese
//! (Brazil), Russian, Ukrainian, Simplified and Traditional Chinese, Japanese, Korean,
//! Hindi, Malayalam and Gujarati. Unknown languages and strings not in the table fall back to
//! English. Format strings keep their placeholders.

use std::sync::atomic::{AtomicU8, Ordering};

#[path = "i18n/tr.rs"]
mod tr;
#[path = "i18n/de.rs"]
mod de;
#[path = "i18n/es.rs"]
mod es;
#[path = "i18n/fr.rs"]
mod fr;
#[path = "i18n/pt_br.rs"]
mod pt_br;
#[path = "i18n/ru.rs"]
mod ru;
#[path = "i18n/zh_cn.rs"]
mod zh_cn;
#[path = "i18n/zh_tw.rs"]
mod zh_tw;
#[path = "i18n/ja.rs"]
mod ja;
#[path = "i18n/ko.rs"]
mod ko;
#[path = "i18n/hi.rs"]
mod hi;
#[path = "i18n/ml.rs"]
mod ml;
#[path = "i18n/gu.rs"]
mod gu;
#[path = "i18n/uk.rs"]
mod uk;

/// The English strings, sorted so `t` can binary-search them.
static KEYS: [&str; 973] = [
    " (primary)",
    " · Primary",
    " · live",
    " · locked",
    " · not live",
    " · {name}",
    "+ Add",
    "+ New for {name}",
    "1 · Low",
    "10-bit colour: smoother gradients, less banding. Needs 10-bit decode in hardware.",
    "15 FPS · 75% render · least RAM",
    "30 FPS · full render · 2 waiting frames",
    "30 FPS · native picture · 4 waiting frames",
    "4 · Smooth",
    "A window hides the wallpaper anyway, so stop decoding it.",
    "ACTIVE ON DESKTOP · {n}",
    "ANIMATION",
    "About",
    "Accent",
    "Accent colour",
    "Accent colour, UI font and text size.",
    "Acrylic",
    "Adapter domains",
    "Adaptive FPS cap",
    "Adaptive governor",
    "Add",
    "Add a wallpaper on Installed first; it shows up here to drag onto a display.",
    "Add any folder of Wallpaper Engine wallpapers you got outside Steam. One folder per wallpaper, with a project.json inside. It is scanned like your WE library and nothing is copied.",
    "Add folder…",
    "Add item",
    "Add selected",
    "Add starter pack",
    "Add to Favorites",
    "Add wallpaper",
    "Added to Favorites",
    "Adjust",
    "Advanced settings",
    "All",
    "All monitors",
    "All widgets cleared",
    "Already in your library",
    "Ambient color",
    "Amount",
    "Amplitude",
    "Animation tuning: cleaner lines and gradients on cartoons and flat colour scenes.",
    "Animations",
    "Animations and transitions between wallpapers.",
    "Animations: Off",
    "Animations: On",
    "Animations: System",
    "Animations: {name}",
    "Anime Vertical Kanji Banner",
    "App icon",
    "App icon updated",
    "Appearance",
    "Applies immediately.",
    "Apply",
    "Apply selected wallpaper",
    "Apply wallpaper",
    "Applying...",
    "Apps (Name=Path|...)",
    "Apps that keep the wallpaper paused while they are in front. Type a process name, then press Enter or Add.",
    "Apps that pause the wallpaper while they are in front.",
    "Apps that pause the wallpaper, and when the engine pauses itself.",
    "Args (optional)",
    "Ask before making a copy",
    "Asking the engine…",
    "At a glance",
    "Attention needed",
    "Audio Responsive",
    "Audio · Remove drops the sound track from the copy",
    "Aurora",
    "Auto",
    "Auto (this PC)",
    "Auto Ink",
    "Auto follows this PC's weather. Or pick a city.",
    "Auto lowers size and frame rate only when the GPU is loaded. Quality keeps full size. Eco favours battery.",
    "Auto matches the wallpaper. Glass, Nothing, Clear and Obsidian set the backing.",
    "Auto picks ink that reads on the surface.",
    "Automation",
    "Avoid widgets",
    "BEHAVIOR",
    "Background color",
    "Backup",
    "Badge Note",
    "Balanced",
    "Banner City Label",
    "Bar Label",
    "Bar Mode",
    "Battery Saver",
    "Battery charge ring & Bluetooth levels",
    "Behavior",
    "Bloom",
    "Blur",
    "Bottom Center",
    "Bottom Left",
    "Bottom R",
    "Bottom Right",
    "Brand mark, selection and Apply follow instantly.",
    "Brightness",
    "CATALOG · CLICK TO ADD",
    "CORNER RADIUS",
    "CPU load",
    "CPU unit",
    "CPU, RAM & GPU circular bezel gauges",
    "Cache cleared · {size} freed",
    "Camera parallax",
    "Camera shake",
    "Camera zoom",
    "Cancel",
    "Center",
    "Champagne",
    "Check for a newer release.",
    "Check now",
    "Checking…",
    "Choose a playlist",
    "Choose image…",
    "Cinematic",
    "Circle",
    "City {n}",
    "Clear",
    "Clear all",
    "Clear cache",
    "Clear the cache to remove the radial wheel",
    "ClearGlass Pill Clock + Date",
    "Click",
    "Click again to clear all",
    "Click again to delete {name}",
    "Clock, weather and stat widgets on the desktop.",
    "Clone",
    "Cluster Title",
    "Codec · {codec_desc}",
    "Collecting samples. The trend appears in a few seconds.",
    "Color",
    "Community server",
    "Compact",
    "Connected: {count} wallpapers from your Wallpaper Engine library and your folders show in the library and stay where they are.",
    "Connected: {count} wallpapers from your Wallpaper Engine library show in the library and stay where Steam keeps them.",
    "Contrast",
    "Copied path",
    "Copies the files into the library and makes posters.",
    "Copy ID",
    "Copy path",
    "Could not check for updates: {error}",
    "Could not install ffmpeg: {e}",
    "Could not install {name}: {error}",
    "Could not load the Workshop: {error}",
    "Could not load the store: {error}",
    "Could not read {path}: {error}",
    "Could not save that image",
    "Could not write {path}: {error}",
    "Couldn't install the new light copy ({}). Is the wallpaper still playing it?",
    "Couldn't reach Steam. Try again when you're online.",
    "Couldn't read that shortcut. Still using {key}.",
    "Couldn't register {names}. Another app is using it.",
    "Counters, handles and governor internals.",
    "Create a playlist below, then add wallpapers to it",
    "Create or pick a playlist first",
    "Creator",
    "Current colour #{hex}. Pick a preset, or type a hex code.",
    "Custom",
    "Custom floating glass app launcher dock",
    "Customizable",
    "DWELL TIMEOUT",
    "Dark",
    "Dark Text",
    "Day",
    "Day / night auto-switch",
    "Day wallpaper",
    "Day wallpaper path",
    "Day {hour}",
    "Decode requests",
    "Decoded frames kept ready to show. More is smoother and costs more RAM; 1 can judder.",
    "Decoded samples",
    "Decoders",
    "Default",
    "Default is Segoe UI Variable Text. Inal Sans loads only when chosen.",
    "Delete",
    "Delete item",
    "Delete {del_name}",
    "Denoise: softens grain before encoding. Smaller files on noisy live action, but can smooth fine detail.",
    "Desktop",
    "Desktop icons & files",
    "Desktop tools",
    "Desktop widgets",
    "Device Label",
    "Diagnostics",
    "Dial Subtitle",
    "Difference between dark and light areas.",
    "Disabled",
    "Display Hz & Wallpaper FPS Badge",
    "Display {n}",
    "Displays",
    "Distance fog",
    "Dot-matrix Nothing OS digital clock",
    "Downloaded wallpapers",
    "Downloading update…",
    "Drag a wallpaper from above onto a display; or set it on the card below.",
    "Drag it on the desktop, or type X and Y and press Enter.",
    "Drag one onto a display below, or click one to pick it.",
    "Drive",
    "Drive Letters (e.g. C,D)",
    "Drive letters, comma separated, like C,D. Empty shows every drive.",
    "Drive unit",
    "Drop a video, GIF, image, web page or scene folder on this window. It is copied into the library and shows up here.",
    "Drop files or folders to import",
    "Dropped stale",
    "Drops the frame rate when the laptop is unplugged or saving power.",
    "Dual / World Timezone Card",
    "Dual world city timezones at a glance",
    "Duplicate",
    "Dwell",
    "ENGINE CONTROL",
    "Earth",
    "Eco",
    "Edit the shared layout every wallpaper uses, or give this wallpaper its own.",
    "Editing {label} · press Enter to save",
    "Empty. Select a wallpaper on the Installed page, then press Add selected.",
    "Encode effort · Faster is quicker, Smaller spends more time for a smaller file",
    "End",
    "End density",
    "Engine",
    "Engine error",
    "Engine memory",
    "Engine memory (private)",
    "Engine not running. Displays appear here once it starts.",
    "Engine state",
    "Engine state, decoders and presents right now.",
    "Engine up, not presenting",
    "Engine uptime",
    "Entries as Name=Path or Name=URL, separated by |. Saved on Enter or click away.",
    "Estimated copy: {size_txt}",
    "Estimating copy size…",
    "Every 15 min",
    "Every 30s",
    "Every 5 min",
    "Every minute",
    "Every preference back to factory.",
    "Every {n} min",
    "Export or import a setup",
    "Export setup",
    "Export writes settings, widget layouts, playlists and favorites to {path}. Import reads that same file back. Library media files stay where they are.",
    "FLOATING EDGE",
    "Fade",
    "Fade or a circle reveal between wallpapers. Reveal length is below.",
    "Far Z",
    "Faster",
    "Favorite",
    "Favorites",
    "Feather",
    "Fetch Workshop details",
    "Fetching Workshop details…",
    "Field of view",
    "Files",
    "Fill",
    "Filter results",
    "First Day (mon / sun)",
    "Fit",
    "Fit: Center",
    "Fit: Fill",
    "Fit: Fit",
    "Fit: Stretch",
    "Fit: {fit_title}",
    "Fit: {name}",
    "Fitted to this pane. Drag here to move it, or drag it on the desktop to place it.",
    "Floating bar",
    "Floating button",
    "Focus Goal (minutes)",
    "Fog",
    "Fog color",
    "Folder added to the library",
    "Follow playing",
    "Follow shared wallpaper",
    "Frame rate",
    "Frame rate on battery",
    "Frame rate · Source keeps the file's rate",
    "Frame rate, size and memory",
    "Frameless desktop photo & slideshow frame",
    "Frosted liquid-glass pill clock",
    "GDI objects",
    "GIF",
    "GLASS OPACITY",
    "GPU memory",
    "GPU unit",
    "General",
    "Get wallpapers · {name}",
    "Giant editorial serif weekday & clock",
    "GitHub, Discord and where to get wallpapers.",
    "Glass",
    "Glass Drive Storage Vaults",
    "Go to Displays",
    "Go to Installed",
    "Go to Performance",
    "Go to Playlists",
    "Go to Preferences",
    "Go to Store",
    "Go to Widgets",
    "Go to Workshop",
    "Governor level",
    "Gravity direction",
    "Gravity strength",
    "H.264 · plays on any PC, still smaller than the original.",
    "HDR bloom",
    "HDR strength",
    "HDR threshold",
    "HEVC · about half the H.264 size. Needs a GPU that decodes HEVC.",
    "HEVC, lower quality and 30 fps · smallest preset, slowest to encode.",
    "HOTKEY",
    "HUD",
    "HUD settings unavailable",
    "Handles",
    "Hands memory back as soon as the wallpaper pauses. Off resumes faster.",
    "Hardware CPU, GPU & RAM spec sheet",
    "Hardware Spec & Uptime Card",
    "Height end",
    "Height fog",
    "Height fog color",
    "Height start",
    "Hibernated",
    "Hide all",
    "Hide all apps",
    "Hide border",
    "Hide footer",
    "Hide in fullscreen",
    "Hide on overlap",
    "Hide recommended",
    "Hide search",
    "Hide technical details",
    "Higher looks crisper, lower softer.",
    "Hotkeys",
    "Hotkeys: {hotkeys} · Day: {day} · Night: {night}",
    "Hover",
    "How bright the picture is.",
    "How fast the wallpaper plays. 1× is normal speed.",
    "How the wallpaper fills each display.",
    "How vivid the colours are.",
    "Hue",
    "IPv4 address the card pings, for example 1.1.1.1. Saved on Enter or click away.",
    "ITEMS",
    "Idle Center Label",
    "Idle Media Text",
    "Illuminated 11x10 English word clock",
    "Image",
    "Image File or Folder",
    "Image file or folder path for the slide show. Type, then press Enter or click away to save.",
    "Import setup",
    "Imported {copied} wallpaper{plural}",
    "In library",
    "Install",
    "Install ffmpeg",
    "Install it for RustyWallpaper only. About 120 MB.",
    "Install updates automatically",
    "Installed",
    "Installing ffmpeg…",
    "Installing…",
    "Instant",
    "Interactive monthly calendar with arrows",
    "It encodes in the background at below normal priority on {threads} threads, and can take a minute. You can keep working while it runs.",
    "Item {n}",
    "Iterations",
    "JaxCore Valli Split Clock",
    "Jump it to a corner or edge of its monitor.",
    "Keep",
    "Keep Position",
    "Keep playing",
    "Keep running",
    "Keep the Windows desktop background on the wallpaper you are playing.",
    "Keys that control playback from anywhere.",
    "LAUNCH MODE",
    "LAYOUT & SECTIONS",
    "Label",
    "Late frames",
    "Layout mode",
    "Layout: General",
    "Layout: {name}",
    "Left",
    "Library",
    "Lifetime counters",
    "Light",
    "Light Text",
    "Lighten",
    "Lighter copies",
    "Lighter copies are for video files only",
    "Lighter copies need ffmpeg",
    "Lighter copies off. Playing the original.",
    "Lighter copies on. Playing the light copy.",
    "Lighter copy failed",
    "Lighter copy failed: {e}",
    "Lighter copy ready",
    "Lighter copy saved ({pct}% of original size)",
    "Limits the frame rate. Uncapped follows the video.",
    "Links",
    "Liquid-Glass App Dock Card",
    "Liquid-Glass Battery & BT Ring",
    "Live 32-band desktop audio spectrum",
    "Live Stats",
    "Live Stats (taskbar HUD)",
    "Live battery wattage & power state pill",
    "Live cost",
    "Live crypto & stock price ticker",
    "Live dot-matrix temperature & forecast",
    "Live download/upload speed & latency ping",
    "Live rolling CPU/RAM/GPU history graph",
    "Live stats",
    "Live stats in the taskbar.",
    "Live wallpapers: video, images, GIFs, web pages and Wallpaper Engine scenes. Fade and circle-reveal transitions, one shared decoder across monitors.",
    "Lock all widgets",
    "Log files",
    "Log files, bug report and factory reset.",
    "Loop",
    "Loops",
    "MAXIMIZED WINDOWS",
    "METRICS",
    "Make + use lighter copy",
    "Make a lighter copy?",
    "Make copy",
    "Make lighter copy…",
    "Making a lighter copy",
    "Making a lighter copy. This can take a minute…",
    "Manual",
    "Max Quality",
    "Media Integration",
    "Memory",
    "Memory & handles",
    "Metric (cpu / gpu / ram / net)",
    "Mini Floating Media Pill",
    "Minimal Flip-Clock Card",
    "Minimal Sparkline History Graph",
    "Minimal floating soundwave bubble",
    "Minimalist Swiss railway analog clock",
    "Mode",
    "Mond Giant Serif Day Clock",
    "Monday",
    "Monitor",
    "Monitor resolution, refresh rate & FPS",
    "Monitor {n} {w}x{h}{primary}",
    "Monitors & widgets",
    "Monstercat / Horizon Equalizer",
    "More actions",
    "Most subscribed",
    "Motion",
    "Mountains",
    "Mouse influence",
    "Mute / unmute sounds",
    "Mute toggle",
    "Mute wallpaper",
    "Mutes the wallpaper's own sound, quiets it under other audio, or mutes it in fullscreen. Volume follows the slider.",
    "Name",
    "Near Z",
    "Net",
    "Network",
    "Network Speedometer & Ping",
    "Network unit",
    "New",
    "Next",
    "Next in library",
    "Next wallpaper",
    "Night",
    "Night wallpaper",
    "Night wallpaper path",
    "Night {hour}",
    "No Steam Workshop items in your library",
    "No Wallpaper Engine library was found on this PC. Steam keeps Workshop wallpapers under steamapps\\workshop\\content\\431960.",
    "No apps yet, so the wallpaper never pauses for one.",
    "No city matches",
    "No items yet. Add one below.",
    "No lighter copy for {selected_name} yet. Make one below, or right-click any wallpaper.",
    "No matching commands or wallpapers",
    "No monitors yet. Apply a wallpaper, then reopen Displays.",
    "No playlists yet. Create one below.",
    "No poster",
    "No wallpaper selected",
    "No wallpapers were found in your folders yet. Each wallpaper needs its own folder with a project.json inside.",
    "No widgets yet. Add one from the catalog below.",
    "Normal",
    "Not a setup file: {e}",
    "Not now",
    "Not registered.",
    "Nothing",
    "Nothing Dot-Matrix Clock",
    "Nothing Dot-Matrix Weather",
    "Nothing Live Stock / Crypto Ticker",
    "Nothing Quick Toggle Bar",
    "Nothing Twin Analog Dials",
    "Nothing Uptime & Focus Dial",
    "Nothing here yet",
    "Nothing matches",
    "Nothing placed yet. Add a widget from the catalog on the left, or press Add starter pack.",
    "Nothing playing",
    "Notifications sent",
    "Now-playing track art & media controls",
    "Numbers, charts and what the engine costs right now.",
    "Obsidian",
    "Ocean",
    "Off",
    "Off hides every icon and file on the desktop.",
    "Older builds can keep the radial wheel on screen after this update. Clearing the cache stops that copy and clears out what it left behind. Your wallpapers, playlists and settings stay as they are. The wheel comes back later as a full feature.",
    "On",
    "On battery / power saving",
    "On: you confirm before a video without a lighter copy gets one when you pick it. Off: it starts on its own after you settle on the wallpaper.",
    "One decoder across your monitors",
    "One row per engine output.",
    "One-click Wi-Fi, Mute, Mic & Sleep bar",
    "Only the main display animates",
    "Opacity",
    "Opaque",
    "Open",
    "Open Displays",
    "Open Performance",
    "Open Widgets",
    "Open in File Explorer",
    "Open in Steam",
    "Open library folder",
    "Open log folder",
    "Open release page",
    "Open wheel",
    "Opened the GitHub bug form in your browser",
    "Opened the GitHub feature form in your browser",
    "Opens the GitHub issue form with your RustyWallpaper version and Windows details filled in. You see and can change every field before posting; log files are not attached for you.",
    "Option",
    "Orbital Ring Telemetry Cluster",
    "Other displays get no video at all, which saves their memory. The decoder is shared either way; this skips the extra copies.",
    "Outer flick launch",
    "Outputs",
    "Overlays drawn on the desktop.",
    "PLAYLIST SELECTION",
    "Page {page} of {pages}",
    "Pause",
    "Pause / resume",
    "Pause wallpaper",
    "Pause when a fullscreen app is open",
    "Pause when covered by windows",
    "Pause when this monitor loses focus",
    "Pause while running",
    "Paused",
    "Paused · {name}",
    "Paused · {reason_text}",
    "Pauses the wallpaper on monitors you are not using.",
    "Per Display",
    "Per Display gives each monitor its own wallpaper. Clone puts the same one everywhere. Span spreads one across all displays.",
    "Per-monitor wallpapers applied",
    "Performance",
    "Physics",
    "Pick a playlist first",
    "Pick a video from the library first",
    "Pick a wallpaper in the library first",
    "Pick a widget on the left to edit it here. Its preview shows in the middle.",
    "Pick the layout, then set each display's wallpaper below.",
    "Pick up to 3 cities. LOCAL always comes first.",
    "Ping Host IPv4",
    "Platinum",
    "Play playlist",
    "Playback",
    "Playback speed",
    "Playing",
    "Playing smoothly",
    "Playlist cleared",
    "Playlist deleted",
    "Playlist is empty",
    "Playlist {n}",
    "Playlists",
    "Plays anywhere",
    "Plays on any PC. The safe default.",
    "Polaroid Glass Photo Frame",
    "Polling the engine…",
    "Popular",
    "Position",
    "Power Label",
    "Preferences",
    "Preferences reset to defaults",
    "Prefix Label",
    "Preload the next wallpaper",
    "Prepares the next wallpaper while idle, so switching is instant. Off saves RAM.",
    "Presents",
    "Preset · how small the copy should be",
    "Press to search apps & calculate math",
    "Previous",
    "Previous in library",
    "Previous wallpaper",
    "Primary",
    "Private commit, GPU and object counts.",
    "Producers",
    "Profiles & sources",
    "Properties",
    "Properties reset",
    "Property value",
    "QoS transitions",
    "Quality",
    "Quality governor",
    "Quality governor tier and caps.",
    "Quality preset",
    "Quality preset: {name}",
    "Quality presets, frame rate, render size, waiting frames and pause rules live on Performance, next to the live numbers.",
    "Quality · CRF {crf_cur} (lower looks better, makes a bigger file)",
    "Quick volume, brightness & power sliders",
    "RAM unit",
    "REFRESH & LAYOUT",
    "Radial",
    "Radial settings unavailable",
    "Radial wheel",
    "Re-make lighter copy…",
    "Recent",
    "Recommended for this PC",
    "Recommended for this PC · {tier}",
    "Reduce",
    "Refresh Workshop details",
    "Refresh library",
    "Registered. The tray stub and engine start with Windows.",
    "Release wallpaper",
    "Remove",
    "Remove from Favorites",
    "Remove {name} from library",
    "Removed",
    "Removed from Favorites",
    "Removed from Workshop",
    "Removed from library",
    "Removed from playlist",
    "Render scale",
    "Render size",
    "Rendering preview…",
    "Renders smaller than the screen to save GPU and RAM. 100% is full size.",
    "Report a bug",
    "Report a problem",
    "Reset Preferences defaults",
    "Reset Properties",
    "Reset adjustment",
    "Reset defaults",
    "Reset filters",
    "Reset to defaults",
    "Reset…",
    "Restore (stats off)",
    "Restore (stop wallpaper)",
    "Restore Windows Start",
    "Restore Windows taskbar",
    "Restore desktop",
    "Resume wallpaper",
    "Retained frames",
    "Retro split-flap animated clock",
    "Return memory when paused",
    "Right",
    "Right Dial (cpu / gpu / ram)",
    "Rotation",
    "Roughly half the size of H.264. Needs a GPU that decodes HEVC (GTX 10-series and newer, recent Intel and AMD).",
    "Roughness",
    "Running",
    "RustyWallpaper {app} · engine {engine}",
    "RustyWallpaper's engine only: {core_pct}% of one core out of {cores} cores ({pc_cpu}% of this PC's CPU), and {priv_mb} MB private memory, {ram_pct}% of this PC's {ram_gb} GB RAM. The studio and other apps are not counted.",
    "RustyWallpaper's engine only: {core_pct}% of one core out of {cores} cores ({pc_cpu}% of this PC's CPU), and {priv_mb} MB private memory. The studio and other apps are not counted.",
    "SELECTED ITEM · ENTER TO SAVE",
    "STYLE",
    "Sage",
    "Same",
    "Sampling. The trace fills in over the first minute.",
    "Saturation",
    "Save",
    "Save or load a setup file.",
    "Saved to this wallpaper's layout. It goes live when this wallpaper plays.",
    "Scale",
    "Scales every label in the studio.",
    "Scatter",
    "Scene",
    "Scene option saved",
    "Scene options",
    "Scene options failed",
    "Scene properties failed",
    "Scene property saved",
    "Schedule",
    "Screen",
    "Screens",
    "Search",
    "Search Placeholder",
    "Search city…",
    "Search font…",
    "Search wallpapers · {key}",
    "Searching…",
    "Search…",
    "Selector shortcut set to {eff}",
    "Sequoia Clean Month Calendar",
    "Set",
    "Set on {label}",
    "Sets frame rate, render size, waiting frames and picture in one click.",
    "Settings applied",
    "Setup exported to {path}",
    "Setup imported",
    "Setup imported. {missing} {noun} in the backup {verb} not on this PC.",
    "Shader",
    "Shared",
    "Sharpness",
    "Shifts all colours around the wheel.",
    "Show all",
    "Show on desktop",
    "Show only:",
    "Show technical details",
    "Shown in the taskbar, the tray and this window. Pick a design and colour, or use your own image.",
    "Shown in the widget list. Type, then press Enter or click away to save.",
    "Shows public Workshop tags, creator, update and removal status for items already on this PC. Nothing is downloaded.",
    "Shows the wallpapers from your Wallpaper Engine library (Steam Workshop and your WE projects) in the library, in place.",
    "Shuffle",
    "Silver",
    "Since the engine started.",
    "Size",
    "Sizes vary with the video. Turn it off at any time; the originals play again.",
    "Sky reflection color",
    "Small",
    "Smaller",
    "Smaller copies of videos for smoother playback.",
    "Smallest",
    "Smallest of the three. Needs a GPU that decodes AV1 (RTX 30-series, Arc, RX 7000 and newer); software decode drops frames.",
    "Smart daily greeting, clock & status line",
    "Smooth",
    "Snap position",
    "Snappy",
    "Source",
    "Space",
    "Span All",
    "Speed",
    "Split-screen vertical time & date",
    "Start",
    "Start Menu",
    "Start Menu styling",
    "Start RustyWallpaper at logon",
    "Start density",
    "Start menu",
    "Start menu settings unavailable",
    "Start styling",
    "Start the wallpaper with Windows.",
    "Start with Windows",
    "Startup",
    "Steam page",
    "Steel",
    "Stopped",
    "Stops widgets from being dragged on the desktop.",
    "Storage drive capacity & free space bars",
    "Store",
    "Strength",
    "Stretch",
    "Studio already open",
    "Suggest a feature",
    "Summary City (or auto)",
    "Sunday",
    "Surface",
    "Swapchain est.",
    "Swaps the wallpaper at your day and night hours, or follows the Windows theme. Pick a library video for each slot, or leave it on the shared wallpaper.",
    "Swiss Railway Analog Dial",
    "Switch hours (tap to step)",
    "Sync with Windows wallpaper",
    "Sync with the lock screen",
    "System",
    "System follows Windows' Animation effects.",
    "System uptime & click-to-start focus timer",
    "TINT OPACITY",
    "Tags",
    "Target",
    "Taskbar",
    "Taskbar HUD stats",
    "Taskbar settings unavailable",
    "Taskbar stats",
    "Taskbar styling",
    "Technical details",
    "Text ink",
    "Text size",
    "That file is not a RustyWallpaper setup file",
    "The cache was already empty",
    "The display this widget sits on.",
    "The engine's Start Menu look.",
    "The engine's taskbar look over the desktop taskbar.",
    "The layout every wallpaper uses. Pick a wallpaper to give it its own.",
    "The same wallpaper on every screen shares one decoder. Different wallpapers per screen are set on Displays.",
    "The short version. Full numbers are below.",
    "The wallpaper pauses while a game or video player is fullscreen.",
    "Theme",
    "Thermal & Power Wattage Pill",
    "These monitors come from the studio because the engine isn't hosting video right now. Assignments apply once a wallpaper is playing.",
    "This build is version {version}. No update channel is configured yet, so there is nothing to check against.",
    "This build is version {version}. Nothing downloads or installs on its own.",
    "This build is version {version}. RustyFiles updates this copy.",
    "This build is version {version}. Updates download and install when a newer version is out.",
    "This shader cannot be shown: {problem}",
    "Threshold",
    "Thumbnails, posters, previews and browser data. Your wallpapers, playlists and settings stay as they are.",
    "Ticker Symbols (2, comma)",
    "Tier",
    "Tile Header",
    "Time Format (24h / 12h)",
    "Tint",
    "Top Center",
    "Top Left",
    "Top R",
    "Top Right",
    "Top rated",
    "Transition",
    "Translucent Spotlight Pill",
    "Transparent",
    "Trend",
    "Try another search, or clear the filter.",
    "Turn on",
    "Turn on lighter copies?",
    "Turns every widget on or off.",
    "Twin analog clock + live CPU/GPU/RAM dial",
    "Two market symbols, comma separated, like BTC,NVDA. Saved on Enter or click away.",
    "Type",
    "Type X and Y, then press Enter. Unlock it (padlock in the list) to drag it on the desktop instead.",
    "Type a command…",
    "Type, then press Enter or click away to save.",
    "Type, then press Enter or click away to save. Default: {param_default}",
    "Typographic Word Clock",
    "UI font",
    "UNITS",
    "USER objects",
    "Unassigned",
    "Uncapped",
    "Uncapped · boosted colour and sharpness",
    "Undo",
    "Undone",
    "Unknown creator",
    "Unmute wallpaper",
    "Update",
    "Update available",
    "Update failed: {error}",
    "Update now",
    "Updated {date}",
    "Updates",
    "Uptime",
    "Use library folder",
    "Use lighter copy",
    "Use original instead",
    "Use the built-in icon",
    "Use the same wallpaper for the Windows lock screen.",
    "Use {preset} · {blurb}",
    "Using your own image",
    "Version {current} is the latest on the channel.",
    "Version {latest} is out (this build is {current}). {notes}",
    "Version {latest} is out. This build is {current}.",
    "Vertical Japanese kanji & city banner",
    "Video",
    "Video · {size}",
    "Videos, images and GIFs from the library folder, or dropped on the window.",
    "VisBubble Radial Spectrum",
    "VisionOS Smart Summary Header",
    "WHEEL RADIUS",
    "Waiting frames (RAM)",
    "Wallpaper",
    "Wallpaper Engine keeps this one; remove it there instead.",
    "Wallpaper Engine library",
    "Wallpaper Engine user properties for this web wallpaper. Changes are sent to the running wallpaper.",
    "Wallpaper applied",
    "Wallpaper audio",
    "Wallpaper audio on",
    "Wallpaper muted",
    "Wallpaper paused",
    "Wallpaper restored",
    "Wallpaper resumed",
    "Wallpaper selector (Win+T always works)",
    "Wallpaper · {name}",
    "Wallpapers",
    "Weather City (or auto)",
    "Web",
    "Web properties failed",
    "Web property saved",
    "What the engine does on battery or power saving.",
    "What the engine is doing now, and the controls behind it.",
    "When to stop",
    "Where wallpapers come from.",
    "Widget added. Drag it on the desktop to place it.",
    "Widget deleted",
    "Widget duplicated",
    "Widget editor",
    "Widget name",
    "Widget option",
    "Widget option saved",
    "Widget refresh",
    "Widget reset to defaults",
    "Widgets",
    "Widgets already slow down when idle or hidden. Per-widget timing is on the Widgets page.",
    "Widgets settings unavailable",
    "Width · Screen matches the widest display; Source keeps the original size",
    "Wind",
    "Wind direction",
    "Wind strength",
    "Windows 11 XAML tap",
    "Workshop",
    "Workshop details",
    "Workshop details saved",
    "Workstation Tag",
    "World Cities (comma-separated)",
    "X px",
    "Y px",
    "Your own mix, using the settings below.",
    "Your widgets",
    "buttery",
    "center",
    "choppy, raise the cap or waiting frames",
    "covered on this display",
    "display off",
    "e.g. Ctrl+Alt+M",
    "e.g. Ctrl+Shift+W",
    "ffmpeg failed (exit {status})",
    "ffmpeg failed (exit {status}): {tail}",
    "ffmpeg is ready",
    "ffmpeg not found ({e}). Install it, or add it to PATH.",
    "fill",
    "fit",
    "focused app covering this display",
    "fullscreen on this display",
    "healthy",
    "heavy",
    "heavy, try Battery Saver",
    "hidden",
    "host unavailable",
    "library file",
    "library files",
    "light",
    "locked",
    "low memory",
    "macOS Control Center Tile",
    "needs AV1 hardware decode",
    "needs HEVC hardware decode",
    "no screens",
    "none",
    "not running",
    "off",
    "on",
    "original size",
    "paused",
    "paused by app rule",
    "plays on any PC",
    "polling…",
    "remote session",
    "screen saver",
    "screen width",
    "session locked",
    "shown",
    "smooth",
    "stopping",
    "stretch",
    "studio.log keeps warnings and errors and rotates at 1 MB, crash.log keeps crashes with a backtrace, and glass.log keeps HyperGlass attach and poll lines. They stay in the RustyWallpaper folder on this PC.",
    "system",
    "system suspending",
    "the selected wallpaper",
    "this video",
    "type a path, press Enter",
    "unlocked · drag on desktop",
    "yes ({c})",
    "{label} · {uid} · native {w}x{h} px",
    "{label}: {reason}",
    "{name} ({n} items)",
    "{name} has a lighter copy. Turn on to play it instead; the original file is never changed.",
    "{name} has its own layout. Edits to General don't affect it.",
    "{name} has no lighter copy yet. A copy is smaller and plays in its place; the original file is never changed.",
    "{name} plays its lighter copy ({codec}, {width}).",
    "{name} · drag onto a display, or click to pick it",
    "{name} · {id}",
    "{name} · {subtitle}",
    "{name} · {target}",
    "{n} minutes",
    "{n} of {total} · ↑↓←→/jk · Enter ⏎ · Esc",
    "{n} screen{plural}",
    "{n} {w}×{h} · {name}",
    "{pc_cpu}% of this PC's CPU · {priv_mb} MB RAM",
    "{pct}% of full size",
    "{pct}% of native size.",
    "{pct}% of the {mb} MB original",
    "{pct}% opaque.",
    "{query} · {n} shown",
    "{state} · {lock} · @{x},{y}{label}",
    "{state} · {scale}% · @{x},{y}",
    "{summary} · Selector: {selector}. Enter applies. An unknown combo keeps the old one.",
    "{verdict} · {fps} fps · {mem} MB ({mem_word}) · last minute",
    "{w}×{h} · {fps} fps · {time_txt} · {decode}",
    "{} is not in the library any more",
    "~{m} min to encode",
    "~{s} s to encode",
    "↑↓ navigate · enter run · esc close",
];

pub struct Language {
    pub code: &'static str,
    text: &'static [&'static str],
}

static LANGUAGES: [Language; 15] = [
    Language { code: "en", text: &KEYS },
    Language { code: "tr", text: &tr::TEXT },
    Language { code: "de", text: &de::TEXT },
    Language { code: "es", text: &es::TEXT },
    Language { code: "fr", text: &fr::TEXT },
    Language { code: "pt-BR", text: &pt_br::TEXT },
    Language { code: "ru", text: &ru::TEXT },
    Language { code: "zh-CN", text: &zh_cn::TEXT },
    Language { code: "zh-TW", text: &zh_tw::TEXT },
    Language { code: "ja", text: &ja::TEXT },
    Language { code: "ko", text: &ko::TEXT },
    Language { code: "hi", text: &hi::TEXT },
    Language { code: "ml", text: &ml::TEXT },
    Language { code: "gu", text: &gu::TEXT },
    Language { code: "uk", text: &uk::TEXT },
];

const EN: u8 = 0;

static LANGUAGE: AtomicU8 = AtomicU8::new(EN);

/// The launcher's own language (`--lang`, usually `system`) the studio returns to when no
/// look file names one.
static FALLBACK_LANGUAGE: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Remembers the launcher's language for when `look.json` is absent or removed.
pub fn set_fallback_language(page_or_tag: &str) {
    *FALLBACK_LANGUAGE.lock().unwrap_or_else(|e| e.into_inner()) = Some(page_or_tag.to_string());
}

/// Follows a look file's `language`: its code when given, else the launcher's own language.
pub fn set_look_language(lang: Option<&str>) {
    let fallback = FALLBACK_LANGUAGE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    set_language(lang.or(fallback.as_deref()).unwrap_or("system"));
}

/// Turns a language tag (`tr`, `tr-TR`, `de-DE`, `pt-BR`, `zh-TW`, `Türkçe`) into a stored
/// language. `system` and empty values fall back to the Windows UI language, then English;
/// unknown tags also fall back to English.
pub fn set_language(page_or_tag: &str) {
    let tag = page_or_tag.trim();
    let code = if tag.is_empty() || tag.eq_ignore_ascii_case("system") {
        system_language()
    } else {
        tag
    };
    let index = language_index(code).unwrap_or(EN as usize);
    LANGUAGE.store(index as u8, Ordering::Relaxed);
}

fn language_index(tag: &str) -> Option<usize> {
    let lower = tag.trim().to_lowercase();
    let code = match lower.as_str() {
        "türkçe" | "turkish" => "tr",
        "deutsch" | "german" => "de",
        "español" | "spanish" => "es",
        "français" | "french" => "fr",
        "português" | "portuguese" => "pt-BR",
        "русский" | "russian" => "ru",
        "日本語" | "japanese" => "ja",
        "한국어" | "korean" => "ko",
        "हिन्दी" | "हिंदी" | "hindi" => "hi",
        "മലയാളം" | "malayalam" => "ml",
        "ગુજરાતી" | "gujarati" => "gu",
        "українська" | "українська мова" | "ukrainian" => "uk",
        "english" => "en",
        "简体中文" | "中文" => "zh-CN",
        "繁體中文" | "繁体中文" => "zh-TW",
        _ => match lower.split(|c| c == '-' || c == '_').next().unwrap_or("") {
            "zh" => {
                if lower.contains("tw")
                    || lower.contains("hk")
                    || lower.contains("mo")
                    || lower.contains("hant")
                {
                    "zh-TW"
                } else {
                    "zh-CN"
                }
            }
            "pt" => "pt-BR",
            other => other,
        },
    };
    LANGUAGES.iter().position(|l| l.code == code)
}

pub fn language() -> &'static str {
    LANGUAGES[LANGUAGE.load(Ordering::Relaxed) as usize].code
}

/// Translates a fixed UI string for the current language. Returns the original when the
/// string is not in the table or the language is English.
pub fn t(text: &str) -> &str {
    let index = LANGUAGE.load(Ordering::Relaxed) as usize;
    if index == EN as usize {
        return text;
    }
    match KEYS.binary_search(&text) {
        Ok(position) => LANGUAGES[index].text[position],
        Err(_) => text,
    }
}

/// Translates a format template and fills its `{name}` placeholders. Used where Rust's
/// `format!` needs a literal but the text is translated at run time.
pub fn tf(template: &str, args: &[(&str, String)]) -> String {
    let mut out = t(template).to_string();
    for (name, value) in args {
        out = out.replace(&format!("{{{name}}}"), value);
    }
    out
}

/// Windows UI language as a short tag. Unknown languages return English.
pub fn system_language() -> &'static str {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetUserDefaultUILanguage() -> u16;
        }
        let id = unsafe { GetUserDefaultUILanguage() };
        return match id {
            0x0404 | 0x0c04 | 0x1404 => "zh-TW",
            _ => match id & 0x03ff {
                0x1f => "tr",
                0x07 => "de",
                0x09 => "en",
                0x0a => "es",
                0x0c => "fr",
                0x16 => "pt-BR",
                0x19 => "ru",
                0x04 => "zh-CN",
                0x11 => "ja",
                0x12 => "ko",
                0x39 => "hi",
                0x4c => "ml",
                0x47 => "gu",
                0x22 => "uk",
                _ => "en",
            },
        };
    }
    "en"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_has_copy_and_keys_stay_sorted() {
        assert!(KEYS.windows(2).all(|w| w[0] < w[1]));
        for lang in LANGUAGES.iter().skip(1) {
            assert_eq!(lang.text.len(), KEYS.len(), "{}", lang.code);
            assert!(lang.text.iter().all(|s| !s.trim().is_empty()), "{}", lang.code);
        }
        for lang in LANGUAGES.iter().skip(1) {
            set_language(lang.code);
            assert_eq!(language(), lang.code);
            assert_ne!(t("Apply"), "Apply", "{}", lang.code);
        }
        set_language("en");
        assert_eq!(t("Apply"), "Apply");
    }

    #[test]
    fn translations_follow_the_language_setting() {
        set_language("en");
        assert_eq!(t("Make copy"), "Make copy");
        assert_eq!(language(), "en");
        set_language("tr-TR");
        assert_eq!(language(), "tr");
        assert_eq!(t("Make copy"), "Kopya yap");
        assert_eq!(t("Not in the table"), "Not in the table");
        set_language("de-DE");
        assert_eq!(language(), "de");
        assert_eq!(t("Make copy"), "Kopie erstellen");
        set_language("es-MX");
        assert_eq!(language(), "es");
        assert_eq!(t("Make copy"), "Crear copia");
        set_language("fr-FR");
        assert_eq!(language(), "fr");
        set_language("pt-PT");
        assert_eq!(language(), "pt-BR");
        set_language("ru-RU");
        assert_eq!(language(), "ru");
        set_language("zh-TW");
        assert_eq!(language(), "zh-TW");
        set_language("繁體中文");
        assert_eq!(language(), "zh-TW");
        set_language("日本語");
        assert_eq!(language(), "ja");
        set_language("zh-Hans");
        assert_eq!(language(), "zh-CN");
        set_language("zh");
        assert_eq!(language(), "zh-CN");
        set_language("ja-JP");
        assert_eq!(language(), "ja");
        set_language("ko");
        assert_eq!(language(), "ko");
        assert_eq!(t("Make copy"), "복사본 만들기");
        assert_eq!(t("Clear cache"), "캐시 비우기");
        assert_eq!(t("Workshop"), "창작마당");
        assert_eq!(
            tf(
                "Imported {copied} wallpaper{plural}",
                &[("copied", "3".to_string()), ("plural", "s".to_string())],
            ),
            "배경화면 3개를 가져왔습니다"
        );
        assert_eq!(
            tf(
                "{n} screen{plural}",
                &[("n", "2".to_string()), ("plural", "s".to_string())],
            ),
            "화면 2개"
        );
        assert_eq!(
            tf(
                "Setup imported. {missing} {noun} in the backup {verb} not on this PC.",
                &[
                    ("missing", "2".to_string()),
                    ("noun", t("library files").to_string()),
                    ("verb", t("are").to_string()),
                ],
            ),
            "설정을 가져왔습니다. 백업에 있는 라이브러리 파일 2개가 이 PC에 없습니다."
        );
        set_language("ko-KR");
        assert_eq!(language(), "ko");
        set_language("한국어");
        assert_eq!(language(), "ko");
        set_language("korean");
        assert_eq!(language(), "ko");
        set_language("hi-IN");
        assert_eq!(language(), "hi");
        set_language("ml");
        assert_eq!(language(), "ml");
        set_language("gu");
        assert_eq!(language(), "gu");
        set_language("uk-UA");
        assert_eq!(language(), "uk");
        assert_eq!(t("Apply"), "Застосувати");
        set_language("Українська");
        assert_eq!(language(), "uk");
        set_language("ukrainian");
        assert_eq!(language(), "uk");
        set_language("eo");
        assert_eq!(language(), "en");
        assert_eq!(t("Make copy"), "Make copy");
        assert!(tf("Paused · {name}", &[("name", "x".to_string())]).contains(&t("Paused · {name}").replace("{name}", "x")));
    }


    #[test]
    fn ukrainian_placeholders_match_keys() {
        fn placeholders(s: &str) -> Vec<&str> {
            let mut out = Vec::new();
            let mut rest = s;
            while let Some(start) = rest.find('{') {
                let after = &rest[start..];
                if let Some(end) = after.find('}') {
                    out.push(&after[..=end]);
                    rest = &after[end + 1..];
                } else {
                    break;
                }
            }
            out.sort_unstable();
            out
        }
        for (idx, (en, uk)) in KEYS.iter().zip(uk::TEXT.iter()).enumerate() {
            assert_eq!(
                placeholders(en),
                placeholders(uk),
                "placeholder mismatch at index {idx}: en={en:?}, uk={uk:?}"
            );
        }
    }

    #[test]
    fn the_hotkey_placeholder_names_ctrl_shift_w() {
        // Issue #45: the selector no longer registers Ctrl+Alt+W always, so the
        // example the hotkey field shows must not suggest it. The call site passes
        // this key to t(); the key has to exist or the English text leaks through.
        assert!(KEYS.contains(&"e.g. Ctrl+Shift+W"));
        assert!(!KEYS.contains(&"e.g. Ctrl+Alt+W"));
        assert!(include_str!("studio.rs").contains(r#"t("e.g. Ctrl+Shift+W")"#));
    }

    #[test]
    fn korean_app_icon_strings_are_translated() {
        for (key, expected) in [
            ("Could not save that image", "이미지를 저장할 수 없습니다."),
            ("App icon updated", "앱 아이콘을 변경했습니다."),
            ("Choose image…", "이미지 선택…"),
            ("Use the built-in icon", "기본 제공 아이콘 사용"),
            ("Using your own image", "사용자 지정 이미지 사용 중"),
            ("App icon", "앱 아이콘"),
            ("Shown in the taskbar, the tray and this window. Pick a design and colour, or use your own image.", "작업 표시줄, 알림 영역 및 이 창에 표시됩니다. 디자인과 색상을 선택하거나 원하는 이미지를 사용하세요."),
        ] {
            let position = KEYS.binary_search(&key).expect("missing app icon key");
            assert_eq!(ko::TEXT[position], expected);
        }
    }



    #[test]
    fn korean_placeholders_match_keys() {
        fn placeholders(s: &str) -> Vec<&str> {
            let mut out = Vec::new();
            let mut rest = s;
            while let Some(start) = rest.find('{') {
                let after = &rest[start..];
                if let Some(end) = after.find('}') {
                    out.push(&after[..=end]);
                    rest = &after[end + 1..];
                } else {
                    break;
                }
            }
            out.sort_unstable();
            out
        }
        for (idx, (en, ko)) in KEYS.iter().zip(ko::TEXT.iter()).enumerate() {
            // Korean does not inflect nouns or verbs by English plural rules, so
            // English-only grammar slots ({plural}, {verb}) are intentionally omitted.
            let en_ph: Vec<&str> = placeholders(en)
                .into_iter()
                .filter(|p| !matches!(*p, "{plural}" | "{verb}"))
                .collect();
            let ko_ph = placeholders(ko);
            assert_eq!(
                en_ph,
                ko_ph,
                "placeholder mismatch at index {idx}: en={en:?}, ko={ko:?}"
            );
        }
    }

    #[test]
    fn simplified_chinese_placeholders_match_keys() {
        fn placeholders(s: &str) -> Vec<&str> {
            let mut out = Vec::new();
            let mut rest = s;
            while let Some(start) = rest.find('{') {
                let after = &rest[start..];
                if let Some(end) = after.find('}') {
                    out.push(&after[..=end]);
                    rest = &after[end + 1..];
                } else {
                    break;
                }
            }
            out.sort_unstable();
            out
        }
        for (idx, (en, zh)) in KEYS.iter().zip(zh_cn::TEXT.iter()).enumerate() {
            // Chinese does not inflect nouns or verbs by English plural rules, so
            // English-only grammar slots ({plural}, {verb}) are intentionally omitted.
            let en_ph: Vec<&str> = placeholders(en)
                .into_iter()
                .filter(|p| !matches!(*p, "{plural}" | "{verb}"))
                .collect();
            let zh_ph = placeholders(zh);
            assert_eq!(
                en_ph,
                zh_ph,
                "placeholder mismatch at index {idx}: en={en:?}, zh={zh:?}"
            );
        }
    }
}
