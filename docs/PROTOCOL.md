# Laminar v1 Wire Protocol Specification

**Status:** Frozen (`v1.0.0`)  
**Platform:** Windows x64 (D3D11.0+ / DXGI shared NT handles + `ID3D11Fence`)  
**Author:** Plexus Forge (MarekCodex)

Laminar v1 is a zero-copy GPU video and lock-free synced PCM audio IPC protocol for Windows. It runs independently with **built-in wire-level Spout2 compatibility** (zero dependency on `SpoutLibrary.dll`) so existing Spout2 senders and receivers interoperate out of the box.

---

## 1. Compatibility Guarantee

Within major version `1.x`:
- All `Local\Laminar*_v1` shared-memory layouts, magic values, and kernel object names remain binary-compatible.
- The C99 ABI exported by `laminar.dll` (`include/laminar.h`) is strictly append-only.
- Spout2 compatibility adheres to upstream `leadedge/Spout2` shared memory naming and locking rules.

---

## 2. Deterministic Sender ID Hashing

To avoid Win32 kernel name restrictions on spaces, slashes, or Unicode sender names, every UTF-8 sender name maps deterministically to a 32-character uppercase hex ID (`id_hex`):

```text
h1 = 0xcbf29ce484222325 (u64)
h2 = 0x84222325cbf29ce4 (u64)
for byte b in utf8_bytes(name):
    h1 = (h1 ^ b) * 0x00000100000001b3          (wrapping u64)
    h2 = (rotl(h2, 7) ^ (b * 0x9e3779b97f4a7c15)) * 0xbf58476d1ce4e5b9 (wrapping u64)
h1 ^= len(name)
h2 ^= len(name) * 0x94d049bb133111eb            (wrapping u64)
id_hex = format!("{h1:016X}{h2:016X}")
```

---

## 3. Win32 Kernel Object Naming

All Laminar v1 kernel objects live in the current session's `Local\` namespace (no admin rights required):

| Purpose | Name |
| --- | --- |
| Global directory mapping | `Local\LaminarDirectory_v1` |
| Global directory mutex | `Local\LaminarDirectory_v1_mutex` |
| Per-sender control block (`4096 B`) | `Local\Laminar_S_<id_hex>` |
| Triple-buffered NT texture slot `0..2` | `Local\Laminar_T_<id_hex>_<generation>_<slot>` |
| Optional lock-free PCM audio ring | `Local\Laminar_A_<id_hex>_<generation>` |
| Lazy cross-GPU CPU staging mirror | `Local\Laminar_C_<id_hex>_<generation>` |

> **Lifetime rule:** Windows destroys pagefile-backed file mappings and named mutexes when the last handle closes. Every active sender holds a keep-alive handle to both `Local\LaminarDirectory_v1` and `Local\LaminarDirectory_v1_mutex` for its entire lifetime.

---

## 4. Shared-Memory Struct Layouts (`#[repr(C)]`, little-endian)

### 4.1 Global Directory (`Local\LaminarDirectory_v1`)

128 fixed slots preceded by a 16-byte header (`16 + 128 × 256 = 32,784` bytes).

| Field | Type | Notes |
| --- | --- | --- |
| `magic` | `u32` | `0x444E_4D4C` (`"LMND"`) |
| `version` | `u32` | `1` |
| `max_slots` | `u32` | `128` |
| `_reserved` | `u32` | `0` |

Each `DirectorySlot` (`256` bytes):

| Field | Type | Notes |
| --- | --- | --- |
| `active` | `u32` | `0` = free, `1` = occupied |
| `owner_pid` | `u32` | Process ID; dead PIDs are automatically reaped (`ERROR_ACCESS_DENIED` treated as alive) |
| `id_hex` | `[u8; 32]` | ASCII uppercase hex ID |
| `name` | `[u8; 208]` | NUL-terminated UTF-8 display name |
| `_reserved` | `[u8; 8]` | Zero-filled |

### 4.2 Per-Sender Control Block (`Local\Laminar_S_<id_hex>`, `align(64)`, `4096 B`)

