<div align="center">

# Laminar

<img src="https://count.getloli.com/@marek-codex.laminar?theme=booru-lewd" alt="README image loads — anime counter" width="480" />

<br />

[![CI](https://img.shields.io/github/actions/workflow/status/Marek-Codex/laminar/ci.yml?branch=main&style=flat-square&label=CI&logo=githubactions&logoColor=white)](https://github.com/Marek-Codex/laminar/actions/workflows/ci.yml)
[![Latest Release](https://img.shields.io/github/v/release/Marek-Codex/laminar?style=flat-square&color=3CA0FF&label=Release)](https://github.com/Marek-Codex/laminar/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/Marek-Codex/laminar/total?style=flat-square&color=A03CFF&label=Downloads)](https://github.com/Marek-Codex/laminar/releases)
[![Stars](https://img.shields.io/github/stars/Marek-Codex/laminar?style=flat-square&color=F0B35A&label=Stars)](https://github.com/Marek-Codex/laminar/stargazers)
![OBS Studio 33+](https://img.shields.io/badge/OBS%20Studio-33%2B-3CA0FF?style=flat-square&logo=obsstudio&logoColor=white)
![Rust](https://img.shields.io/badge/Built%20with-Rust-A03CFF?style=flat-square&logo=rust&logoColor=white)
![Windows x64](https://img.shields.io/badge/Windows-x64-07111C?style=flat-square&logo=windows&logoColor=white)
[![License: MIT](https://img.shields.io/badge/license-MIT-4ED6A7?style=flat-square)](LICENSE)
[![Twitch](https://img.shields.io/badge/Twitch-marekcodex-A03CFF?style=flat-square&logo=twitch&logoColor=white)](https://twitch.tv/marekcodex)
[![Ko-fi](https://img.shields.io/badge/Ko--fi-Support%20Plexus%20Forge-3CA0FF?style=flat-square&logo=kofi&logoColor=white)](https://ko-fi.com/marekcodex)

</div>

A zero-copy Windows GPU video and lock-free synced PCM audio IPC framework, multi-language SDK, and native **OBS Studio 33+** plugin — with **100% built-in Spout2 wire compatibility** and zero `SpoutLibrary.dll` dependency. Built by **Plexus Forge** (**MarekCodex**).

> Spout2 did a ton of heavy lifting for Windows streamers and VTuber apps over the years, but it still runs on legacy 32-bit share handles, carries no explicit alpha/HDR metadata, has no synced audio lane, and leaves ghost senders behind when apps crash. I wanted a clean, modern Rust alternative you can drop straight into OBS today — where every existing Spout2 app just works out of the box, and devs get a zero-risk **Dual mode** upgrade path.

---

## Laminar v1 vs. Spout2

| Feature | Spout2 | Laminar v1 |
| --- | --- | --- |
| GPU texture sharing | Legacy 32-bit `GetSharedHandle` | Triple-buffered **NT handles** (`CreateSharedHandle`) |
| Synchronization | `IDXGIKeyedMutex` / named mutex | Shared **`ID3D11Fence`** GPU-timeline sync (+ bounded `8 ms` Spout2 wait) |
| Alpha & color metadata | Implicit / guessed from DXGI format | Explicit **Premultiplied / Straight / Opaque** + **sRGB / Linear / HDR10 PQ / scRGB** |
| Synced audio IPC | None | Lock-free multi-reader interleaved `f32` PCM ring (`65,536` frames × up to 8 ch) |
| Cross-GPU adapters | Fails or requires manual copy | Lazy on-demand CPU staging mirror (`0%` CPU cost on same GPU) |
| Crashed sender cleanup | Leaves stale names in `SpoutSenderNames` | Automatic **dead-PID reaping** (+ `laminar-cli clean`) |
| External runtime DLLs | Requires `SpoutLibrary.dll` | **Zero** (`obs-laminar.dll` ~409 KB; `laminar.dll` zero Qt6/Spout deps) |
| Existing Spout2 apps | Native | **100% wire-compatible** (Dual mode broadcasts both simultaneously) |

---

## For Streamers (OBS Studio 33+)

### Installation

1. **Windows Installer (Recommended):** Download **`obs-laminar-1.2.2-windows-x64-installer.exe`** from [Releases](https://github.com/Marek-Codex/laminar/releases), close OBS Studio, and run it.
   - Installs both the OBS Studio 33+ plugin and **Laminar Monitor** (with a Start Menu shortcut under *Plexus Forge*), detects running OBS, and registers cleanly in Windows **Installed Apps**.
2. **Portable ZIPs:** Close OBS Studio and extract **`obs-laminar-1.2.2-windows-x64.zip`** into:
   - **Standard Windows OBS:** `C:\ProgramData\obs-studio\plugins\` → `C:\ProgramData\obs-studio\plugins\obs-laminar\obs-laminar.dll` + `data\`
   - **Portable OBS (`portable_mode` / `--portable`):** `<OBS root>\plugins\` *(portable OBS ignores `ProgramData`)*
   - If upgrading via ZIP from an older release, delete any legacy `obs-laminar\bin\64bit\` folder after extracting so OBS loads only the new flattened DLL without a legacy warning.
   - Or grab standalone **`laminar-monitor-1.2.2-windows-x64.zip`** for the GPU/audio inspector.

### What You Get Inside OBS

- **Sources → `Laminar Capture`** — Designed to feel immediately familiar if you've used Spout2:
  - **Sender** (defaults to *Use first available sender*, also includes *Follow active Spout2 sender* and every live Laminar/Spout2 feed)
  - **Refresh Sender List**
  - **Composite Mode** (*Auto (Default)*, *Premultiplied Alpha*, *Straight Alpha*, *Opaque*)
  - **`Show Advanced Options`** *(collapsed by default)* — exposes *Backup Sender* (auto-failover with automatic primary recovery), *Color Space*, *When Sender Disconnects*, and *Receive Synced Audio* (Mono through **7.1**, stays active automatically while collapsed)
- **Source Effect Filters → `Laminar Video Output`** — Share any single source or scene zero-copy in Dual, Laminar-only, or Spout2-only mode, with an **Include Audio** toggle (on by default).
- **Tools → `Laminar Program Output...`** — Clean Plexus Forge Qt6 settings window with live `LIVE · W×H` status pill, selectable **Audio Track (Track 1–6 or Video Only)**, **Settings → Hotkeys** start/stop pair, frame counter, active stream inspector, and one-click **Clean Orphans**.

---

## Laminar Monitor (Standalone GPU & Audio Inspector)

Inspect any live **Laminar v1**, **Dual**, or legacy **Spout2** feed without opening OBS. Built in pure Rust with native **Win32 + Direct3D 11** (`0` Qt6 / `0` Spout DLL dependencies):

- **Live sender sidebar** with protocol badges (`LAMINAR`, `DUAL`, `SPOUT2`), resolution/format, and audio indicator.
- **Zero-copy D3D11 SwapChain viewport** with aspect-preserving letterboxing, toggleable **checkerboard alpha backdrop**, and automatic **Reinhard HDR16F / PQ / scRGB tone-mapping**.
- **Real-time telemetry & sparkline:** FPS, average/P99 frame interval `ms`, frame counter, `Zero-Copy NT` vs `Cross-GPU Mirror` vs `Spout2 Legacy` badge, and DXGI GPU adapter name.
- **Live `Mono`–`7.1` synced audio meters** with peak-hold bars and dBFS readouts.
- **Built-in loopback test card (`Space`)** + **Force Cross-GPU toggle** + **Clean Orphans** + `F5` refresh + `C` alpha grid toggle.

---

## Performance Benchmarks

Measured locally with `.\laminar-cli.exe bench --frames 500` on **NVIDIA GeForce RTX 5060 Ti** (`500` iterations after `20` warmup frames, single-process standalone D3D11 sender → receiver):

| Scenario | p50 (µs) | p99 (µs) | Max FPS/s | Delivered |
| --- | ---: | ---: | ---: | ---: |
| `1920x1080 BGRA8` (Zero-Copy NT Handle + Fence) | 19.1 | 123.3 | 52,356 | 500/500 |
| `2560x1440 BGRA8` (Zero-Copy NT Handle + Fence) | 19.8 | 159.8 | 50,505 | 500/500 |
| `3840x2160 RGBA16F HDR` (Zero-Copy NT Handle + Fence) | 159.7 | 374.7 | 6,262 | 500/500 |
| `1920x1080 BGRA8` (Cross-GPU Staging Fallback) | 1,626.3 | 2,674.3 | 615 | 500/500 |
| `48 kHz Stereo Audio` (`480` frames / `10 ms` chunk) | 1.4 | 7.8 | 714,286 | 500/500 |

> Numbers measure CPU-side submit + poll round-trip latency (including fence/copy scheduling), not end-to-end display scan-out. Run `laminar-cli.exe bench --frames 500` to reproduce on your own GPU.

---

## For Developers (Multi-Language SDK)

Download **`laminar-sdk-1.2.2-windows-x64.zip`** from [Releases](https://github.com/Marek-Codex/laminar/releases). It includes `laminar.dll`, `laminar.dll.lib`, `laminar-cli.exe`, `laminar-monitor.exe`, C99 & C++17 headers, a relocatable CMake config, C#/.NET/Unity & Python bindings, runnable examples, and the frozen wire protocol spec.

- **Changelog:** [CHANGELOG.md](CHANGELOG.md)
- **Integration Guide:** [docs/INTEGRATION.md](docs/INTEGRATION.md)
- **Frozen Wire Spec:** [docs/PROTOCOL.md](docs/PROTOCOL.md)
- **CMake:** `find_package(Laminar REQUIRED)` → links `Laminar::laminar`

### C++17 RAII (`include/laminar.hpp`)

```cpp
#include "laminar.hpp"

auto sender = laminar::Sender::create_cpu("My App", LAMINAR_BROADCAST_DUAL);
sender.submit_pixels(bgra.data(), width, height, width * 4);
```

### C# / .NET / Unity (`bindings/csharp/Laminar.cs`)

```csharp
using PlexusForge.Laminar;

using var sender = LaminarSender.CreateCpu("My Unity App", BroadcastMode.Dual);
sender.SubmitPixels(bgraBytes, width, height, width * 4);
```

### Python (`bindings/python/laminar.py`, zero deps)

```python
import laminar

with laminar.Sender("My Python Tool", mode=laminar.BroadcastMode.DUAL) as sender:
    sender.submit_pixels(bgra_bytes, width, height, width * 4)
```

### C99 (`include/laminar.h`)

```c
#include "laminar.h"

LaminarSender *s = laminar_sender_create_cpu("My C App", LAMINAR_BROADCAST_DUAL,
                                             LAMINAR_ALPHA_PREMULTIPLIED, LAMINAR_CS_SRGB);
laminar_sender_submit_rgba(s, pixels, width, height, width * 4, 87 /* BGRA8 */, laminar_now_ns());
laminar_sender_destroy(s);
```

---

## CLI Diagnostics (`laminar-cli`)

```powershell
.\laminar-cli.exe list                     # Show all active Laminar & Spout2 senders
.\laminar-cli.exe list --json              # Machine-readable stream list
.\laminar-cli.exe test-send --name "Test"  # Animated alpha test card + 440 Hz stereo audio
.\laminar-cli.exe bench --frames 500       # Reproducible GPU + audio latency benchmark
.\laminar-cli.exe clean                    # Reap dead/orphaned Laminar & Spout2 slots
```

---

## Architecture & Workspace Layout

```text
laminar/
  crates/
    laminar-proto/    # Wire protocol, 128-bit ID hashing, dead-PID GC, Spout2 IPC, audio ring
    laminar-d3d11/    # Zero-copy D3D11/DXGI engine + hardware GPU E2E tests
    laminar-ffi/      # C99 ABI runtime (laminar.dll)
    laminar-cli/      # Diagnostics, orphan cleaner, benchmarks, and animated test-card sender
    laminar-monitor/  # Standalone zero-dependency Win32 + D3D11 GPU & audio inspector
    obs-laminar/      # Rust OBS Studio 33+ backend (staticlib linked into obs-laminar.dll)
  ui/                 # Plexus Forge Qt6 frontend (Program Output dialog)
  include/            # laminar.h, laminar.hpp, obs_laminar_bridge.h
  cmake/              # Relocatable LaminarConfig.cmake
  bindings/           # Single-file C#/.NET/Unity & Python ctypes wrappers + manifests
  examples/           # C99, C++17, C#, and Python runnable examples
  docs/               # PROTOCOL.md (frozen v1 spec) and INTEGRATION.md
  installer/          # Inno Setup 6 script and PE-audited packaging script
```

---

## Building from Source

Requires **Windows x64**, **Rust** (`stable-x86_64-pc-windows-msvc`, pinned in `rust-toolchain.toml`), **Visual Studio 2022 Build Tools** (MSVC + CMake/Ninja), and **Inno Setup 6** (for the installer).

```powershell
# Run Rust unit + hardware-GPU E2E tests
cargo test --workspace --target x86_64-pc-windows-msvc

# Build obs-laminar.dll (requires OBS 33 + Qt 6.11.1 in .deps/), laminar.dll, and laminar-cli.exe
powershell -ExecutionPolicy Bypass -File .\scripts\build.ps1

# Package release ZIPs, Inno Setup 6 installer, PE audit, and SHA256SUMS.txt
powershell -ExecutionPolicy Bypass -File .\installer\package.ps1

# Install locally into C:\ProgramData\obs-studio\plugins\obs-laminar\
powershell -ExecutionPolicy Bypass -File .\install.ps1
```

---

## Stats & Star History

<div align="center">
<a href="https://star-history.com/#Marek-Codex/laminar&Date">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/svg?repos=Marek-Codex/laminar&type=Date&theme=dark" />
    <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/svg?repos=Marek-Codex/laminar&type=Date" />
    <img alt="Laminar Star History Chart" src="https://api.star-history.com/svg?repos=Marek-Codex/laminar&type=Date" width="600" />
  </picture>
</a>

<br />

![Last Commit](https://img.shields.io/github/last-commit/Marek-Codex/laminar?style=flat-square&color=3CA0FF&label=Last%20Commit)
![Repo Size](https://img.shields.io/github/repo-size/Marek-Codex/laminar?style=flat-square&color=A03CFF&label=Repo%20Size)
![Commit Activity](https://img.shields.io/github/commit-activity/m/Marek-Codex/laminar?style=flat-square&color=4ED6A7&label=Commits%2Fmo)

</div>

> The README badges and anime counter are external images served by Shields.io and Moe Counter; the counter tracks image loads, not unique installs.

---

## Community & Support

Built by **MarekCodex** under **Plexus Forge** for the **Codex Plexus** community (*Guardians of Codex*).

- **Twitch:** [twitch.tv/marekcodex](https://twitch.tv/marekcodex)
- **Hub:** [marekcodex.tv](https://marekcodex.tv)
- **Ko-fi:** [ko-fi.com/marekcodex](https://ko-fi.com/marekcodex)

Licensed under the [MIT License](LICENSE).
