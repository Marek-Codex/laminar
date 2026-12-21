//! Zero-copy D3D11 sender supporting Laminar Native v1 (triple-buffered NT handles +
//! shared `ID3D11Fence` + on-demand cross-GPU staging mirror + lock-free audio ring)
//! and 100% wire-compatible Spout2 (`IDXGIKeyedMutex` + `SharedTextureInfo`).

use crate::device::{create_headless_d3d11_device, device_adapter_luid};
use laminar_proto::audio_ring::AudioRingWriter;
use laminar_proto::laminar_v1::{
    audio_map_name, control_map_name, init_control_block, register_sender_in_directory,
    sender_id_hex, staging_map_name, staging_mirror_bytes, texture_nt_name,
    unregister_sender_from_directory, DirectoryKeepAlive, LaminarControlBlock, StagingMirrorHeader,
    CONTROL_BYTES, LAMINAR_RING_SLOTS, STAGING_MAGIC, STAGING_VERSION,
};
use laminar_proto::spout2::{Spout2SenderHandle, SpoutSharedTextureInfo, SPOUT_SYNC_TIMEOUT_MS};
use laminar_proto::types::{
    bytes_per_pixel, canonical_texture_format, AlphaMode, BroadcastMode, ColorSpace,
    DXGI_FORMAT_B8G8R8A8_UNORM,
};
use laminar_proto::win32_ipc::{to_wide_nul, MappedView, OwnedHandle};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use windows::core::{Interface, PCWSTR};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11Device5, ID3D11DeviceContext, ID3D11DeviceContext4, ID3D11Fence,
    ID3D11Texture2D, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_CPU_ACCESS_READ,
    D3D11_FENCE_FLAG_SHARED, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_RESOURCE_MISC_SHARED,
    D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX, D3D11_RESOURCE_MISC_SHARED_NTHANDLE,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    IDXGIKeyedMutex, IDXGIResource, IDXGIResource1, DXGI_SHARED_RESOURCE_READ,
};
use windows::Win32::System::Threading::GetCurrentProcessId;

const GENERIC_ALL_ACCESS: u32 = 0x1000_0000;

struct LaminarGpuRing {
    generation: u64,
    textures: Vec<ID3D11Texture2D>,
    _nt_handles: Vec<OwnedHandle>,
    fence: Option<ID3D11Fence>,
    fence_handle: Option<OwnedHandle>,
    staging_tex: Option<ID3D11Texture2D>,
    staging_view: Option<MappedView>,
    staging_frame: u64,
}

struct Spout2Mirror {
    texture: ID3D11Texture2D,
    keyed_mutex: Option<IDXGIKeyedMutex>,
    share_handle_u32: u32,
    handle: Spout2SenderHandle,
}

/// Thread-safe handle for pushing interleaved `f32` PCM audio from an audio thread
/// while video submits concurrently on the graphics thread.
#[derive(Clone)]
pub struct LaminarAudioSender {
    id_hex: String,
    control_view: Option<Arc<MappedView>>,
    shared_generation: Arc<AtomicU64>,
    inner: Arc<Mutex<Option<(u64, AudioRingWriter)>>>,
}

impl LaminarAudioSender {
    fn write_locked(
        &self,
        view: &MappedView,
        guard: &mut Option<(u64, AudioRingWriter)>,
        interleaved_f32: &[f32],
        channels: u32,
        sample_rate: u32,
        timestamp_ns: u64,
    ) -> Result<(), String> {
        let gen = self.shared_generation.load(Ordering::Acquire);
        if gen == 0 {
            return Ok(());
        }
        let need_ring = match guard.as_ref() {
            Some((open_gen, writer)) => *open_gen != gen || !writer.matches(sample_rate, channels),
            None => true,
        };
        if need_ring {
            let name = audio_map_name(&self.id_hex, gen);
            let writer = AudioRingWriter::create(&name, sample_rate, channels)
                .ok_or_else(|| "failed to create Laminar audio ring".to_string())?;
            *guard = Some((gen, writer));
            unsafe {
                let cb = view.ptr as *mut LaminarControlBlock;
                (&*(std::ptr::addr_of!((*cb).has_audio) as *const AtomicU32))
                    .store(1, Ordering::Release);
            }
        }
        if let Some((_, ref mut writer)) = *guard {
            writer.push(interleaved_f32, timestamp_ns);
        }
        Ok(())
    }

