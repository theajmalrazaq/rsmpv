<p align="center">
  <img src="packaging/octoplay.svg" width="120" height="120" alt="Octoplay icon">
</p>

<h1 align="center">Octoplay</h1>

<p align="center">
  A native desktop video player built in Rust on <strong>mpv</strong> (<code>libmpv</code>) and the <strong>Rune</strong> UI.
</p>

<p align="center">
  <a href="#install-prebuilt-from-github-actions">Install</a> ·
  <a href="#features">Features</a> ·
  <a href="#performance">Performance</a> ·
  <a href="LICENSE">MIT License</a>
</p>

<p align="center">
  <img src="docs/demo.png" alt="Octoplay playing a video with overlay playback controls" width="900">
</p>

**mpv** (`libmpv`) does the heavy lifting — demuxing,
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

- Full-window player with a dark, blue-accented overlay UI matching the Octoplay icon (glass
  top/bottom scrims, glass popover panels).
- Playback controls: play/pause, ±10 s skip, scrub bar with drag-to-seek, volume slider and mute, loop.
- **Playlist / queue**: pass several files or folders on the command line or drop multiple
  files/folders onto the window; folders are expanded recursively into sorted media files. Use the
  top-bar playlist button to open the queue panel next to the icon and click any item to jump,
  `N` / `B` for next/previous,
  and let playback auto-advance when a file ends. Toggle **Shuffle** (`X`) and **Repeat playlist**
  (`R`); `L` still loops the current file.
- **Resume playback & recent files**: playback positions and the recent list are saved to
  `$XDG_STATE_HOME/octoplay/state.tsv` (default `~/.local/state/octoplay/state.tsv`). Reopening a file with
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
  paused frame with title, metadata and a resume button; loading shows a blue-tinted cover with
  "Starting playback".
- `Ends at HH:MM` hint computed from the remaining playback time.

## Install (prebuilt from GitHub Actions)

The Linux x64 release is built on GitHub Actions. After a workflow run has finished:

```bash
gh run download --repo theajmalrazaq/octoplay --name octoplay-linux-x64 --dir /tmp/octoplay-dl
tar -xzf /tmp/octoplay-dl/octoplay-linux-x64.tar.gz -C /tmp/octoplay-dl
/tmp/octoplay-dl/octoplay-linux-x64/install.sh
```

`install.sh` installs `octoplay` to `~/.local/bin`, the icon to
`~/.local/share/icons/hicolor/scalable/apps/octoplay.svg` and a desktop entry (with video/audio MIME
associations) to `~/.local/share/applications/octoplay.desktop`.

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
./target/release/octoplay /path/to/video.mp4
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

## Performance

Octoplay is not faster than mpv: mpv/libmpv does the playback underneath, and Octoplay adds a Rune
interface on top. On the same files, with hardware decoding enabled for every player, the current
build uses roughly 3 percentage points more CPU and about 32 MiB more peak memory than plain mpv;
VLC is leaner still on both clips. These are the measured numbers, not a claim that a Rust frontend
beats C/mpv.

Relative to the previous build (`3d709f7`), the current changes reduce CPU time by about 13–19%
and peak memory by 10–12 MiB, and roughly halve startup dropped frames. The main improvements are:

- The hover-preview engine (a second libmpv instance plus software renderer) is created lazily on
  the first preview request instead of at startup.
- The overlay UI polls at 4 Hz and metadata refreshes every 2 s while playing (down from 10 Hz and
  1 s); video frames still wake and present the surface directly.
- The embedded mpv ignores user configs and disables built-in scripts it does not use (keeping
  `ytdl_hook` for streaming URLs).
- Render targets wait 150 ms for resize to settle instead of rebuilding dmabufs for every
  intermediate size during initial map/resize; paused playback still re-renders the existing frame
  into the new targets.

Test setup: Intel UHD Graphics 620 (VAAPI / Intel iHD), 8 logical CPUs, PipeWire audio, and a
throwaway headless Sway 1.12 Wayland session (`WLR_BACKENDS=headless`) at 1920×1080 with scale
1.25 (1536×864 logical). No input devices were attached, so phantom touchpad input on this laptop
could not perturb the pointer or windowing. All players rendered a 960×620 floating window and
played the same clip for 30 s, three runs each (numbers are means of three). Two test clips were
used, both 30.03 s, 23.976 fps H.264 + AAC:

- **1080p**: 1920×1080, ~9.1 Mbps.
- **4K**: 3840×2160, ~22.6 Mbps — the same 1080p clip upscaled with `ffmpeg
  scale=3840:2160:flags=lanczos` and re-encoded with `libx264 -preset ultrafast -crf 20` (not a
  native 4K source). The 1080p clip was also re-encoded with the same x264 settings from a 1080p
  BluRay source, so these are relative comparisons rather than absolute BluRay-cost figures.

| Clip | Player | CPU (% of one core, mean) | Peak RSS (MiB) | Dropped / lost frames (mean) |
| --- | --- | ---: | ---: | ---: |
| 1080p | Octoplay before (`3d709f7`) | 10.0% | 247.8 | 5.3 (5–6) |
| 1080p | **Octoplay current** | **8.7%** | **236.2** | **2.0 (2–2)** |
| 1080p | mpv 0.42.0 | 6.0% | 203.6 | 0.0 (0–0) |
| 1080p | VLC 3.0.24 (Flathub) | 4.3% | 139.5 | 0.0 (0–0) |
| 4K upscale | Octoplay before (`3d709f7`) | 12.0% | 287.5 | 10.3 (6–15) |
| 4K upscale | **Octoplay current** | **9.7%** | **277.0** | **4.7 (4–5)** |
| 4K upscale | mpv 0.42.0 | 7.0% | 245.1 | 0.0 (0–0) |
| 4K upscale | VLC 3.0.24 (Flathub) | 5.0% | 197.9 | 0.0 (0–0) |

