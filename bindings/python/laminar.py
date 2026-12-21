"""Zero-dependency Python ctypes bindings for Laminar v1.1.0 (laminar.dll).

Copyright (c) 2026 MarekCodex (Plexus Forge) — MIT License.
"""

from __future__ import annotations

import ctypes
import json
import os
from enum import IntEnum
from pathlib import Path
from typing import Any, List, Optional, Tuple


class BroadcastMode(IntEnum):
    DUAL = 0
    LAMINAR_ONLY = 1
    SPOUT2_ONLY = 2


class AlphaMode(IntEnum):
    PREMULTIPLIED = 0
    STRAIGHT = 1
    OPAQUE = 2


class ColorSpace(IntEnum):
    SRGB = 0
    LINEAR_SRGB = 1
    HDR10_PQ = 2
    HDR_SCRGB = 3


class SelectorMode(IntEnum):
    PINNED = 0
    ACTIVE_SPOUT2 = 1
    FIRST_AVAILABLE = 2


class PollStatus(IntEnum):
    DISCONNECTED = 0
    NO_NEW_FRAME = 1
    UPDATED = 2


DXGI_FORMAT_R16G16B16A16_FLOAT = 10
DXGI_FORMAT_R16G16B16A16_UNORM = 11
DXGI_FORMAT_R10G10B10A2_UNORM = 24
DXGI_FORMAT_R8G8B8A8_UNORM = 28
DXGI_FORMAT_B8G8R8A8_UNORM = 87
DXGI_FORMAT_B8G8R8X8_UNORM = 88


class FrameInfo(ctypes.Structure):
    _fields_ = [
        ("width", ctypes.c_uint32),
        ("height", ctypes.c_uint32),
        ("dxgi_format", ctypes.c_uint32),
        ("alpha_mode", ctypes.c_uint32),
        ("color_space", ctypes.c_uint32),
        ("protocol", ctypes.c_uint32),
        ("frame_number", ctypes.c_uint64),
        ("timestamp_ns", ctypes.c_uint64),
        ("has_audio", ctypes.c_int32),
        ("cross_gpu_fallback", ctypes.c_int32),
    ]


class AudioInfo(ctypes.Structure):
    _fields_ = [
        ("sample_rate", ctypes.c_uint32),
        ("channels", ctypes.c_uint32),
        ("frames", ctypes.c_uint32),
        ("timestamp_ns", ctypes.c_uint64),
    ]


_LIB: Optional[ctypes.CDLL] = None


def _find_dll() -> str:
    env = os.environ.get("LAMINAR_DLL_PATH")
    if env and Path(env).is_file():
        return env
    here = Path(__file__).resolve().parent
    candidates = [
        here / "laminar.dll",
        here / "bin" / "laminar.dll",
        here.parent.parent / "bin" / "laminar.dll",
        here.parent.parent / "target" / "x86_64-pc-windows-msvc" / "release" / "laminar.dll",
    ]
    for path in candidates:
        if path.is_file():
            return str(path)
    return "laminar.dll"