    /// Publishes interleaved float32 PCM audio into the sender's lock-free broadcast ring.
    /// Returns `Ok(())` without blocking if the sender hasn't published its first video frame yet.
    pub fn submit_audio(
        &self,
        interleaved_f32: &[f32],
        channels: u32,
        sample_rate: u32,
        timestamp_ns: u64,
    ) -> Result<(), String> {
        let Some(ref view) = self.control_view else {
            return Err(
                "audio broadcast requires Laminar Native mode (Dual or LaminarOnly)".to_string(),
            );
        };
        if sample_rate == 0 || channels == 0 || channels > 8 {
            return Err("invalid audio sample rate or channel count".to_string());
        }
        if self.shared_generation.load(Ordering::Acquire) == 0 {
            return Ok(());
        }
        let Ok(mut guard) = self.inner.lock() else {
            return Ok(());
        };
        self.write_locked(
            view,
            &mut guard,
            interleaved_f32,
            channels,
            sample_rate,
            timestamp_ns,
        )
    }

    /// Non-blocking variant for real-time audio callbacks (`try_lock`).
    pub fn try_submit_audio(
        &self,
        interleaved_f32: &[f32],
        channels: u32,
        sample_rate: u32,
        timestamp_ns: u64,
    ) -> Result<(), String> {
        let Some(ref view) = self.control_view else {
            return Err(
                "audio broadcast requires Laminar Native mode (Dual or LaminarOnly)".to_string(),
            );
        };
        if sample_rate == 0 || channels == 0 || channels > 8 {
            return Err("invalid audio sample rate or channel count".to_string());
        }
        if self.shared_generation.load(Ordering::Acquire) == 0 {
            return Ok(());
        }
        let Ok(mut guard) = self.inner.try_lock() else {
            return Ok(());
        };
        self.write_locked(
            view,
            &mut guard,
            interleaved_f32,
            channels,
            sample_rate,
            timestamp_ns,
        )
    }
}

pub struct LaminarSender {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    adapter_luid: i64,
    name: String,
    id_hex: String,
    mode: BroadcastMode,
    alpha_mode: AlphaMode,
    color_space: ColorSpace,

    width: u32,
    height: u32,
    dxgi_format: u32,
    frame_counter: u64,
    generation: u64,

    control_view: Option<Arc<MappedView>>,
    _dir_keepalive: Option<DirectoryKeepAlive>,
    shared_generation: Arc<AtomicU64>,
    audio_handle: LaminarAudioSender,
    laminar_ring: Option<LaminarGpuRing>,
    spout2: Option<Spout2Mirror>,
    cpu_upload_tex: Option<ID3D11Texture2D>,
    force_staging: bool,
}

