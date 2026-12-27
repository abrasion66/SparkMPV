<p align="center">
  <img src="assets/sparkmpv.svg" alt="SparkMPV Logo" width="128" height="128" />
</p>

# ⚡ SparkMPV

**v1.0.0** — A fast, lightweight, and modern media player for Linux built in **Rust** with **egui / eframe** and **libmpv2** (GPU hardware acceleration).

💡 **SparkMPV** is inspired by **SparkPlayer**, embracing its fast, modular, and keyboard-driven workflow.

## 📸 Screenshots

| **2×2 Grid Layout** | **Classic / Windowed View** |
| :---: | :---: |
| ![Tiles View](assets/screenshots/Tiles_View.png) | ![Classic MPC View](assets/screenshots/Classic_MPC_view.png) |

| **Tracker & Audio Visualizer** |
| :---: |
| ![Tracker Render](assets/screenshots/Tracker_render.png) |

## ✨ Key Features

- **Native GPU Video Rendering (`libmpv2` + OpenGL)**: Smooth playback with hardware acceleration (`auto-safe`), exact seeking (`hr-seek`), and a custom test pattern when stopped or paused.
- **Four Layout Modes (`Options → Layout` submenu)**:
  - **2×2**: Classic 4-pane grid with Explorer, Playlist, Video Player, and Tracks/VU Meter.
  - **Windowed**: Expanded player with a side drawer (opaque) containing split **Playlist** and **Explorer** tabs.
  - **Overlay**: Immersive floating controls over playback.
  - **Fullscreen**: Hover the top edge for the menu bar and the bottom edge for playback controls, with a semi-transparent Playlist/Explorer drawer.
- **Automatic Skip Ranges — Intros & Outros (`skip.rs`)**:
  - Bottom-docked editor directly over the video (click **Skip** next to **Chapters** to pause and edit).
  - Real **`ffmpeg` audio + image-sequence fingerprinting**: captures a 4-band audio signature plus 1–3 consecutive luma frames, then progressively scans similar episodes every 5 seconds in the background (with video-only fallback when audio tracks differ, e.g. dubs).
  - **Automatic black-frame snap**: searches up to 5 seconds backwards for a preceding black frame to align the skip start (keeps the defined frame if none is found).
  - **Template-only persistence**: stores only the original skip definitions and reference signatures in `~/.cache/sparkmpv/skips.sav`; detected per-episode timestamps stay strictly in memory.
  - **Handle-free timeline & frame-accurate editing**: clean timeline bar for overview and click/drag scrubbing, **`[ In` / `Out ]`** buttons on every entry to set start/end to the current frame, and **`←` / `→`** frame-by-frame stepping while the editor is open.
- **Modular 4-Pane Interface**:
  1. **File Explorer & Virtual Library (`explorer.rs`, `library.rs` & `search.rs`)**: Quick access to mounted Linux volumes (`/proc/mounts`) and a unified **Library** virtual mount (`library.sav`) with **Audio / Video** toggle filters, keyboard navigation with position memory, inline renaming, safe deletion, and drag-and-drop.
  2. **Async Recursive Search (`search.rs`)**: Non-blocking search across directories or the entire Library supporting `+include`, `-exclude`, and wildcards (`*`, `?`), with a live countdown indicator for large drives.
  3. **Smart Playlist (`playlist.rs`)**: Direct or folder-based queuing, drag-and-drop onto the Playlist tab or button, sorting, **`+ Similar`** auto-detection for episodes from the same series/franchise, **Shuffle / Sequential** toggle (blinking orange next-track number in Shuffle), saved drawer state and focus across sessions, and session-wide **`Ctrl+Z`** undo for removals.
  4. **Video Player (`player.rs` & `fullscreen*.rs`)**: Double-click fullscreen toggle, live GPU `hwdec` selector, **MOD/XM/S3M/IT** tracker visualizer with BPM-synced 3D dot tunnel, theme-matched bouncing ball and phosphor-trailed cube with unified directional lighting, rotating CD disc with embedded album art (`ffmpeg`) + oscilloscope waveform + note/Hz tuner, and rotating title banner.
  5. **Tracks, Subtitles & Real-Time VU Meter (`other.rs` & `vu_meter.rs`)**: Audio track, subtitle, and chapter selection paired with a real-time audio analyzer (**Spectrum**, **Waveform**, and **Tuner** via PipeWire/PulseAudio PCM capture).
