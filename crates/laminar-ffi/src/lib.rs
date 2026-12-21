//! C99/C++ ABI SDK for Laminar (`laminar.dll`, matches `include/laminar.h`).

#![allow(non_camel_case_types)]

use laminar_d3d11::{LaminarReceiver, LaminarSender, PollStatus, SenderSelector};
use laminar_proto::{
    clean_all_orphans, discover_streams, qpc_now_ns, AlphaMode, BroadcastMode, ColorSpace,
};
use std::ffi::{c_char, c_void, CStr, CString};
use windows::core::Interface;
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11Texture2D};

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct LaminarFrameInfo {
    pub width: u32,
    pub height: u32,
    pub dxgi_format: u32,
    pub alpha_mode: u32,
    pub color_space: u32,
    pub protocol: u32,
    pub frame_number: u64,
    pub timestamp_ns: u64,
    pub has_audio: i32,
    pub cross_gpu_fallback: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct LaminarAudioInfo {
    pub sample_rate: u32,
    pub channels: u32,
    pub frames: u32,
    pub timestamp_ns: u64,
}

unsafe fn read_str(ptr: *const c_char) -> String {
    if ptr.is_null() {
        String::new()
    } else {
        CStr::from_ptr(ptr).to_string_lossy().into_owned()
    }
}

fn selector_from_c(mode: u32, pinned_name: String) -> SenderSelector {
    match mode {
        1 => SenderSelector::ActiveSpout2,
        2 => SenderSelector::FirstAvailable,
        _ => SenderSelector::Pinned(pinned_name),
    }
}

#[no_mangle]
pub extern "C" fn laminar_version() -> *const c_char {
    c"1.2.0".as_ptr()
}

#[no_mangle]
pub extern "C" fn laminar_now_ns() -> u64 {
    qpc_now_ns()
}

#[no_mangle]
pub extern "C" fn laminar_clean_orphans() -> u32 {
    let (lam, spout) = clean_all_orphans();
    lam.saturating_add(spout) as u32
}

#[no_mangle]
pub extern "C" fn laminar_discover_json() -> *mut c_char {
    let streams = discover_streams();
    let json = serde_json::to_string(&streams).unwrap_or_else(|_| "[]".to_string());
    CString::new(json)
        .unwrap_or_else(|_| CString::new("[]").expect("valid json"))
        .into_raw()
}

/// # Safety
/// `ptr` must be null or a pointer previously returned by `laminar_discover_json`.
#[no_mangle]
pub unsafe extern "C" fn laminar_free_string(ptr: *mut c_char) {
    if !ptr.is_null() {
        let _ = CString::from_raw(ptr);
    }
}

/// # Safety
/// `id3d11_device` must be a valid borrowed `ID3D11Device*` and `name_utf8` a valid C string.
#[no_mangle]
pub unsafe extern "C" fn laminar_sender_create_d3d11(
    id3d11_device: *mut c_void,
    name_utf8: *const c_char,
    broadcast_mode: u32,
    alpha_mode: u32,
    color_space: u32,
) -> *mut LaminarSender {
    if id3d11_device.is_null() || name_utf8.is_null() {
        return std::ptr::null_mut();
    }
    let Some(dev) = ID3D11Device::from_raw_borrowed(&id3d11_device) else {
        return std::ptr::null_mut();
    };
    let name = read_str(name_utf8);
    if name.is_empty() {
        return std::ptr::null_mut();
    }
    match LaminarSender::with_device(
        dev.clone(),
        &name,
        BroadcastMode::from(broadcast_mode),
        AlphaMode::try_from(alpha_mode).unwrap_or(AlphaMode::Premultiplied),
        ColorSpace::try_from(color_space).unwrap_or(ColorSpace::Srgb),
    ) {
        Ok(sender) => Box::into_raw(Box::new(sender)),
        Err(_) => std::ptr::null_mut(),
    }
}

/// # Safety
/// `name_utf8` must be a valid NUL-terminated UTF-8 C string.
#[no_mangle]
pub unsafe extern "C" fn laminar_sender_create_cpu(
    name_utf8: *const c_char,
    broadcast_mode: u32,
    alpha_mode: u32,
    color_space: u32,
) -> *mut LaminarSender {
    if name_utf8.is_null() {
        return std::ptr::null_mut();
    }
    let name = read_str(name_utf8);
    if name.is_empty() {
        return std::ptr::null_mut();
    }
    match LaminarSender::new_standalone(
        &name,
        BroadcastMode::from(broadcast_mode),
        AlphaMode::try_from(alpha_mode).unwrap_or(AlphaMode::Premultiplied),
        ColorSpace::try_from(color_space).unwrap_or(ColorSpace::Srgb),
    ) {
        Ok(sender) => Box::into_raw(Box::new(sender)),
        Err(_) => std::ptr::null_mut(),
    }
}

/// # Safety
/// `sender` and `id3d11_texture2d` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn laminar_sender_submit_d3d11(
    sender: *mut LaminarSender,
    id3d11_texture2d: *mut c_void,
    timestamp_ns: u64,
) -> i32 {
    if sender.is_null() || id3d11_texture2d.is_null() {
        return 0;
    }
    let Some(tex) = ID3D11Texture2D::from_raw_borrowed(&id3d11_texture2d) else {
        return 0;
    };
    i32::from((*sender).submit_texture(tex, timestamp_ns).is_ok())
}