| Offset / Field | Type | Sync | Notes |
| --- | --- | --- | --- |
| `magic` | `u32` | static | `0x434E_4D4C` (`"LMNC"`) |
| `version` | `u32` | static | `1` |
| `owner_pid` | `u32` | static | Sender PID |
| `alive` | `u32` | Atomic | `1` while live, `0` on graceful drop |
| `adapter_luid` | `i64` | static | DXGI `AdapterLuid` packed as `(High << 32) \| Low` |
| `generation` | `u64` | Atomic | Incremented on every resize / format change |
| `width`, `height` | `u32` | before `generation` Release | Texture dimensions |
| `dxgi_format` | `u32` | before `generation` Release | Canonical DXGI format (`BGRA8=87`, `RGBA8=28`, `RGBA16F=10`, etc.) |
| `alpha_mode` | `u32` | plain / atomic | `0` Premultiplied, `1` Straight, `2` Opaque |
| `color_space` | `u32` | plain / atomic | `0` sRGB, `1` Linear sRGB, `2` HDR10 PQ, `3` HDR scRGB |
| `sdr_white_nits` | `f32` | static | Default `80.0` |
| `fps_num`, `fps_den` | `u32` | optional | `0` if variable/unknown |
| `slot_count` | `u32` | static | `3` (triple-buffered) |
| `fence_shared_handle` | `u64` | before `generation` Release | Sender's shared `ID3D11Fence` handle (duplicated via `PROCESS_DUP_HANDLE` when available) |
| `published_frame` | `u64` | Atomic Release/Acquire | Monotonic frame counter (`>= 1` once first frame is ready) |
| `published_slot` | `u32` | Atomic before `published_frame` | Ring slot index `0..2` |
| `timestamp_ns` | `u64` | Atomic before `published_frame` | Windows `QueryPerformanceCounter` monotonic nanoseconds |
| `has_staging_fallback` | `u32` | Atomic | `1` when sender has populated the lazy CPU staging mirror |
| `receiver_staging_request` | `u32` | Atomic | Set to `1` by a cross-GPU receiver to request the staging mirror |
| `has_audio` | `u32` | Atomic | `1` once `Local\Laminar_A_*` is active for this `generation` |
| `name` | `[u8; 256]` | static | NUL-terminated UTF-8 sender name |
| `app_description` | `[u8; 256]` | static | Optional sender description string |

### 4.3 Video Synchronization & Cross-GPU Fallback

- **Same-GPU zero-copy (default):** Sender copies into ring slot `frame % 3`, signals its shared `ID3D11Fence` with `frame`, flushes, then stores `published_slot`, `timestamp_ns`, and `published_frame` (`Release`). Receiver reads `published_frame` (`Acquire`), opens `Local\Laminar_T_<id_hex>_<gen>_<slot>` once per generation, queues `ID3D11DeviceContext4::Wait(fence, frame)` if available, and issues `CopyResource`.
- **Cross-GPU lazy fallback (0% CPU cost when unused):** When a receiver's `AdapterLuid != sender.adapter_luid`, the receiver sets `receiver_staging_request = 1`. On the next frame, the sender creates a double-buffered `Local\Laminar_C_<id_hex>_<gen>` mapping (`StagingMirrorHeader` magic `0x534E_4D4C` `"LMNS"`, version `1`, `align(64)`) and copies rows tightly packed into slot `(frame & 1)`.

### 4.4 Lock-Free Broadcast Audio Ring (`Local\Laminar_A_<id_hex>_<gen>`, `align(64)`)

| Field | Type | Notes |
| --- | --- | --- |
| `magic` | `u32` | `0x414E_4D4C` (`"LMNA"`) |
| `version` | `u32` | `1` |
| `sample_rate` | `u32` | e.g. `48000` |
| `channels` | `u32` | `1..=8` (interleaved `f32` PCM) |
| `ring_frames` | `u32` | `65,536` frames (~1.36 s at 48 kHz) |
| `write_cursor_frames` | `u64` | Atomic Release/Acquire monotonic frame write cursor |
| `last_timestamp_ns` | `u64` | Atomic QPC monotonic timestamp of latest push |

Followed immediately by `65,536 × 8 × 4 = 2,097,152` bytes of interleaved `f32` PCM samples (fixed stride of `8` floats per frame slot). Multiple readers track independent read cursors and automatically resync if overrun past `ring_frames / 2`.

---

## 5. Timestamp Convention

All video and audio timestamps use Windows `QueryPerformanceCounter` scaled to nanoseconds via 128-bit integer arithmetic (`laminar_now_ns()`), matching OBS Studio's `os_gettime_ns()` timebase. Receivers should guard against out-of-range timestamps if third-party senders pass Unix epoch values (e.g., `obs-laminar` falls back to `os_gettime_ns()` if drift exceeds 2 seconds).

---

## 6. Spout2 Wire Compatibility

When broadcasting in `Dual` mode (the default), Laminar also mirrors each frame to a standard `D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX` texture registered under upstream `leadedge/Spout2` naming:

- Registry max senders: `HKCU\Software\Leading Edge\Spout\MaxSenders` (default `64`)
- Sender list map: `"SpoutSenderNames"` + `"SpoutSenderNames_mutex"` (`256`-byte stride; receiver inspects `VirtualQuery` `RegionSize / 256` to support legacy `10`/`40`/`64`/`128` sizes)
- Active sender map: `"ActiveSenderName"` (`256 B`) + `"ActiveSenderName_mutex"`
- Per-sender info map: `<SenderName>` (`280 B` `SharedTextureInfo`) + `"<SenderName>_mutex"`
- Access mutex: `"<SenderName>_SpoutAccessMutex"` (bounded `8 ms` timeout so stalled legacy receivers never freeze the sender)
- Frame counter semaphore: `"<SenderName>_Count_Semaphore"` (non-destructive peek preserves transitions for concurrent receivers)

When discovering streams, `Dual` senders are deduplicated into a single entry preferring `LaminarV1` with `also_spout2 = true`.