- **Resume & Timestamp Handling (`config.rs`)**: Automatically saves playback position during watching and clears it when pressing **Stop** (rewinding the video to `00:00`), reaching **EOF**, or skipping to the end.
- **Unified `Options` Menu, TV-Style OSD & Auto-quit (`menu.rs`, `osd.rs`)**:
  - Groups **Layout**, **Language**, **Theme**, **OSD**, and **Auto-quit** under a single **Options** dropdown.
  - **OSD**: floating bold TV-style clock at top-right (**Digital `HH:MM`** or minimalist **Analog** without outer circle/seconds) and remaining playback time at top-left (yellow), automatically shifted left of the Playlist drawer in Fullscreen.
  - **Auto-quit**: three mutually exclusive modes (**End of file**, **End of playlist**, **Specific time**) that reset to off on restart. The quit-time modal defaults to **current time + 2 min** with press-and-hold **▲ / ▼** digit arrows. Within **5 minutes** of quitting, the analog clock turns red and the digital clock switches to a red **`MM:SS`** countdown across all three modes.
- **System Integration & Background Reliability (`inhibit.rs`, `instance.rs`, `main.rs`)**:
  - **Sleep / Screensaver Inhibitor**: non-blocking D-Bus lock (`org.freedesktop.ScreenSaver` + `systemd-logind`) active strictly during unpaused playback and released automatically on pause, Stop, EOF, or exit.
  - **Single-Instance Warning**: per-PID `flock` lock detects an already running SparkMPV process and offers **Open anyway** / **Cancel** before initializing `libmpv` or MPRIS.
  - **Background Playback**: a 250 ms watcher thread handles playlist EOF auto-advance, active Skip jumps, sleep inhibitor updates, and Auto-quit even when the window is occluded on Wayland.
- **Dynamic Top Bar & Help Modal (`menu.rs`)**: Scrolling/rotating current media title, **Theme** selector (**7 built-in themes**: Catppuccin Mocha, Dracula, Gruvbox Dark, Nord, One Dark, Solarized Dark, Tokyo Night), **Language** switcher, and an **`F1`** Help modal with **Shortcuts** and **Guide** tabs.
- **MPRIS2 D-Bus Integration (`mpris.rs`)**: Exposes `org.mpris.MediaPlayer2.sparkmpv` via `zbus` so **Noctalia**, `playerctl`, Waybar, and desktop shells display live title, artist, album art, progress, and media controls.
- **External Translation System (`lang.rs`)**: Dynamically loads `.lang` files from `src/language/` (or `language/`) in **4 languages**: English (`default.lang`), French (`fr.lang`), Spanish (`es.lang`), and German (`de.lang`).

## 📚 Unified Library Management (`library.rs`)

- **Virtual Mount Point (`Library`)**: Aggregates all your saved media directories from `~/.cache/sparkmpv/library.sav` into a single unified view inside the Explorer, persisting across restarts.
- **Mount-Style Folder Manager**: Open the **Library** window from the top menu to browse `~`, mounted drives, or `Library`—toggle folders in or out with checkboxes, or remove saved roots with a single click (`X`).
- **Instant Audio / Video Pre-Filters**: Toggle **Audio** and **Video** directly in the Library view (green when active, red strikethrough when disabled, with hover hints) to filter music formats (`MP3`, `FLAC`, `OGG`, `WAV`, `M4A`) or video containers (`MKV`, `MP4`, `WEBM`, `AVI`, `TS`, etc.) while automatically hiding empty folders.
- **Scoped Navigation**: Keeps directory navigation strictly within your configured Library roots without leaking into temporary or system folders.

