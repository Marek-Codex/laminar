# Changelog

All notable changes to **Laminar** are documented in this file.

The wire protocol (`Laminar Native v1`) remains backwards-compatible across all `1.x` releases; see [docs/PROTOCOL.md](docs/PROTOCOL.md).

## [1.2.2] — 2026-12-23

### Changed & Fixed
- **OBS Studio 33+ flattened packaging:** Switched OBS plugin ZIP/installer output to `obs-laminar\obs-laminar.dll` + `data\` (no `bin\64bit\`).
- **Safe upgrade cleanup:** `install.ps1` and the Inno Setup installer detect and safely remove obsolete legacy `bin\64bit\` files after successful installation (with OBS closed).
- **Portable OBS documentation:** Updated `README.md` ZIP instructions for both standard (`C:\ProgramData\obs-studio\plugins\`) and portable (`<OBS root>\plugins\`) OBS installs.
- **Hygiene:** Removed local workstation path references from `laminar-monitor` design-token comments.

## [1.2.1] — 2026-12-21

### Changed
- **Laminar Monitor — PlexusOS "Smoke" Redesign (`Direct2D` + `DirectWrite`):**
  - Replaced GDI chrome with hardware-accelerated anti-aliased **Direct2D + DirectWrite** (`Segoe UI Variable Text` / `Cascadia Mono`), keeping the standalone zero-dependency binary lightweight with `0` Qt6 / `0` Spout DLL dependencies.
  - Applied the exact **PlexusOS "Smoke"** charcoal palette (`#0B0C0E` ink, `#111215` panel, `#17181C` raised, `#1E2024` lift, `#ECEDEF`/`#A4A7AE`/`#7C8088` text, hairline alpha borders, `#3CA0FF` accent, `#A03CFF`/`#B978FF` violet badges, `#9E0B1F`/`#F0566B` crimson/ember states).
  - Added frameless Windows 11 custom chrome (`WM_NCCALCSIZE`, `WM_NCHITTEST` resize/drag/Snap, Per-Monitor DPI v2 + `WM_DPICHANGED`, rounded corners, subtle charcoal border) with a 40 px title bar, **PlexusMark** interlocked vector logo, `46×40` caption buttons (crimson close hover), open sidebar, and signature `rounded-tl-2xl` workspace panel.
  - Added `40×22` pill `Switch` toggles (`Alpha Grid` and `Cross-GPU`), anti-aliased sparkline with soft `#3CA0FF` area fill, and rounded pill audio meter bars with peak-hold ticks.
  - Updated D3D11 viewport clear color to `#0B0C0E` so letterboxed frames blend seamlessly into the Smoke shell.

## [1.2.0] — 2026-12-21

### Added
- **Laminar Monitor (`laminar-monitor.exe`):** Standalone zero-dependency pure-Rust Win32 + Direct3D 11 (`IDXGISwapChain1`) GPU & synced-audio inspector matching the Plexus Forge smoky-dark `#3CA0FF` aesthetic (`0` Qt6 / `0` Spout DLL dependencies):
  - Auto-discovering live sender sidebar with `LAMINAR`, `DUAL`, and `SPOUT2` protocol badges and audio indicator.
  - Zero-copy D3D11 SwapChain preview with aspect-preserving letterboxing, toggleable **checkerboard transparency backdrop**, and automatic **HDR16F / PQ / scRGB tone-mapping**.
  - Real-time stream & GPU telemetry (resolution, format, alpha, color space, FPS, avg/P99 `ms`, frame counter, GPU adapter name, 60-sample frame-time sparkline, `Zero-Copy NT` / `Cross-GPU Mirror` / `Spout2 Legacy` badge).
  - Live `Mono`–`7.1` synced PCM audio meters with smoothed RMS, peak-hold ticks, and dBFS readouts.
  - Built-in toggleable animated Premultiplied-alpha + 440 Hz stereo audio loopback test card (`Space`), **Force Cross-GPU** toggle, **Clean Orphans**, and `F5`/`C` shortcuts.
