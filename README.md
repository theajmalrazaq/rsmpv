# rsmpv

A native desktop video player written in Rust. **mpv** (`libmpv`) does the heavy lifting — demuxing,
decoding, audio output, subtitles, seeking and timing — while **Rune** draws the entire GPU-rendered
interface and delivers input.

Video stays on the GPU end to end: libmpv decodes with hardware acceleration (VAAPI on Linux) and
renders through its **OpenGL render API** into an RGBA8 FBO on a surfaceless EGL context. That
texture is exported as a **dmabuf** and handed zero-copy to Rune's Vulkan `NativeSurface`, so the
picture lives inside the Rune window with glass panels and a cinematic chrome-over-video layout.
Each render also exports an EGL native fence (`sync_file`): Rune waits on the GPU side when its
Vulkan driver supports `VK_KHR_external_semaphore_fd`, while the render thread bounds its GL queue
to one frame in flight instead of stalling every frame in `glFinish`. If EGL native fences are
unavailable, it falls back to `glFinish`; if dmabuf export/import is unavailable, frames are read
back once per frame; if EGL/OpenGL cannot start, the player falls back to libmpv's software render
API. The active path is shown in the Settings panel.

## Features

- Full-window player with a dark, cinematic overlay UI (glass top/bottom scrims, glass popover panels).
- Playback controls: play/pause, ±10 s skip, scrub bar with drag-to-seek, volume slider and mute, loop.
- **Playlist / queue**: pass several files or folders on the command line or drop multiple
  files/folders onto the window; folders are expanded recursively into sorted media files. Use the
  top-bar playlist button to open the queue and click any item to jump, `N` / `B` for next/previous,
  and let playback auto-advance when a file ends. Toggle **Shuffle** (`X`) and **Repeat playlist**
  (`R`); `L` still loops the current file.
- **Resume playback & recent files**: playback positions and the recent list are saved to
  `$XDG_STATE_HOME/rsmpv/state.tsv` (default `~/.local/state/rsmpv/state.tsv`). Reopening a file with
  a saved position pauses on a cover with **Resume from mm:ss** and **Start over** buttons, and the
  landing screen lists recent files with their saved timestamp.
- **Video chapters**: chapter segments on the seek bar, current chapter label, a scrollable chapter
  panel with click-to-jump, and `PageUp` / `PageDown` chapter navigation.