/// # Safety
/// `sender` and `rgba_bytes` must be valid pointers covering at least `stride_bytes * height`.
#[no_mangle]
pub unsafe extern "C" fn laminar_sender_submit_rgba(
    sender: *mut LaminarSender,
    rgba_bytes: *const u8,
    width: u32,
    height: u32,
    stride_bytes: u32,
    dxgi_format: u32,
    timestamp_ns: u64,
) -> i32 {
    if sender.is_null() || rgba_bytes.is_null() || width == 0 || height == 0 {
        return 0;
    }
    let bpp = laminar_proto::bytes_per_pixel(dxgi_format);
    let stride = if stride_bytes == 0 {
        width.saturating_mul(bpp as u32)
    } else {
        stride_bytes
    };
    let len = (stride as usize).saturating_mul(height as usize);
    let slice = std::slice::from_raw_parts(rgba_bytes, len);
    i32::from(
        (*sender)
            .submit_cpu_bytes(slice, width, height, stride, dxgi_format, timestamp_ns)
            .is_ok(),
    )
}

/// # Safety
/// `sender` and `interleaved_f32` must be valid pointers covering `frames * channels` floats.
#[no_mangle]
pub unsafe extern "C" fn laminar_sender_submit_audio(
    sender: *mut LaminarSender,
    interleaved_f32: *const f32,
    frames: u32,
    channels: u32,
    sample_rate: u32,
    timestamp_ns: u64,
) -> i32 {
    if sender.is_null() || interleaved_f32.is_null() || frames == 0 || channels == 0 {
        return 0;
    }
    let count = (frames as usize).saturating_mul(channels as usize);
    let slice = std::slice::from_raw_parts(interleaved_f32, count);
    i32::from(
        (*sender)
            .submit_audio(slice, channels, sample_rate, timestamp_ns)
            .is_ok(),
    )
}

/// # Safety
/// `sender` must be null or a pointer returned by `laminar_sender_create_*`.
#[no_mangle]
pub unsafe extern "C" fn laminar_sender_set_alpha_mode(
    sender: *mut LaminarSender,
    alpha_mode: u32,
) {
    if !sender.is_null() {
        let mode = AlphaMode::try_from(alpha_mode).unwrap_or(AlphaMode::Premultiplied);
        (*sender).set_alpha_mode(mode);
    }
}

/// # Safety
/// `sender` must be null or a pointer returned by `laminar_sender_create_*`.
#[no_mangle]
pub unsafe extern "C" fn laminar_sender_set_color_space(
    sender: *mut LaminarSender,
    color_space: u32,
) {
    if !sender.is_null() {
        let cs = ColorSpace::try_from(color_space).unwrap_or(ColorSpace::Srgb);
        (*sender).set_color_space(cs);
    }
}

/// # Safety
/// `sender` must be null or a pointer returned by `laminar_sender_create_*`.
#[no_mangle]
pub unsafe extern "C" fn laminar_sender_destroy(sender: *mut LaminarSender) {
    if !sender.is_null() {
        drop(Box::from_raw(sender));
    }
}

/// # Safety
/// `id3d11_device` must be a valid borrowed `ID3D11Device*`.
#[no_mangle]
pub unsafe extern "C" fn laminar_receiver_create_d3d11(
    id3d11_device: *mut c_void,
) -> *mut LaminarReceiver {
    if id3d11_device.is_null() {
        return std::ptr::null_mut();
    }
    let Some(dev) = ID3D11Device::from_raw_borrowed(&id3d11_device) else {
        return std::ptr::null_mut();
    };
    match LaminarReceiver::with_device(dev.clone()) {
        Ok(recv) => Box::into_raw(Box::new(recv)),
        Err(_) => std::ptr::null_mut(),
    }
}

#[no_mangle]
pub extern "C" fn laminar_receiver_create_cpu() -> *mut LaminarReceiver {
    match LaminarReceiver::new_standalone() {
        Ok(recv) => Box::into_raw(Box::new(recv)),
        Err(_) => std::ptr::null_mut(),
    }
}