impl LaminarSender {
    /// Creates a sender bound to an existing D3D11 device (e.g. OBS's `gs_get_device_obj()`).
    pub fn with_device(
        device: ID3D11Device,
        name: &str,
        mode: BroadcastMode,
        alpha_mode: AlphaMode,
        color_space: ColorSpace,
    ) -> Result<Self, String> {
        let context = unsafe {
            device
                .GetImmediateContext()
                .map_err(|e| format!("GetImmediateContext failed: {e}"))?
        };
        let adapter_luid = device_adapter_luid(&device).unwrap_or(0);
        let id_hex = sender_id_hex(name);
        let pid = unsafe { GetCurrentProcessId() };

        let (control_view, dir_keepalive) =
            if matches!(mode, BroadcastMode::Dual | BroadcastMode::LaminarOnly) {
                let ctrl_name = control_map_name(&id_hex);
                let (view, _) = MappedView::create_rw_w(&ctrl_name, CONTROL_BYTES)
                    .ok_or_else(|| "failed to create Laminar control shared memory".to_string())?;
                unsafe {
                    init_control_block(view.ptr, name, pid, adapter_luid, alpha_mode, color_space);
                }
                let keepalive =
                    register_sender_in_directory(name, &id_hex, pid).ok_or_else(|| {
                        "failed to register sender in LaminarDirectory_v1".to_string()
                    })?;
                (Some(Arc::new(view)), Some(keepalive))
            } else {
                (None, None)
            };

        let shared_generation = Arc::new(AtomicU64::new(0));
        let audio_handle = LaminarAudioSender {
            id_hex: id_hex.clone(),
            control_view: control_view.clone(),
            shared_generation: shared_generation.clone(),
            inner: Arc::new(Mutex::new(None)),
        };

        Ok(Self {
            device,
            context,
            adapter_luid,
            name: name.to_string(),
            id_hex,
            mode,
            alpha_mode,
            color_space,
            width: 0,
            height: 0,
            dxgi_format: DXGI_FORMAT_B8G8R8A8_UNORM,
            frame_counter: 0,
            generation: 0,
            control_view,
            _dir_keepalive: dir_keepalive,
            shared_generation,
            audio_handle,
            laminar_ring: None,
            spout2: None,
            cpu_upload_tex: None,
            force_staging: false,
        })
    }

    /// Creates a sender with its own standalone hardware D3D11 device.
    pub fn new_standalone(
        name: &str,
        mode: BroadcastMode,
        alpha_mode: AlphaMode,
        color_space: ColorSpace,
    ) -> Result<Self, String> {
        let (device, _context, _luid) = create_headless_d3d11_device()?;
        Self::with_device(device, name, mode, alpha_mode, color_space)
    }

    pub fn device(&self) -> &ID3D11Device {
        &self.device
    }