- **Streaming links**: pass a URL on the command line or copy one to the clipboard and press `U` /
  `Ctrl+U` (or the landing screen's **Paste link** button). HLS/DASH/RTSP support follows the
  installed libmpv/ffmpeg build; page URLs such as YouTube need `yt-dlp` available to mpv.
- **Screenshot**: press `P` / `Ctrl+P` to save a frame PNG to `~/Pictures` (or `$HOME`).
- **Timeline hover previews**: resting the pointer on the scrub bar shows a floating preview frame
  with the chapter title and timestamp. A lightweight background libmpv instance seeks and renders
  the preview without interrupting playback.
- **Keyboard shortcuts** panel: press `?` (or click the keyboard icon in the top bar) to list every
  shortcut; `Esc` or `?` closes it.
- **Playback speed** panel: `0.5x · 0.75x · 1x · 1.25x · 1.5x · 2x`.
- **Audio and subtitles** panel: pick audio tracks, toggle subtitles/off, auto-sync, subtitle scale,
  and load external subtitle files (`.srt`, `.vtt`, `.ass`, …).
- **Settings** panel: quality (Native default renders at the physical pixel size of the displayed
  video rectangle with no resolution cap, plus 1080p / 720p / 480p caps for low-power machines),
  picture fit (`Fit` / `Fill` / `Stretch`), sound, loop, fullscreen, and open media.
- Drag and drop one or many files/folders (or a URL copied as a link and pasted via `U`) to play
  them; native open-file dialog (`O` / `Ctrl+O`).
- Audio-only files get an ambient artwork stage. Paused playback shows a cinematic cover over the
  paused frame with title, metadata and a resume button; loading shows a warm cover with
  "Starting playback".
- `Ends at HH:MM` hint computed from the remaining playback time.

## Install (prebuilt from GitHub Actions)

The Linux x64 release is built on GitHub Actions. After a workflow run has finished:

```bash
gh run download --repo theajmalrazaq/rsmpv --name rsmpv-linux-x64 --dir /tmp/rsmpv-dl
tar -xzf /tmp/rsmpv-dl/rsmpv-linux-x64.tar.gz -C /tmp/rsmpv-dl
/tmp/rsmpv-dl/rsmpv-linux-x64/install.sh
```

`install.sh` installs `rsmpv` to `~/.local/bin`, the icon to
`~/.local/share/icons/hicolor/scalable/apps/rsmpv.svg` and a desktop entry (with video/audio MIME
associations) to `~/.local/share/applications/rsmpv.desktop`.

Runtime requirements: `libmpv` (e.g. `libmpv2` / `libmpv.so.2`), a Vulkan-capable GPU driver, and a
Wayland (or X11) session. For the zero-copy GPU path, Mesa EGL with `EGL_MESA_image_dma_buf_export`
(and ideally `EGL_ANDROID_native_fence_sync` for fence handoff) and a DRM render node
(`/dev/dri/renderD128`, needed for direct VAAPI decode/import) are used when present; the player
still works without them via `glFinish`, GPU readback or the software fallback.

## Build from source

```bash
# Ubuntu / Debian build dependencies
sudo apt-get install -y libmpv-dev pkg-config

cargo build --release
./target/release/rsmpv /path/to/video.mp4
```

Or run `./install.sh` from the repository root after building.

Release builds disable Rune's default feature set and enable only what the player uses
(`full-runtime`, `native-surface`, `native-file-dialog`, full text with embedded Inter, icons,
retained paint/partial damage, and X11 compatibility), and strip the release binary. That drops
Rune's web/media/PDF/spellcheck/animation/headless tooling stacks from the release artifact. For
local debug scene snapshots, opt back into Rune's dev tooling explicitly:

```bash
cargo run --features dev-tools -- --scene playing --snap out.png
```

## Usage

```bash
rsmpv                         # open the window, then drop files or press O
rsmpv video.mp4               # start playing a file
rsmpv a.mp4 b.mkv ~/Videos    # build a queue from files and folders
```

### Keyboard shortcuts

| Key | Action |
| --- | --- |
| `Space` | Play / pause (opens a file when idle) |
| `←` / `→` | Seek ∓10 seconds |
| `↑` / `↓` | Volume ±5% |
| `<` / `>` (or `[` / `]`) | Speed down / up |
| `S` | Cycle playback speed |
| `M` | Mute / unmute |
| `L` | Toggle loop current file |
| `N` / `B` | Next / previous playlist item |
| `R` | Toggle repeat playlist |
| `X` | Toggle shuffle playlist |
| `C` | Audio & subtitles panel |
| `?` | Keyboard shortcuts panel |
| `F` | Toggle fullscreen |
| `O` / `Ctrl+O` | Open media file |
| `U` / `Ctrl+U` | Open streaming URL from clipboard |
| `P` / `Ctrl+P` | Save screenshot to `~/Pictures` |
| `PageUp` / `PageDown` | Previous / next chapter |
| `0` | Jump to start |
| `,` / `.` | Previous / next frame |
| `Esc` | Close panel, then leave fullscreen |

## Layout

- `src/main.rs` — module wiring and the Rune `AppSpec` entry point.
- `src/player.rs` — libmpv setup, app state, playlist/queue, resume/recent persistence, property
  polling, key handling and native open/subtitle dialogs.
- `src/render/` — the video render bridge:
  - `mod.rs` — render worker lifecycle, shared render targets, resolution selection and its tests;
  - `gpu.rs` — dmabuf zero-copy and GPU readback frame loop;
  - `sw.rs` — libmpv software renderer fallback;
  - `thumb.rs` — background hover-preview worker;
  - `ffi.rs`, `egl.rs`, `buffer.rs` — small safe wrappers that keep `unsafe` FFI/EGL/GL/alloc code
    isolated from the rest of the player.
- `src/ui/` — Rune interface: `theme.rs` (palette/type scale), `widgets.rs` (top/bottom chrome,
  scrub bar, hover preview), `panels.rs` (speed/audio/chapters/playlist/settings/shortcuts),
  `screens.rs` (landing, cover, audio stage, root view) and `scenes.rs` (headless preview scenes for
  `--scene playing|paused|speed|audio|chapters|playlist|resume|recent|settings|shortcuts|hover|loading|audioonly|empty --snap out.png`).
  Preview snapshots use Rune's dev tooling and require `--features dev-tools` in a debug build.
- `src/icons.rs` — Lucide icon set (ISC licence).
- `src/model.rs`, `src/util.rs`, `src/persist.rs`, `src/clock.rs` — shared value types, pure
  formatting/media/chapter helpers, saved-state parsing and the local-time wrapper. Unit tests live
  beside the pure logic they cover, not in `main.rs`.
- `packaging/` — desktop entry and app icon.
- `install.sh` — per-user installer.
- `.github/workflows/build.yml` — GitHub Actions Linux build, artifact upload and tag releases.

## Notes

- **Rune is pre-release and pinned to one commit.** The UI depends on Rune's git revision
  `5829e585e00e5fc57e385350ac45af458e11abe5` (default features off; the release build enables
  `native-file-dialog`, native surfaces, icons/text, retained paint and partial damage only). Rune
  has no stable API yet, so expect upgrade work when moving to a newer revision. The `dev-tools`
  Cargo feature adds Rune's `devtools` tooling for local scene snapshots.
- **`unsafe` is isolated.** The rest of the player is safe Rust; raw EGL/OpenGL/libmpv-render FFI,
  aligned allocation and the local-time call are confined to `src/render/ffi.rs`,
  `src/render/egl.rs`, `src/render/buffer.rs` and `src/clock.rs`, each behind safe wrappers.
- The render context must exist before a file is opened; `state()` waits for the render worker
  handshake before calling `loadfile` so mpv always configures video output.
- The render worker caches video dimensions and reads the physical window size / fit mode from
  atomics published by the UI thread, so it does not call back into mpv on every frame. Pushed
  video frames wake Rune's `NativeSurface` and present directly; `poll` only refreshes the overlay
  UI (clock/scrub bar at 10 Hz, full mpv metadata/tracks at 1 Hz), so the view tree is not rebuilt
  for every video frame. UI glass panels use translucent fills and subtle shadows rather than
  backdrop blur, keeping the dark warm-amber look cheap to composite over video.
- Diagnostic environment switches: `RSMPV_RENDER_DEBUG=1` logs the selected render path and
  fallback reasons, `RSMPV_RENDER_STATS=1` prints push/draw/backpressure/fence counters every two
  seconds (`fence_ok` exported fences, `finish` `glFinish` fallbacks), `RSMPV_NO_DMABUF=1` forces
  GPU readback, `RSMPV_NO_FENCE=1` forces the legacy `glFinish` sync path, and
  `RSMPV_SOFTWARE_RENDER=1` forces the software renderer.
- Native Wayland subsurface / mpv Vulkan output: Rune's pinned revision exposes `NativeView` for
  app-owned native views, but on Linux Wayland it hosts a `wl_subsurface` above Rune's canvas only
  (`NativeView::under_supported()` is `false`) and hides it whenever Rune UI overlaps it, which
  cannot preserve the current chrome-over-video overlays. mpv 0.42's Wayland VO creates its own
  toplevel (embedded `--wid` output is not available on Wayland), and libmpv's public render APIs
  are OpenGL and software rather than a host-Vulkan-surface renderer. A separate mpv window would
  drop the integrated controls and overlay layout, so the dmabuf → Rune `NativeSurface` path is the
  integrated zero-copy route used here.

## Licence

rsmpv itself is released under the [MIT License](LICENSE). The dependencies keep their own terms:

- **Rune** (UI framework) is MIT-licensed.
- **Lucide** icons are ISC-licensed (glyph paths are embedded in `src/icons.rs`).
- **libmpv / mpv** is dynamically linked at runtime. The `libmpv2` / `libmpv2-sys` crates are
  LGPL-2.1, while a system mpv package is typically built with GPL features and is
  `GPL-2.0-or-later AND LGPL-2.1-or-later`. MIT is compatible with both GPLv2 and LGPL-2.1 when
  libmpv is dynamically linked, so rsmpv does not need to relicense itself; if you redistribute a
  bundled libmpv build, comply with mpv's own licence terms for that binary.