def _load_lib() -> ctypes.CDLL:
    global _LIB
    if _LIB is not None:
        return _LIB
    lib = ctypes.CDLL(_find_dll())
    lib.laminar_version.restype = ctypes.c_char_p
    lib.laminar_now_ns.restype = ctypes.c_uint64
    lib.laminar_clean_orphans.restype = ctypes.c_uint32

    lib.laminar_discover_json.restype = ctypes.c_void_p
    lib.laminar_free_string.argtypes = [ctypes.c_void_p]

    lib.laminar_sender_create_cpu.argtypes = [
        ctypes.c_char_p,
        ctypes.c_uint32,
        ctypes.c_uint32,
        ctypes.c_uint32,
    ]
    lib.laminar_sender_create_cpu.restype = ctypes.c_void_p
    lib.laminar_sender_submit_rgba.argtypes = [
        ctypes.c_void_p,
        ctypes.c_void_p,
        ctypes.c_uint32,
        ctypes.c_uint32,
        ctypes.c_uint32,
        ctypes.c_uint32,
        ctypes.c_uint64,
    ]
    lib.laminar_sender_submit_rgba.restype = ctypes.c_int32
    lib.laminar_sender_submit_audio.argtypes = [
        ctypes.c_void_p,
        ctypes.c_void_p,
        ctypes.c_uint32,
        ctypes.c_uint32,
        ctypes.c_uint32,
        ctypes.c_uint64,
    ]
    lib.laminar_sender_submit_audio.restype = ctypes.c_int32
    lib.laminar_sender_set_alpha_mode.argtypes = [ctypes.c_void_p, ctypes.c_uint32]
    lib.laminar_sender_set_color_space.argtypes = [ctypes.c_void_p, ctypes.c_uint32]
    lib.laminar_sender_destroy.argtypes = [ctypes.c_void_p]

    lib.laminar_receiver_create_cpu.restype = ctypes.c_void_p
    lib.laminar_receiver_poll_rgba.argtypes = [
        ctypes.c_void_p,
        ctypes.c_uint32,
        ctypes.c_char_p,
        ctypes.c_void_p,
        ctypes.c_size_t,
        ctypes.POINTER(FrameInfo),
    ]
    lib.laminar_receiver_poll_rgba.restype = ctypes.c_int32
    lib.laminar_receiver_poll_audio.argtypes = [
        ctypes.c_void_p,
        ctypes.c_void_p,
        ctypes.c_uint32,
        ctypes.POINTER(AudioInfo),
    ]
    lib.laminar_receiver_poll_audio.restype = ctypes.c_uint32
    lib.laminar_receiver_disconnect.argtypes = [ctypes.c_void_p]
    lib.laminar_receiver_destroy.argtypes = [ctypes.c_void_p]

    _LIB = lib
    return lib


def version() -> str:
    raw = _load_lib().laminar_version()
    return raw.decode("utf-8") if raw else "1.1.0"


def now_ns() -> int:
    return int(_load_lib().laminar_now_ns())


def clean_orphans() -> int:
    return int(_load_lib().laminar_clean_orphans())


def discover() -> List[dict[str, Any]]:
    lib = _load_lib()
    ptr = lib.laminar_discover_json()
    if not ptr:
        return []
    try:
        raw = ctypes.cast(ptr, ctypes.c_char_p).value
        return json.loads(raw.decode("utf-8")) if raw else []
    finally:
        lib.laminar_free_string(ptr)


def _as_c_buffer(data: Any) -> Tuple[ctypes.c_void_p, int, Any]:
    """Accepts bytes, bytearray, memoryview, ctypes arrays, or contiguous NumPy arrays.

    Returns `(ptr, nbytes, keepalive)` — callers must keep `keepalive` referenced
    until the native call returns.
    """
    if hasattr(data, "ctypes") and hasattr(data, "nbytes"):
        return ctypes.c_void_p(data.ctypes.data), int(data.nbytes), data
    mv = memoryview(data)
    if not mv.c_contiguous:
        raw = mv.tobytes()
        buf_type = ctypes.c_ubyte * len(raw)
        c_buf = buf_type.from_buffer_copy(raw)
        return ctypes.cast(c_buf, ctypes.c_void_p), len(raw), c_buf
    buf_type = ctypes.c_ubyte * mv.nbytes
    if mv.readonly:
        raw = mv.tobytes()
        c_buf = buf_type.from_buffer_copy(raw)
        return ctypes.cast(c_buf, ctypes.c_void_p), mv.nbytes, c_buf
    c_buf = buf_type.from_buffer(mv)
    return ctypes.cast(c_buf, ctypes.c_void_p), mv.nbytes, (mv, c_buf)


