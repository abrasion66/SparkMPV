<p align="center">
  <img src="assets/sparkmpv.svg" alt="SparkMPV Logo" width="128" height="128" />
</p>

# ⚡ SparkMPV

A fast, lightweight, and modern media player for Linux built in **Rust** with **egui / eframe** and **libmpv2** (GPU hardware acceleration).

💡 **SparkMPV** is heavily inspired by **SparkPlayer**, embracing its fast, modular, and keyboard-driven workflow.

## ✨ Key Features

- **Native GPU Video Rendering (`libmpv2` + OpenGL)**: Smooth playback with hardware acceleration (`auto-safe`) and a custom test pattern when stopped or paused.
- **Modular 4-Pane Interface**:
  1. **File Explorer & Virtual Library (`explorer.rs`, `library.rs` & `search.rs`)**: Quick access to mounted Linux volumes (`/proc/mounts`) and a unified **Library** virtual mount (`library.sav`) with **Audio / Video** toggle filters, keyboard navigation with position memory, inline renaming, safe deletion, and drag-and-drop.
  2. **Async Recursive Search (`search.rs`)**: Non-blocking search across directories or the entire Library supporting `+include`, `-exclude`, and wildcards (`*`, `?`), with a live countdown indicator for large drives.
  3. **Smart Playlist (`playlist.rs`)**: Direct or folder-based queuing, sorting, saved playback timestamps, session-wide **`Ctrl+Z`** undo for removals, and a **+ Similar** button to automatically detect and queue episodes from the same series or franchise.
  4. **Video Player (`player.rs` & `fullscreen*.rs`)**: Double-click fullscreen toggle, live GPU `hwdec` selector, **MOD/XM/S3M/IT** tracker visualizer with BPM-synced 3D dot tunnel, rotating CD disc with embedded album art (`ffmpeg`), expanded window mode (`f`), and immersive fullscreen with overlay controls and playlist (`Ctrl + F`).
  5. **Tracks, Subtitles & Real-Time VU Meter (`other.rs` & `vu_meter.rs`)**: Audio track, subtitle, and chapter selection paired with a real-time audio analyzer (**Spectrum**, **Waveform**, and **Tuner** via PipeWire/PulseAudio PCM capture).
- **Dynamic Top Bar (`menu.rs`)**: Displays the currently playing media title with a 3D horizontal rotation animation.
- **External Translation System (`lang.rs`)**: Dynamically loads `.lang` files from the `language/` folder.

## 📚 Unified Library Management (`library.rs`)

- **Virtual Mount Point (`Library`)**: Aggregates all your saved media directories from `~/.cache/sparkmpv/library.sav` into a single unified view inside the Explorer, persisting across restarts.
- **Mount-Style Folder Manager**: Open the **Library** window from the top menu to browse `~`, mounted drives, or `Library`—toggle folders in or out with checkboxes, or remove saved roots with a single click (`X`).
- **Instant Audio / Video Pre-Filters**: Toggle **Audio** and **Video** directly in the Library view (green when active, red strikethrough when disabled, with hover hints) to filter music formats (`MP3`, `FLAC`, `OGG`, `WAV`, `M4A`) or video containers (`MKV`, `MP4`, `WEBM`, `AVI`, `TS`, etc.) while automatically hiding empty folders.
- **Scoped Navigation**: Keeps directory navigation strictly within your configured Library roots without leaking into temporary or system folders.

## ⌨ Keyboard Shortcuts

| Key | Action |
| :--- | :--- |
| **Space** | Play / Pause |
| **f** | Toggle Expanded Window / Fullscreen |
| **Ctrl + F** | Fullscreen with overlay controls and playlist |
| **Left / Right Arrow** | Folder navigation (Explorer) / Seek backward or forward |
| **Up / Down Arrow** | Navigate in the active list |
| **Enter** | Open folder or start playback |
| **S** | Open recursive search in Explorer (`+include -exclude`, `*`, `?`) |
| **Delete** | Delete selected items in Explorer or Playlist |
| **Ctrl + Z** | Undo last playlist removal (session-wide) |
| **Double Click (Player)** | Toggle Fullscreen |
| **Right Click** | Context menu (Rename / Delete) |
| **q** | Quit application |

## 🛠 Prerequisites & Building (Linux)

### System Dependencies

Make sure **Rust (`cargo`)**, **libmpv** development libraries, **`parec`** (provided by `pipewire-pulse` or `pulseaudio-utils`) for the real-time VU meter, and optionally **`ffmpeg`** (for embedded album art extraction) are installed:

```bash
# Arch Linux / Manjaro
sudo pacman -S rust mpv pipewire-pulse ffmpeg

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

*(Optional)* Copy `scripts/cargo-archpkg` to `~/.cargo/bin/` to build packages via `cargo archpkg` or `cargo archpkg v3`.

## 📄 License

Project developed by **abrasion66**.