## ⌨ Keyboard Shortcuts

| Key | Action |
| :--- | :--- |
| **Space** | Play / Pause |
| **F** | Cycle `2×2` → `Windowed` → `Fullscreen` → `2×2` |
| **Esc** | Close Skip editor / Search / dialog / Exit Fullscreen |
| **Ctrl + F** | Fullscreen with overlay controls and playlist |
| **Left / Right Arrow** | Frame-by-frame step (when Skip editor is open) / Folder navigation (Explorer) / Seek ±5–30 s (accelerates in expanded/fullscreen) |
| **Up / Down Arrow** | Navigate active list / Volume ±5% in expanded/fullscreen (TV-style green bars) |
| **+ / -** *(main, AZERTY & numpad)* | Adjust playback speed ±0.1x (expanded/fullscreen) |
| **0 / Backspace** *(main & numpad)* | Reset playback speed to 1.0x (expanded/fullscreen / Player pane) |
| **M** | Toggle mute with persistent TV-style `MUTE` badge (expanded/fullscreen) |
| **Media keys** | Play/Pause, Stop, Prev/Next track, Volume ±5%, Mute (works in main window, fullscreen, 2×2, and native Wayland PiP; also Rewind/Fast-Forward ±10 s in PiP) |
| **Enter** | Open folder or start playback / Confirm quit-time dialog |
| **Tab / Shift + Tab** | Switch active pane |
| **S** | Open recursive search in Explorer (`+include -exclude`, `*`, `?`) |
| **Ctrl + A** | Select all items in Explorer |
| **Delete** | Delete selected items in Explorer or Playlist |
| **Ctrl + Z** | Undo last playlist removal (session-wide) |
| **Double Click (Player)** | Toggle Fullscreen (returns to starting view: `2×2` or `Windowed`) |
| **Double Click (Explorer)** | Add to playlist and play |
| **Drag & Drop** | Drop files/folders onto **Video** to play immediately or onto **Playlist** to append (native Wayland & X11) |
| **Right Click** | Context menu (Rename / Delete) |
| **F1** | Open / close Help window (Shortcuts & Guide) |
| **Q** | Quit application |

## 🛠 Prerequisites & Building (Linux)

### System Dependencies

Make sure **Rust (`cargo`, edition 2024 / Rust ≥ 1.85)**, **libmpv** development libraries, **`parec`** (provided by `pipewire-pulse` or `pulseaudio-utils`) for the real-time VU meter, and **`ffmpeg`** (for automatic skip A/V fingerprinting and embedded album art extraction) are installed:

```bash
# Arch Linux / Manjaro
sudo pacman -S --needed base-devel rust mpv ffmpeg pipewire-pulse pkgconf libxkbcommon wayland libx11

# Ubuntu / Debian
sudo apt install cargo libmpv-dev pulseaudio-utils ffmpeg
```

### Build and Run SparkMPV

```bash
git clone https://github.com/abrasion66/SparkMPV.git
cd SparkMPV
cargo run --release
```

### Build an Arch Linux Package (`.pkg.tar.zst`)

```bash
# Generic x86_64 package
makepkg -si

# Optimized x86-64-v3 package (AVX2 / modern Intel & AMD CPUs)
SPARK_V3=1 makepkg -si
```

Pre-built release binaries and Arch Linux packages use a unified `-v3` suffix (`sparkmpv-1.0.0-linux-x86_64-v3` and `sparkmpv-1.0.0-1-x86_64-v3.pkg.tar.zst`).

> **Note:** `PKGBUILD` builds with `cargo build --release --locked`. If you bump `version` in `Cargo.toml`, run `cargo check` or `cargo build --release` once first to refresh `Cargo.lock`.

*(Optional)* Copy `scripts/cargo-archpkg` to `~/.cargo/bin/` to build packages via `cargo archpkg` or `cargo archpkg v3`.

## 📄 License

MIT License — developed by **abrasion66**.