    pub fn adapter_luid(&self) -> i64 {
        self.adapter_luid
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn frame_count(&self) -> u64 {
        self.frame_counter
    }

    /// Returns a thread-safe audio handle that can publish synced PCM audio from another thread.
    pub fn audio_sender(&self) -> LaminarAudioSender {
        self.audio_handle.clone()
    }

    pub fn set_alpha_mode(&mut self, alpha_mode: AlphaMode) {
        self.alpha_mode = alpha_mode;
        if let Some(ref view) = self.control_view {
            unsafe {
                let cb = view.ptr as *mut LaminarControlBlock;
                std::ptr::addr_of_mut!((*cb).alpha_mode).write(alpha_mode as u32);
            }
        }
    }

    pub fn set_color_space(&mut self, color_space: ColorSpace) {
        self.color_space = color_space;
        if let Some(ref view) = self.control_view {
            unsafe {
                let cb = view.ptr as *mut LaminarControlBlock;
                std::ptr::addr_of_mut!((*cb).color_space).write(color_space as u32);
            }
        }
    }

    /// Enables eager CPU staging mirror creation (useful for testing cross-GPU fallback).
    pub fn set_force_staging_mirror(&mut self, enable: bool) {
        self.force_staging = enable;
    }

    fn ensure_resources(
        &mut self,
        width: u32,
        height: u32,
        dxgi_format: u32,
    ) -> Result<(), String> {
        if width == 0 || height == 0 {
            return Err("texture dimensions must be non-zero".to_string());
        }
        let fmt = canonical_texture_format(dxgi_format);
        if self.width == width
            && self.height == height
            && self.dxgi_format == fmt
            && (self.control_view.is_none() || self.laminar_ring.is_some())
            && (matches!(self.mode, BroadcastMode::LaminarOnly) || self.spout2.is_some())
        {
            return Ok(());
        }

        self.width = width;
        self.height = height;
        self.dxgi_format = fmt;
        self.generation = self.generation.wrapping_add(1);
        let gen = self.generation;

        // Clear audio ring across generation change so receivers re-open the matching name.
        if let Ok(mut guard) = self.audio_handle.inner.lock() {
            *guard = None;
        }
        if let Some(ref view) = self.control_view {
            unsafe {
                let cb = view.ptr as *mut LaminarControlBlock;
                (&*(std::ptr::addr_of!((*cb).has_audio) as *const AtomicU32))
                    .store(0, Ordering::Release);
            }
        }

        // 1. Laminar Native v1 triple-buffered NT-handle ring + shared ID3D11Fence.
        if matches!(self.mode, BroadcastMode::Dual | BroadcastMode::LaminarOnly) {
            // Drop old ring first so old named handles close cleanly.
            self.laminar_ring = None;
            let mut textures = Vec::with_capacity(LAMINAR_RING_SLOTS);
            let mut nt_handles = Vec::with_capacity(LAMINAR_RING_SLOTS);
            let desc = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT(fmt as i32),
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
                CPUAccessFlags: 0,
                MiscFlags: (D3D11_RESOURCE_MISC_SHARED_NTHANDLE.0 | D3D11_RESOURCE_MISC_SHARED.0)
                    as u32,
            };
            for slot in 0..LAMINAR_RING_SLOTS {
                let mut tex: Option<ID3D11Texture2D> = None;
                unsafe {
                    self.device
                        .CreateTexture2D(&desc, None, Some(&mut tex))
                        .map_err(|e| format!("CreateTexture2D(NT) failed: {e}"))?;
                }
                let tex = tex.ok_or_else(|| "null NT texture".to_string())?;
                let res1: IDXGIResource1 = tex
                    .cast()
                    .map_err(|e| format!("cast IDXGIResource1 failed: {e}"))?;
                let nt_name = texture_nt_name(&self.id_hex, gen, slot as u32);
                let nt_w = to_wide_nul(&nt_name);
                let raw_h = unsafe {
                    res1.CreateSharedHandle(
                        None,
                        DXGI_SHARED_RESOURCE_READ.0,
                        PCWSTR(nt_w.as_ptr()),
                    )
                    .map_err(|e| format!("CreateSharedHandle(NT tex) failed: {e}"))?
                };
                let owned = OwnedHandle::from_raw(raw_h)
                    .ok_or_else(|| "null NT texture handle".to_string())?;
                textures.push(tex);
                nt_handles.push(owned);
            }

            let mut fence: Option<ID3D11Fence> = None;
            let mut fence_handle: Option<OwnedHandle> = None;
            let mut fence_handle_val: u64 = 0;
            if let Ok(dev5) = self.device.cast::<ID3D11Device5>() {
                let mut f_opt: Option<ID3D11Fence> = None;
                let ok = unsafe {
                    dev5.CreateFence(0, D3D11_FENCE_FLAG_SHARED, &mut f_opt)
                        .is_ok()
                };
                if ok {
                    if let Some(f) = f_opt {
                        if let Ok(raw_fh) = unsafe {
                            f.CreateSharedHandle(None, GENERIC_ALL_ACCESS, PCWSTR::null())
                        } {
                            fence_handle_val = raw_fh.0 as usize as u64;
                            fence_handle = OwnedHandle::from_raw(raw_fh);
                            fence = Some(f);
                        }
                    }
                }
            }

            self.laminar_ring = Some(LaminarGpuRing {
                generation: gen,
                textures,
                _nt_handles: nt_handles,
                fence,
                fence_handle,
                staging_tex: None,
                staging_view: None,
                staging_frame: 0,
            });

            if let Some(ref view) = self.control_view {
                unsafe {
                    let cb = view.ptr as *mut LaminarControlBlock;
                    std::ptr::addr_of_mut!((*cb).width).write(width);
                    std::ptr::addr_of_mut!((*cb).height).write(height);
                    std::ptr::addr_of_mut!((*cb).dxgi_format).write(fmt);
                    std::ptr::addr_of_mut!((*cb).alpha_mode).write(self.alpha_mode as u32);
                    std::ptr::addr_of_mut!((*cb).color_space).write(self.color_space as u32);
                    std::ptr::addr_of_mut!((*cb).fence_shared_handle).write(fence_handle_val);
                    (&*(std::ptr::addr_of!((*cb).has_staging_fallback) as *const AtomicU32))
                        .store(0, Ordering::Release);
                    (&*(std::ptr::addr_of!((*cb).generation) as *const AtomicU64))
                        .store(gen, Ordering::Release);
                }
            }
            self.shared_generation.store(gen, Ordering::Release);
        }

        // 2. Spout2 legacy compatibility texture (keyed mutex + 32-bit shareHandle).
        if matches!(self.mode, BroadcastMode::Dual | BroadcastMode::Spout2Only) {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT(fmt as i32),
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
                CPUAccessFlags: 0,
                MiscFlags: D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX.0 as u32,
            };
            let mut tex: Option<ID3D11Texture2D> = None;
            unsafe {
                self.device
                    .CreateTexture2D(&desc, None, Some(&mut tex))
                    .map_err(|e| format!("CreateTexture2D(Spout2) failed: {e}"))?;
            }
            let texture = tex.ok_or_else(|| "null Spout2 texture".to_string())?;
            let res: IDXGIResource = texture
                .cast()
                .map_err(|e| format!("cast IDXGIResource failed: {e}"))?;
            let raw_share = unsafe {
                res.GetSharedHandle()
                    .map_err(|e| format!("GetSharedHandle failed: {e}"))?
            };
            let share_handle_u32 = raw_share.0 as usize as u32;
            let keyed_mutex: Option<IDXGIKeyedMutex> = texture.cast().ok();
            let info = SpoutSharedTextureInfo {
                share_handle: share_handle_u32,
                width,
                height,
                format: fmt,
                usage: 0,
                description: [0; 256],
                partner_id: 0,
            };
            if let Some(ref mut sp) = self.spout2 {
                sp.texture = texture;
                sp.keyed_mutex = keyed_mutex;
                sp.share_handle_u32 = share_handle_u32;
                sp.handle.update_info(info);
            } else {
                let handle = Spout2SenderHandle::register(&self.name, info)
                    .ok_or_else(|| "failed to register Spout2 sender".to_string())?;
                self.spout2 = Some(Spout2Mirror {
                    texture,
                    keyed_mutex,
                    share_handle_u32,
                    handle,
                });
            }
        }