/// # Safety
/// `receiver`, `out_texture`, and `out_info` must be valid pointers (out pointers may be null).
#[no_mangle]
pub unsafe extern "C" fn laminar_receiver_poll_d3d11(
    receiver: *mut LaminarReceiver,
    selector_mode: u32,
    pinned_name_utf8: *const c_char,
    out_texture: *mut *mut c_void,
    out_info: *mut LaminarFrameInfo,
) -> i32 {
    if receiver.is_null() {
        return 0;
    }
    let recv = &mut *receiver;
    let selector = selector_from_c(selector_mode, read_str(pinned_name_utf8));
    match recv.poll_frame(&selector) {
        PollStatus::Disconnected => 0,
        PollStatus::NoNewFrame => 1,
        PollStatus::Updated(meta) => {
            if !out_texture.is_null() {
                *out_texture = recv
                    .current_texture()
                    .map(|t| t.as_raw())
                    .unwrap_or(std::ptr::null_mut());
            }
            if !out_info.is_null() {
                *out_info = LaminarFrameInfo {
                    width: meta.width,
                    height: meta.height,
                    dxgi_format: meta.dxgi_format,
                    alpha_mode: meta.alpha_mode as u32,
                    color_space: meta.color_space as u32,
                    protocol: meta.protocol as u32,
                    frame_number: meta.frame_number,
                    timestamp_ns: meta.timestamp_ns,
                    has_audio: i32::from(meta.has_audio),
                    cross_gpu_fallback: i32::from(meta.cross_gpu_fallback),
                };
            }
            2
        }
    }
}

/// # Safety
/// `receiver` and `out_bytes` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn laminar_receiver_poll_rgba(
    receiver: *mut LaminarReceiver,
    selector_mode: u32,
    pinned_name_utf8: *const c_char,
    out_bytes: *mut u8,
    out_capacity: usize,
    out_info: *mut LaminarFrameInfo,
) -> i32 {
    if receiver.is_null() || out_bytes.is_null() {
        return 0;
    }
    let recv = &mut *receiver;
    let selector = selector_from_c(selector_mode, read_str(pinned_name_utf8));
    match recv.poll_frame(&selector) {
        PollStatus::Disconnected => 0,
        PollStatus::NoNewFrame => 1,
        PollStatus::Updated(meta) => {
            let mut scratch = Vec::new();
            if recv.readback_current_cpu(&mut scratch).is_err() || scratch.len() > out_capacity {
                return 1;
            }
            std::ptr::copy_nonoverlapping(scratch.as_ptr(), out_bytes, scratch.len());
            if !out_info.is_null() {
                *out_info = LaminarFrameInfo {
                    width: meta.width,
                    height: meta.height,
                    dxgi_format: meta.dxgi_format,
                    alpha_mode: meta.alpha_mode as u32,
                    color_space: meta.color_space as u32,
                    protocol: meta.protocol as u32,
                    frame_number: meta.frame_number,
                    timestamp_ns: meta.timestamp_ns,
                    has_audio: i32::from(meta.has_audio),
                    cross_gpu_fallback: i32::from(meta.cross_gpu_fallback),
                };
            }
            2
        }
    }
}

/// # Safety
/// `receiver` and `out_samples` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn laminar_receiver_poll_audio(
    receiver: *mut LaminarReceiver,
    out_samples: *mut f32,
    max_frames: u32,
    out_info: *mut LaminarAudioInfo,
) -> u32 {
    if receiver.is_null() || out_samples.is_null() || max_frames == 0 {
        return 0;
    }
    let recv = &mut *receiver;
    let mut scratch = Vec::new();
    let Some(meta) = recv.poll_audio(&mut scratch, max_frames as usize) else {
        return 0;
    };
    std::ptr::copy_nonoverlapping(scratch.as_ptr(), out_samples, scratch.len());
    if !out_info.is_null() {
        *out_info = LaminarAudioInfo {
            sample_rate: meta.sample_rate,
            channels: meta.channels,
            frames: meta.frames as u32,
            timestamp_ns: meta.timestamp_ns,
        };
    }
    meta.frames as u32
}

/// # Safety
/// `receiver` must be null or a pointer returned by `laminar_receiver_create_*`.
#[no_mangle]
pub unsafe extern "C" fn laminar_receiver_disconnect(receiver: *mut LaminarReceiver) {
    if !receiver.is_null() {
        (*receiver).disconnect();
    }
}

/// # Safety
/// `receiver` must be null or a pointer returned by `laminar_receiver_create_*`.
#[no_mangle]
pub unsafe extern "C" fn laminar_receiver_destroy(receiver: *mut LaminarReceiver) {
    if !receiver.is_null() {
        drop(Box::from_raw(receiver));
    }
}