- **Shared GPU adapter helper:** Extracted `device_adapter_name()` into `laminar-d3d11` and reused it in both `laminar-cli` and `laminar-monitor`.
- **Packaging & Installer:** Added `laminar-monitor-1.2.0-windows-x64.zip`, bundled `laminar-monitor.exe` into the SDK ZIP and Inno Setup 6 installer (with Start Menu shortcut under *Plexus Forge*), and included it in PE import auditing and CI.
- **Unit tests:** Added `laminar_monitor::telemetry` tests covering frame-time FPS/avg/P99 tracking, 7.1 audio meter ballistics/decay, and aspect-fit letterboxing/pillarboxing.

## [1.1.0] — 2026-12-21

### Added
- **2-Way OBS Audio Transmission**:
  - **Tools → Laminar Program Output** now broadcasts any OBS output audio mix (**Track 1–6**, or *Disabled (Video Only)*) via `obs_add_raw_audio_callback` into the lock-free Laminar audio ring.
  - **Laminar Video Output** filter now includes an **Include Audio** toggle (enabled by default) that captures the attached source's audio via `obs_source_add_audio_capture_callback`, safely retaining the parent source with `obs_source_get_ref` / `obs_source_release`.
  - Added thread-safe **`LaminarAudioSender`** (`Clone + Send + Sync`) with non-blocking `try_submit_audio` in `laminar-d3d11` so real-time audio callbacks can submit PCM concurrently alongside video rendering on the graphics thread.
- **Multichannel OBS Audio Capture (up to 7.1)**:
  - `Laminar Capture` now forwards `Mono`, `Stereo`, `2.1`, `4.0`, `4.1`, `5.1`, and `7.1` layouts (mapped via `channels_to_obs_speakers`).
- **Automatic Backup Sender Failover**:
  - Added a **Backup Sender** selector under *Show Advanced Options* in `Laminar Capture`. When the primary sender disconnects, Laminar automatically switches to the backup sender and probes the primary every 30 render frames for seamless recovery.
- **OBS Frontend Hotkeys**:
  - Registered **Start Laminar Program Output** / **Stop Laminar Program Output** hotkey pair in **Settings → Hotkeys**, persisted cleanly via `obs_frontend_add_save_callback` and synced live to the Program Output dialog.
- **Reproducible GPU & Audio Benchmarks (`laminar-cli bench`)**:
  - Added `laminar-cli bench [--frames <n>]` measuring `1080p BGRA8`, `1440p BGRA8`, `4K RGBA16F HDR`, `1080p Cross-GPU Fallback`, and `48 kHz Stereo Audio` round-trip latency (`p50`, `p99`, max FPS/s).
  - Published real hardware-measured results in `README.md`.
- **Tests**:
  - Added hardware-GPU E2E test `e2e_concurrent_audio_sender_and_multichannel_5_1`.

## [1.0.0] — 2026-12-20

### Added
- Initial public release of **Laminar** (`Laminar Native v1` zero-copy D3D11/DXGI transport + built-in wire-compatible Spout2 IPC with zero `SpoutLibrary.dll`).
- Triple-buffered NT handle texture sharing with shared `ID3D11Fence` GPU-timeline sync, explicit alpha/color metadata, lock-free multi-reader `f32` PCM audio ring (`65,536` frames × up to 8 ch), lazy cross-GPU staging mirror, and automatic dead-PID reaping.
- Native **OBS Studio 33+** plugin (`obs-laminar.dll`) with Plexus Forge Qt6 UI: `Laminar Capture` source, `Laminar Video Output` filter, and **Tools → Laminar Program Output...**.
- Multi-language SDK (`laminar.dll` + C99/C++17 headers, CMake config, C#/.NET/Unity & Python zero-dep bindings, runnable examples, `docs/PROTOCOL.md`, `docs/INTEGRATION.md`).
- `laminar-cli` diagnostics (`list`, `clean`, `test-send`).
- Inno Setup 6 installer, portable ZIPs, PE import/export audit, and GitHub Actions CI.