        let _ = self
            .laminar_ring
            .as_ref()
            .and_then(|r| r.fence_handle.as_ref());
        Ok(())
    }

    /// Zero-copy GPU-to-GPU submission of an `ID3D11Texture2D`.
    pub fn submit_texture(
        &mut self,
        src_tex: &ID3D11Texture2D,
        timestamp_ns: u64,
    ) -> Result<(), String> {
        let mut src_desc = D3D11_TEXTURE2D_DESC::default();
        unsafe {
            src_tex.GetDesc(&mut src_desc);
        }
        self.ensure_resources(src_desc.Width, src_desc.Height, src_desc.Format.0 as u32)?;

        self.frame_counter = self.frame_counter.wrapping_add(1);
        let frame_num = self.frame_counter;

        // 1. Update Laminar Native triple-buffered ring + GPU fence.
        if let Some(ref mut ring) = self.laminar_ring {
            let slot = (frame_num as usize) % LAMINAR_RING_SLOTS;
            unsafe {
                self.context.CopyResource(&ring.textures[slot], src_tex);
                if let Some(ref fence) = ring.fence {
                    if let Ok(ctx4) = self.context.cast::<ID3D11DeviceContext4>() {
                        let _ = ctx4.Signal(fence, frame_num);
                    }
                }
                self.context.Flush();
            }

            // Lazy on-demand cross-GPU staging mirror (0% CPU cost unless requested!).
            let staging_needed = self.force_staging
                || self.control_view.as_ref().is_some_and(|v| unsafe {
                    let cb = v.ptr as *const LaminarControlBlock;
                    (&*(std::ptr::addr_of!((*cb).receiver_staging_request) as *const AtomicU32))
                        .load(Ordering::Acquire)
                        != 0
                });
            if staging_needed {
                self.update_staging_mirror(src_tex, frame_num);
            }

            if let Some(ref view) = self.control_view {
                unsafe {
                    let cb = view.ptr as *mut LaminarControlBlock;
                    (&*(std::ptr::addr_of!((*cb).published_slot) as *const AtomicU32))
                        .store(slot as u32, Ordering::Release);
                    (&*(std::ptr::addr_of!((*cb).timestamp_ns) as *const AtomicU64))
                        .store(timestamp_ns, Ordering::Release);
                    (&*(std::ptr::addr_of!((*cb).published_frame) as *const AtomicU64))
                        .store(frame_num, Ordering::Release);
                }
            }
        }

        // 2. Update Spout2 legacy mirror (non-blocking 8 ms keyed-mutex wait so stalled
        // legacy Spout2 receivers can NEVER freeze OBS or Laminar senders!).
        if let Some(ref sp) = self.spout2 {
            let mut copied = false;
            if let Some(ref km) = sp.keyed_mutex {
                let locked = unsafe { km.AcquireSync(0, SPOUT_SYNC_TIMEOUT_MS).is_ok() };
                if locked {
                    unsafe {
                        self.context.CopyResource(&sp.texture, src_tex);
                        self.context.Flush();
                        let _ = km.ReleaseSync(0);
                    }
                    copied = true;
                }
            } else if let Some(_g) = sp.handle.access_mutex().lock(SPOUT_SYNC_TIMEOUT_MS) {
                unsafe {
                    self.context.CopyResource(&sp.texture, src_tex);
                    self.context.Flush();
                }
                copied = true;
            }
            if copied {
                sp.handle.signal_new_frame();
            }
        }

        Ok(())
    }

    fn update_staging_mirror(&mut self, src_tex: &ID3D11Texture2D, frame_num: u64) {
        let Some(ref mut ring) = self.laminar_ring else {
            return;
        };
        let (w, h, fmt) = (self.width, self.height, self.dxgi_format);
        let bpp = bytes_per_pixel(fmt);
        let row_bytes = (w as usize).saturating_mul(bpp);
        let frame_bytes = row_bytes.saturating_mul(h as usize);

        if ring.staging_tex.is_none() {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: w,
                Height: h,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT(fmt as i32),
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
            };
            let mut st: Option<ID3D11Texture2D> = None;
            if unsafe { self.device.CreateTexture2D(&desc, None, Some(&mut st)) }.is_ok() {
                ring.staging_tex = st;
            }
        }
        if ring.staging_view.is_none() {
            let map_name = staging_map_name(&self.id_hex, ring.generation);
            let total = staging_mirror_bytes(w, h, fmt);
            if let Some((view, _)) = MappedView::create_rw_w(&map_name, total) {
                unsafe {
                    let hdr = view.ptr as *mut StagingMirrorHeader;
                    std::ptr::write_bytes(
                        hdr.cast::<u8>(),
                        0,
                        std::mem::size_of::<StagingMirrorHeader>(),
                    );
                    std::ptr::addr_of_mut!((*hdr).magic).write(STAGING_MAGIC);
                    std::ptr::addr_of_mut!((*hdr).version).write(STAGING_VERSION);
                    std::ptr::addr_of_mut!((*hdr).width).write(w);
                    std::ptr::addr_of_mut!((*hdr).height).write(h);
                    std::ptr::addr_of_mut!((*hdr).dxgi_format).write(fmt);
                    std::ptr::addr_of_mut!((*hdr).row_bytes).write(row_bytes as u32);
                }
                ring.staging_view = Some(view);
                if let Some(ref ctrl) = self.control_view {
                    unsafe {
                        let cb = ctrl.ptr as *mut LaminarControlBlock;
                        (&*(std::ptr::addr_of!((*cb).has_staging_fallback) as *const AtomicU32))
                            .store(1, Ordering::Release);
                    }
                }
            }
        }

        let (Some(ref st_tex), Some(ref view)) = (&ring.staging_tex, &ring.staging_view) else {
            return;
        };
        unsafe {
            self.context.CopyResource(st_tex, src_tex);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            if self
                .context
                .Map(st_tex, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .is_ok()
            {
                let slot = (ring.staging_frame & 1) as usize;
                let base = view
                    .ptr
                    .add(std::mem::size_of::<StagingMirrorHeader>() + slot * frame_bytes);
                let src_base = mapped.pData.cast::<u8>();
                let src_pitch = mapped.RowPitch as usize;
                for y in 0..h as usize {
                    std::ptr::copy_nonoverlapping(
                        src_base.add(y * src_pitch),
                        base.add(y * row_bytes),
                        row_bytes,
                    );
                }
                self.context.Unmap(st_tex, 0);
                ring.staging_frame = frame_num;
                let hdr = view.ptr as *mut StagingMirrorHeader;
                (&*(std::ptr::addr_of!((*hdr).published_slot) as *const AtomicU32))
                    .store(slot as u32, Ordering::Release);
                (&*(std::ptr::addr_of!((*hdr).published_frame) as *const AtomicU64))
                    .store(frame_num, Ordering::Release);
            }
        }
    }

    /// Uploads a CPU pixel buffer and broadcasts it through Laminar/Spout2.
    pub fn submit_cpu_bytes(
        &mut self,
        bytes: &[u8],
        width: u32,
        height: u32,
        stride_bytes: u32,
        dxgi_format: u32,
        timestamp_ns: u64,
    ) -> Result<(), String> {
        let fmt = canonical_texture_format(dxgi_format);
        let min_row = (width as usize).saturating_mul(bytes_per_pixel(fmt));
        let stride = if stride_bytes == 0 {
            min_row as u32
        } else {
            stride_bytes
        };
        if (stride as usize) < min_row
            || bytes.len() < (stride as usize).saturating_mul(height as usize)
        {
            return Err("CPU pixel buffer is smaller than width/height/stride".to_string());
        }

        let need_new_upload = match self.cpu_upload_tex {
            Some(ref t) => {
                let mut d = D3D11_TEXTURE2D_DESC::default();
                unsafe { t.GetDesc(&mut d) };
                d.Width != width || d.Height != height || d.Format.0 as u32 != fmt
            }
            None => true,
        };
        if need_new_upload {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT(fmt as i32),
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let mut tex: Option<ID3D11Texture2D> = None;
            unsafe {
                self.device
                    .CreateTexture2D(&desc, None, Some(&mut tex))
                    .map_err(|e| format!("CreateTexture2D(upload) failed: {e}"))?;
            }
            self.cpu_upload_tex = tex;
        }
        let upload = self
            .cpu_upload_tex
            .clone()
            .ok_or_else(|| "missing upload texture".to_string())?;
        unsafe {
            self.context
                .UpdateSubresource(&upload, 0, None, bytes.as_ptr().cast(), stride, 0);
        }
        self.submit_texture(&upload, timestamp_ns)
    }

    /// Publishes interleaved float32 PCM audio into the lock-free Laminar broadcast ring.
    pub fn submit_audio(
        &mut self,
        interleaved_f32: &[f32],
        channels: u32,
        sample_rate: u32,
        timestamp_ns: u64,
    ) -> Result<(), String> {
        self.audio_handle
            .submit_audio(interleaved_f32, channels, sample_rate, timestamp_ns)
    }
}

impl Drop for LaminarSender {
    fn drop(&mut self) {
        self.shared_generation.store(0, Ordering::Release);
        if let Ok(mut guard) = self.audio_handle.inner.lock() {
            *guard = None;
        }
        if let Some(ref view) = self.control_view {
            unsafe {
                let cb = view.ptr as *mut LaminarControlBlock;
                (&*(std::ptr::addr_of!((*cb).alive) as *const AtomicU32))
                    .store(0, Ordering::Release);
            }
            unregister_sender_from_directory(&self.id_hex);
        }
        self.spout2 = None;
        self.laminar_ring = None;
    }
}