CPU is the time-averaged process CPU (user + system) as a percentage of one core, so it stays
below 100% because VAAPI decoding runs on the GPU and the CPU mainly handles UI, compositing and
audio. Peak RSS is the process high-water mark from GNU `time -v` (1.9) or `/proc` with the same
definition:

- **Octoplay** used release builds (`cargo build --release --locked`) of `3d709f7` and the current
  working tree, run with a fresh `XDG_STATE_HOME` and stopped with `timeout -s TERM 30s`. Hardware
  decode was confirmed with `OCTOPLAY_RENDER_DEBUG=1` (`GPU dmabuf active (1200x674, hwdec=vaapi)`).
  Dropped frames are libmpv's `frame-drop-count` from the final `OCTOPLAY_RENDER_STATS=1` log line;
  `decoder-frame-drop-count` was 0 in every run. The drop counter was constant across all 2 s stats
  ticks in every run — all drops occurred during initial window map/resize before the first tick.
  The `3d709f7` baseline predates the rename and used the equivalent `RSMPV_*` switches.
- **mpv** was `mpv --no-config --hwdec=auto --vo=gpu-next --gpu-context=wayland
  --keepaspect-window=no --force-window=yes --idle=yes --input-ipc-server=... clip`, measured with
  GNU `time -v`. `--keepaspect-window=no` keeps its window at 960×620 with letterboxing instead of
  shrinking it to 960×540. `frame-drop-count` and `decoder-frame-drop-count` were queried over IPC
  at 29 s (`decoder-frame-drop-count` was 0 in every run, `hwdec-current` was `vaapi`, and
  `frame-drop-count` was 0 in every run). Its window was focused/floated/resized at 3 s once
  playback was under way; doing that during initial map caused sporadic frame-drop spikes.
- **VLC** was `flatpak run --command=cvlc org.videolan.VLC -I rc --no-video-title-show
  --avcodec-hw=vaapi --no-osd clip` (through Sway's headless XWayland, since the flatpak only has
  the X11 socket permission); VLC's log confirmed `Using Intel iHD driver ... for hardware
  decoding`. Because `flatpak run` wraps VLC in `bwrap`, CPU time and `VmHWM` were sampled from
  the real `vlc.bin` `/proc` entry instead of GNU time, using the same CPU-time/wall-clock and peak
  RSS definitions. Its rc `stats` command at 29 s reported 0 `frames lost` in every run, and its
  window was focused/floated/resized at 3 s as well.

## Usage

```bash
octoplay                         # open the window, then drop files or press O
octoplay video.mp4               # start playing a file
octoplay a.mp4 b.mkv ~/Videos    # build a queue from files and folders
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
  UI (clock/scrub bar at 4 Hz, full mpv metadata/tracks at 2 s), so the view tree is not rebuilt
  for every video frame. UI glass panels use translucent fills and subtle shadows rather than
  backdrop blur, keeping the dark blue-and-white Octoplay palette cheap to composite over video.
- Diagnostic environment switches: `OCTOPLAY_RENDER_DEBUG=1` logs the selected render path and
  fallback reasons, `OCTOPLAY_RENDER_STATS=1` prints push/draw/backpressure/fence counters plus mpv
  `drop` (`frame-drop-count`) and `dec_drop` (`decoder-frame-drop-count`) every two seconds
  (`fence_ok` exported fences, `finish` `glFinish` fallbacks), `OCTOPLAY_NO_DMABUF=1` forces
  GPU readback, `OCTOPLAY_NO_FENCE=1` forces the legacy `glFinish` sync path, and
  `OCTOPLAY_SOFTWARE_RENDER=1` forces the software renderer.
- Native Wayland subsurface / mpv Vulkan output: Rune's pinned revision exposes `NativeView` for
  app-owned native views, but on Linux Wayland it hosts a `wl_subsurface` above Rune's canvas only
  (`NativeView::under_supported()` is `false`) and hides it whenever Rune UI overlaps it, which
  cannot preserve the current chrome-over-video overlays. mpv 0.42's Wayland VO creates its own
  toplevel (embedded `--wid` output is not available on Wayland), and libmpv's public render APIs
  are OpenGL and software rather than a host-Vulkan-surface renderer. A separate mpv window would
  drop the integrated controls and overlay layout, so the dmabuf → Rune `NativeSurface` path is the
  integrated zero-copy route used here.

## Licence

Octoplay itself is released under the [MIT License](LICENSE). The dependencies keep their own terms:

- **Rune** (UI framework) is MIT-licensed.
- **Lucide** icons are ISC-licensed (glyph paths are embedded in `src/icons.rs`).
- **libmpv / mpv** is dynamically linked at runtime. The `libmpv2` / `libmpv2-sys` crates are
  LGPL-2.1, while a system mpv package is typically built with GPL features and is
  `GPL-2.0-or-later AND LGPL-2.1-or-later`. MIT is compatible with both GPLv2 and LGPL-2.1 when
  libmpv is dynamically linked, so Octoplay does not need to relicense itself; if you redistribute a
  bundled libmpv build, comply with mpv's own licence terms for that binary.