class Sender:
    def __init__(
        self,
        name: str,
        mode: BroadcastMode = BroadcastMode.DUAL,
        alpha: AlphaMode = AlphaMode.PREMULTIPLIED,
        color_space: ColorSpace = ColorSpace.SRGB,
    ) -> None:
        self._lib = _load_lib()
        handle = self._lib.laminar_sender_create_cpu(
            name.encode("utf-8"), int(mode), int(alpha), int(color_space)
        )
        if not handle:
            raise RuntimeError("laminar_sender_create_cpu failed")
        self._handle: Optional[int] = handle

    def submit_pixels(
        self,
        pixels: Any,
        width: int,
        height: int,
        stride_bytes: int = 0,
        dxgi_format: int = DXGI_FORMAT_B8G8R8A8_UNORM,
        timestamp_ns: int = 0,
    ) -> bool:
        if not self._handle:
            raise RuntimeError("Sender is closed")
        ptr, _, _keep = _as_c_buffer(pixels)
        ts = timestamp_ns or now_ns()
        return bool(
            self._lib.laminar_sender_submit_rgba(
                self._handle, ptr, width, height, stride_bytes, dxgi_format, ts
            )
        )

    def submit_audio(
        self,
        interleaved_f32: Any,
        frames: int,
        channels: int = 2,
        sample_rate: int = 48_000,
        timestamp_ns: int = 0,
    ) -> bool:
        if not self._handle:
            raise RuntimeError("Sender is closed")
        ptr, _, _keep = _as_c_buffer(interleaved_f32)
        ts = timestamp_ns or now_ns()
        return bool(
            self._lib.laminar_sender_submit_audio(
                self._handle, ptr, frames, channels, sample_rate, ts
            )
        )

    def set_alpha_mode(self, mode: AlphaMode) -> None:
        if self._handle:
            self._lib.laminar_sender_set_alpha_mode(self._handle, int(mode))

    def set_color_space(self, color_space: ColorSpace) -> None:
        if self._handle:
            self._lib.laminar_sender_set_color_space(self._handle, int(color_space))

    def close(self) -> None:
        if self._handle:
            self._lib.laminar_sender_destroy(self._handle)
            self._handle = None

    def __enter__(self) -> "Sender":
        return self

    def __exit__(self, *_: Any) -> None:
        self.close()

    def __del__(self) -> None:
        self.close()


class Receiver:
    def __init__(self) -> None:
        self._lib = _load_lib()
        handle = self._lib.laminar_receiver_create_cpu()
        if not handle:
            raise RuntimeError("laminar_receiver_create_cpu failed")
        self._handle: Optional[int] = handle

    def poll_pixels(
        self,
        out_buffer: bytearray | memoryview,
        mode: SelectorMode = SelectorMode.FIRST_AVAILABLE,
        pinned_name: str = "",
    ) -> Tuple[PollStatus, FrameInfo]:
        if not self._handle:
            raise RuntimeError("Receiver is closed")
        ptr, cap, _keep = _as_c_buffer(out_buffer)
        info = FrameInfo()
        status = self._lib.laminar_receiver_poll_rgba(
            self._handle, int(mode), pinned_name.encode("utf-8"), ptr, cap, ctypes.byref(info)
        )
        return PollStatus(status), info

    def poll_audio(self, max_frames: int = 4096, max_channels: int = 2) -> Tuple[bytes, AudioInfo]:
        if not self._handle:
            raise RuntimeError("Receiver is closed")
        buf = (ctypes.c_float * (max_frames * max_channels))()
        info = AudioInfo()
        got = self._lib.laminar_receiver_poll_audio(
            self._handle, buf, max_frames, ctypes.byref(info)
        )
        if got == 0:
            return b"", info
        byte_count = got * info.channels * 4
        return ctypes.string_at(buf, byte_count), info

    def disconnect(self) -> None:
        if self._handle:
            self._lib.laminar_receiver_disconnect(self._handle)

    def close(self) -> None:
        if self._handle:
            self._lib.laminar_receiver_destroy(self._handle)
            self._handle = None

    def __enter__(self) -> "Receiver":
        return self

    def __exit__(self, *_: Any) -> None:
        self.close()

    def __del__(self) -> None:
        self.close()
