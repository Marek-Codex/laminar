//! Common protocol enums, DXGI format helpers, and unified stream metadata.

use serde::{Deserialize, Serialize};

pub const DXGI_FORMAT_UNKNOWN: u32 = 0;
pub const DXGI_FORMAT_R16G16B16A16_FLOAT: u32 = 10;
pub const DXGI_FORMAT_R16G16B16A16_UNORM: u32 = 11;
pub const DXGI_FORMAT_R10G10B10A2_UNORM: u32 = 24;
pub const DXGI_FORMAT_R8G8B8A8_UNORM: u32 = 28;
pub const DXGI_FORMAT_R8G8B8A8_UNORM_SRGB: u32 = 29;
pub const DXGI_FORMAT_B8G8R8A8_UNORM: u32 = 87;
pub const DXGI_FORMAT_B8G8R8X8_UNORM: u32 = 88;
pub const DXGI_FORMAT_B8G8R8A8_UNORM_SRGB: u32 = 91;

#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProtocolKind {
    LaminarV1 = 1,
    Spout2 = 2,
}

#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BroadcastMode {
    Dual = 0,
    LaminarOnly = 1,
    Spout2Only = 2,
}

impl From<u32> for BroadcastMode {
    fn from(v: u32) -> Self {
        match v {
            1 => Self::LaminarOnly,
            2 => Self::Spout2Only,
            _ => Self::Dual,
        }
    }
}

#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AlphaMode {
    Premultiplied = 0,
    Straight = 1,
    Opaque = 2,
}

impl TryFrom<u32> for AlphaMode {
    type Error = u32;
    fn try_from(v: u32) -> Result<Self, Self::Error> {
        match v {
            0 => Ok(Self::Premultiplied),
            1 => Ok(Self::Straight),
            2 => Ok(Self::Opaque),
            other => Err(other),
        }
    }
}

#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ColorSpace {
    Srgb = 0,
    LinearSrgb = 1,
    Hdr10Pq = 2,
    HdrScRgb = 3,
}

impl TryFrom<u32> for ColorSpace {
    type Error = u32;
    fn try_from(v: u32) -> Result<Self, Self::Error> {
        match v {
            0 => Ok(Self::Srgb),
            1 => Ok(Self::LinearSrgb),
            2 => Ok(Self::Hdr10Pq),
            3 => Ok(Self::HdrScRgb),
            other => Err(other),
        }
    }
}

/// Unified descriptor returned by `discover_streams()`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamInfo {
    pub name: String,
    pub protocol: ProtocolKind,
    pub also_spout2: bool,
    pub width: u32,
    pub height: u32,
    pub dxgi_format: u32,
    pub alpha_mode: AlphaMode,
    pub color_space: ColorSpace,
    pub owner_pid: Option<u32>,
    pub adapter_luid: Option<i64>,
    pub has_audio: bool,
    pub frame_number: u64,
}

pub const fn bytes_per_pixel(dxgi_format: u32) -> usize {
    match dxgi_format {
        DXGI_FORMAT_R16G16B16A16_FLOAT | DXGI_FORMAT_R16G16B16A16_UNORM => 8,
        DXGI_FORMAT_R10G10B10A2_UNORM
        | DXGI_FORMAT_R8G8B8A8_UNORM
        | DXGI_FORMAT_R8G8B8A8_UNORM_SRGB
        | DXGI_FORMAT_B8G8R8A8_UNORM
        | DXGI_FORMAT_B8G8R8X8_UNORM
        | DXGI_FORMAT_B8G8R8A8_UNORM_SRGB => 4,
        _ => 4,
    }
}

pub const fn infer_spout2_color_space(dxgi_format: u32) -> ColorSpace {
    match dxgi_format {
        DXGI_FORMAT_R16G16B16A16_FLOAT => ColorSpace::HdrScRgb,
        DXGI_FORMAT_R16G16B16A16_UNORM => ColorSpace::LinearSrgb,
        _ => ColorSpace::Srgb,
    }
}

pub const fn dxgi_format_name(dxgi_format: u32) -> &'static str {
    match dxgi_format {
        DXGI_FORMAT_R16G16B16A16_FLOAT => "RGBA16F",
        DXGI_FORMAT_R16G16B16A16_UNORM => "RGBA16",
        DXGI_FORMAT_R10G10B10A2_UNORM => "RGB10A2",
        DXGI_FORMAT_R8G8B8A8_UNORM => "RGBA8",
        DXGI_FORMAT_R8G8B8A8_UNORM_SRGB => "RGBA8_SRGB",
        DXGI_FORMAT_B8G8R8A8_UNORM => "BGRA8",
        DXGI_FORMAT_B8G8R8X8_UNORM => "BGRX8",
        DXGI_FORMAT_B8G8R8A8_UNORM_SRGB => "BGRA8_SRGB",
        _ => "UNKNOWN",
    }
}

/// Normalizes typeless/sRGB variants to their OBS-compatible base UNORM/FLOAT format.
pub const fn canonical_texture_format(dxgi_format: u32) -> u32 {
    match dxgi_format {
        DXGI_FORMAT_B8G8R8A8_UNORM_SRGB => DXGI_FORMAT_B8G8R8A8_UNORM,
        DXGI_FORMAT_R8G8B8A8_UNORM_SRGB => DXGI_FORMAT_R8G8B8A8_UNORM,
        0 => DXGI_FORMAT_B8G8R8A8_UNORM,
        other => other,
    }
}

/// Writes UTF-8 string bytes safely into a fixed-size NUL-terminated buffer.
pub fn write_fixed_utf8(dst: &mut [u8], src: &str) {
    dst.fill(0);
    if dst.is_empty() {
        return;
    }
    let bytes = src.as_bytes();
    let mut len = bytes.len().min(dst.len() - 1);
    while len > 0 && !src.is_char_boundary(len) {
        len -= 1;
    }
    dst[..len].copy_from_slice(&bytes[..len]);
    dst[len] = 0;
}

/// Reads a NUL-terminated UTF-8 string from a fixed-size buffer.
pub fn read_fixed_utf8(src: &[u8]) -> String {
    let end = src.iter().position(|&b| b == 0).unwrap_or(src.len());
    String::from_utf8_lossy(&src[..end]).into_owned()
}
