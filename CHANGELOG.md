# Changelog

All notable changes to **Laminar** are documented in this file.

The wire protocol (`Laminar Native v1`) remains backwards-compatible across all `1.x` releases; see [docs/PROTOCOL.md](docs/PROTOCOL.md).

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
