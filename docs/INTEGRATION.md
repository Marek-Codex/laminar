# Laminar SDK Integration Guide (`v1.2.2`)

Download **`laminar-sdk-1.2.2-windows-x64.zip`** from [Releases](https://github.com/Marek-Codex/laminar/releases) and extract it anywhere in your project.

## SDK Layout

```text
laminar-sdk/
  bin/
    laminar.dll                 # Zero-dependency runtime (x64, no Qt6, no SpoutLibrary.dll)
    laminar-cli.exe             # Diagnostics, orphan cleaner, and animated test sender
  lib/
    laminar.dll.lib             # MSVC import library
  include/
    laminar.h                   # Frozen C99 ABI header
    laminar.hpp                 # Header-only C++17 RAII wrapper
  cmake/
    LaminarConfig.cmake         # Relocatable CMake package (exports Laminar::laminar)
  bindings/
    csharp/
      Laminar.cs                # Single-file C# / .NET / Unity P/Invoke wrapper
      PlexusForge.Laminar.csproj
    python/
      laminar.py                # Zero-dependency stdlib ctypes wrapper
      pyproject.toml            # Local pip install manifest (`pip install ./bindings/python`)
  docs/
    PROTOCOL.md                 # Frozen Laminar v1 wire protocol specification
  examples/
    c_sender.c
    cpp_sender.cpp
    csharp_sender.cs
    python_sender.py
  LICENSE
```

> **Tip — Zero-Risk Spout2 Migration:** Use `BroadcastMode::Dual` (the default) when creating senders. Existing Spout2 receivers keep working untouched, while Laminar receivers automatically get triple-buffered NT handles, `ID3D11Fence` sync, explicit alpha/HDR16F metadata, cross-GPU fallback, and synced PCM audio.

---

## CMake (`Laminar::laminar`)

```cmake
list(APPEND CMAKE_PREFIX_PATH "${CMAKE_SOURCE_DIR}/third_party/laminar-sdk/cmake")
find_package(Laminar REQUIRED)

target_link_libraries(my_app PRIVATE Laminar::laminar)
add_custom_command(TARGET my_app POST_BUILD
    COMMAND ${CMAKE_COMMAND} -E copy_if_different
        "${Laminar_RUNTIME_DLL}" "$<TARGET_FILE_DIR:my_app>/laminar.dll"
)
```

---

## MSVC C99 / C++17 (`laminar.h` / `laminar.hpp`)

```powershell
# C99 example
cl /W4 /WX /I laminar-sdk\include laminar-sdk\examples\c_sender.c laminar-sdk\lib\laminar.dll.lib

# C++17 RAII example
cl /std:c++17 /EHsc /W4 /WX /I laminar-sdk\include laminar-sdk\examples\cpp_sender.cpp laminar-sdk\lib\laminar.dll.lib
```

Copy `laminar-sdk\bin\laminar.dll` next to your compiled `.exe` (or on `PATH`).

For GPU-to-GPU zero-copy sharing inside an existing D3D11 app, pass your `ID3D11Device*` to `laminar_sender_create_d3d11()` (or `laminar::Sender::create_d3d11()`), then submit `ID3D11Texture2D*` directly via `submit_d3d11()`.

---

## C# / .NET / Unity (`Laminar.cs`)

- **Unity:** Copy `bindings/csharp/Laminar.cs` into `Assets/Plugins/Laminar/` and `bin/laminar.dll` into `Assets/Plugins/x86_64/`.
- **.NET 8+:** Reference `bindings/csharp/PlexusForge.Laminar.csproj` (or run `dotnet pack -c Release` to build a local `.nupkg`), and place `laminar.dll` next to your application binary.

```csharp
using PlexusForge.Laminar;

using var sender = LaminarSender.CreateCpu("My App", BroadcastMode.Dual);
sender.SubmitPixels(bgraBytes, width, height, width * 4);
```

---

## Python (`laminar.py`)

Copy `bindings/python/laminar.py` (or run `pip install ./bindings/python`), and either put `laminar.dll` next to `laminar.py` / in `bin/` or set `LAMINAR_DLL_PATH`:

```python
import laminar

with laminar.Sender("My Python App", mode=laminar.BroadcastMode.DUAL) as sender:
    sender.submit_pixels(bgra_bytes, width, height, width * 4)
```

**NumPy zero-copy tip:** `submit_pixels()` and `submit_audio()` accept `bytes`, `bytearray`, `memoryview`, `ctypes` arrays, and contiguous NumPy arrays directly (without extra Python-side copying when contiguous).

---

## Rust (`laminar-proto` + `laminar-d3d11`)

Add the workspace crates as Git or path dependencies:

```toml
laminar-proto = { git = "https://github.com/Marek-Codex/laminar.git" }
laminar-d3d11 = { git = "https://github.com/Marek-Codex/laminar.git" }
```

Use `LaminarSender::with_device()` / `LaminarReceiver::with_device()` for direct zero-copy `ID3D11Texture2D` transport, or `new_standalone()` when managing CPU buffers.

---

## Debugging with `laminar-cli.exe`

```powershell
# List all active Laminar v1 and Spout2 senders on this machine
.\laminar-cli.exe list
.\laminar-cli.exe list --json

# Broadcast an animated premultiplied-alpha test card + 440 Hz stereo audio (Dual mode)
.\laminar-cli.exe test-send --name "Laminar Test" --width 1280 --height 720 --fps 60

# Clean up any dead/orphaned Laminar or Spout2 slots left by crashed third-party apps
.\laminar-cli.exe clean
```

See [PROTOCOL.md](PROTOCOL.md) for the frozen v1 wire layouts, kernel naming, atomic ordering, and Spout2 interop details.
