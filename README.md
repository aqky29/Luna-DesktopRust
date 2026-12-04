# Luna Desktop (Rust + GPUI)

Native GPU-accelerated desktop client for **Luna**, forked from [`miqdadbadjuber/luna`](https://github.com/miqdadbadjuber/luna) and built with Rust + [GPUI](https://github.com/zed-industries/zed/tree/main/crates/gpui) (`gpui-kit`) paired with Luna's local Python FastAPI processing engine.

## What's New in This Fork

- **Native Rust + GPUI Desktop Client (`crates/`):**
  - Smooth GPU-accelerated interface for Downloader, AI Short Clips, Workspace, Interactive AI Clipper Canvas (pan/zoom, bezier pipeline cables, inline 30 FPS video+audio playback), Studio, and Settings.
  - Managed local Python sidecar on an ephemeral loopback port with automatic Windows Job Object cleanup.
- **Gaming & Podcast Framing Layouts (Full HD Video & AI Short Clips):**
  - **Gaming (`layout_mode="gaming"`):** Auto-detects streamer facecam using OpenCV YuNet and stacks it cleanly on top (~36%) above center-cropped gameplay (~64%) in a single FFmpeg pass.
  - **Podcast (`layout_mode="podcast"`):** Automatically detects 2-speaker wide shots for a crisp 50/50 vertical split-screen, or switches to active-speaker face tracking on single-camera shots.
- **Studio Subtitle Styles & Free Drag Positioning:**
  - 5 built-in styles rendered live in Studio preview and burned via ASS on export: **Selene**, **Pulse** (word-by-word viral gold pop), **Neon** (word-by-word emerald glow), **Box** (opaque cinema pill), and **Editorial** (warm ivory italic).
  - Free drag subtitle placement with magnetic center snap guides and exact aspect-ratio-fitted vertical preview.

## Repository Layout

- `crates/luna-core`: Shared typed API models and backend/media path resolution.
- `crates/luna-bridge`: Managed Python sidecar supervisor and async HTTP client.
- `crates/luna-media`: Real-time FFmpeg BGRA video/audio player, filmstrip decoder, FFprobe inspection, and timeline math.
- `crates/luna-ui`: Obsidian dark theme and GPUI views (`Home`, `Workspace` + AI Clipper Canvas, `Studio`, `Settings`).
- `crates/luna-app`: Desktop executable (`luna-desktop`).
- `luna/`: Local-first Python FastAPI backend, yt-dlp/FFmpeg/OpenCV clipper pipeline, and Studio export service.
- `tests/`: Python backend unit and FFmpeg integration tests.

## Quick Start (Windows)

### 1. Set up the Python backend environment

```powershell
python -m venv .venv
.\.venv\Scripts\pip install -r requirements.txt
```

Make sure `ffmpeg` and `ffprobe` are installed and available on `PATH` (Luna also supports automatic FFmpeg setup).

### 2. Build & run Luna Desktop (Rust + GPUI)

```powershell
# Using the helper script (Windows LLVM-MinGW toolchain):
.\run-desktop.ps1

# Or directly with Cargo:
cargo run -p luna-app
```

Luna Desktop automatically detects `luna/app.py` in the repository root and spawns the local backend sidecar. You can override the backend directory with `LUNA_BACKEND_DIR` or connect to a running server with `LUNA_URL`.

## Running Tests

```powershell
# Rust workspace tests
cargo test -p luna-core -p luna-media -p luna-bridge

# Python backend tests
.\.venv\Scripts\python.exe -m unittest tests.test_layout_modes tests.test_video_format_options tests.test_subtitle_sync_v203 -v
```

## Credits & License

Forked from [Luna](https://github.com/miqdadbadjuber/luna) by Miqdad Badjuber. See [LICENSE](LICENSE) and [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) for license details.
