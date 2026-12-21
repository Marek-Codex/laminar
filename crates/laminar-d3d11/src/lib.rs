//! Zero-copy D3D11/DXGI texture transport engine for Laminar Native v1 and Spout2.

pub mod device;
pub mod receiver;
pub mod sender;

pub use device::{create_headless_d3d11_device, device_adapter_luid, device_adapter_name};
pub use receiver::{FrameMetadata, LaminarReceiver, PollStatus, SenderSelector};
pub use sender::{LaminarAudioSender, LaminarSender};
