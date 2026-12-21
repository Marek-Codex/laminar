//! Wire protocols for Laminar v1 (NT handles + GPU fences + metadata + lock-free audio ring)
//! and built-in Spout2 compatibility (zero `SpoutLibrary.dll` dependency).

pub mod audio_ring;
pub mod discovery;
pub mod laminar_v1;
pub mod spout2;
pub mod types;
pub mod win32_ipc;

pub use audio_ring::{AudioChunkMeta, AudioRingReader, AudioRingWriter};
pub use discovery::{clean_all_orphans, discover_streams};
pub use types::{
    bytes_per_pixel, canonical_texture_format, dxgi_format_name, infer_spout2_color_space,
    AlphaMode, BroadcastMode, ColorSpace, ProtocolKind, StreamInfo,
};
pub use win32_ipc::qpc_now_ns;
