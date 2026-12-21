//! Dual-protocol D3D11 receiver for Laminar Native v1 (NT handles + GPU fence + on-demand
//! cross-GPU fallback + lock-free audio) and Spout2 (`IDXGIKeyedMutex` + `_Count_Semaphore`).

use crate::device::{create_headless_d3d11_device, device_adapter_luid};
use laminar_proto::audio_ring::{AudioChunkMeta, AudioRingReader};
use laminar_proto::discovery::discover_streams;
use laminar_proto::laminar_v1::{
    audio_map_name, control_map_name, sender_id_hex, staging_map_name, texture_nt_name,
    LaminarControlBlock, StagingMirrorHeader, CONTROL_BYTES, CONTROL_MAGIC, LAMINAR_RING_SLOTS,
    STAGING_MAGIC,
};
use laminar_proto::spout2::{
    read_active_spout2_sender, read_spout2_sender_info, spout_access_mutex_name,
    spout_frame_semaphore_name, SPOUT_SYNC_TIMEOUT_MS,
};
use laminar_proto::types::{
    bytes_per_pixel, canonical_texture_format, infer_spout2_color_space, AlphaMode, ColorSpace,
    ProtocolKind,
};
use laminar_proto::win32_ipc::{to_wide_nul, MappedView, NamedMutex, NamedSemaphore};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use windows::core::{Interface, PCWSTR};
use windows::Win32::Foundation::{DuplicateHandle, DUPLICATE_SAME_ACCESS, HANDLE};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11Device1, ID3D11Device5, ID3D11DeviceContext, ID3D11DeviceContext4,
    ID3D11Fence, ID3D11Texture2D, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE,
    D3D11_CPU_ACCESS_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{IDXGIKeyedMutex, DXGI_SHARED_RESOURCE_READ};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcess, PROCESS_DUP_HANDLE};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SenderSelector {
    Pinned(String),
    ActiveSpout2,
    FirstAvailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameMetadata {
    pub width: u32,
    pub height: u32,
    pub dxgi_format: u32,
    pub alpha_mode: AlphaMode,
    pub color_space: ColorSpace,
    pub protocol: ProtocolKind,
    pub frame_number: u64,
    pub timestamp_ns: u64,
    pub has_audio: bool,
    pub cross_gpu_fallback: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PollStatus {
    Disconnected,
    NoNewFrame,
    Updated(FrameMetadata),
}

struct LaminarConn {
    name: String,
    id_hex: String,
    control: MappedView,
    generation: u64,
    last_frame: u64,
    remote_textures: Vec<ID3D11Texture2D>,
    remote_fence: Option<ID3D11Fence>,
    staging_view: Option<MappedView>,
    audio_reader: Option<AudioRingReader>,
    cross_gpu: bool,
}

struct Spout2Conn {
    name: String,
    share_handle: u32,
    width: u32,
    height: u32,
    format: u32,
    remote_tex: ID3D11Texture2D,
    keyed_mutex: Option<IDXGIKeyedMutex>,
    access_mutex: Option<NamedMutex>,
    semaphore: Option<NamedSemaphore>,
    last_sem_count: Option<i32>,
    frame_counter: u64,
}

pub struct LaminarReceiver {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    adapter_luid: i64,
    laminar_conn: Option<LaminarConn>,
    spout2_conn: Option<Spout2Conn>,
    local_tex: Option<ID3D11Texture2D>,
    local_desc: (u32, u32, u32),
    readback_tex: Option<ID3D11Texture2D>,
    last_meta: Option<FrameMetadata>,
    force_cross_gpu: bool,
}

impl LaminarReceiver {
    pub fn with_device(device: ID3D11Device) -> Result<Self, String> {
        let context = unsafe {
            device
                .GetImmediateContext()
                .map_err(|e| format!("GetImmediateContext failed: {e}"))?
        };
        let adapter_luid = device_adapter_luid(&device).unwrap_or(0);
        Ok(Self {
            device,
            context,
            adapter_luid,
            laminar_conn: None,
            spout2_conn: None,
            local_tex: None,
            local_desc: (0, 0, 0),
            readback_tex: None,
            last_meta: None,
            force_cross_gpu: false,
        })
    }

    pub fn new_standalone() -> Result<Self, String> {
        let (device, _ctx, _luid) = create_headless_d3d11_device()?;
        Self::with_device(device)
    }

    /// Forces the on-demand shared-memory CPU staging mirror path (for testing cross-GPU fallback).
    pub fn set_force_cross_gpu_fallback(&mut self, enable: bool) {
        self.force_cross_gpu = enable;
    }

    pub fn current_texture(&self) -> Option<&ID3D11Texture2D> {
        self.local_tex.as_ref()
    }

    pub fn last_metadata(&self) -> Option<FrameMetadata> {
        self.last_meta
    }

    pub fn disconnect(&mut self) {
        self.laminar_conn = None;
        self.spout2_conn = None;
        self.last_meta = None;
    }

    fn ensure_local_tex(
        &mut self,
        width: u32,
        height: u32,
        dxgi_format: u32,
    ) -> Result<&ID3D11Texture2D, String> {
        let fmt = canonical_texture_format(dxgi_format);
        if self.local_tex.is_none() || self.local_desc != (width, height, fmt) {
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
                MiscFlags: 0,
            };
            let mut tex: Option<ID3D11Texture2D> = None;
            unsafe {
                self.device
                    .CreateTexture2D(&desc, None, Some(&mut tex))
                    .map_err(|e| format!("CreateTexture2D(local) failed: {e}"))?;
            }
            self.local_tex = tex;
            self.local_desc = (width, height, fmt);
        }
        self.local_tex
            .as_ref()
            .ok_or_else(|| "missing local texture".to_string())
    }

    fn resolve_target_name(&self, selector: &SenderSelector) -> Option<(String, ProtocolKind)> {
        match selector {
            SenderSelector::Pinned(name) => {
                if name.is_empty() {
                    return None;
                }
                let id = sender_id_hex(name);
                let ctrl = control_map_name(&id);
                if let Some(view) = MappedView::open_w(&ctrl, false, CONTROL_BYTES) {
                    let alive = unsafe {
                        let cb = view.ptr as *const LaminarControlBlock;
                        std::ptr::addr_of!((*cb).magic).read() == CONTROL_MAGIC
                            && (&*(std::ptr::addr_of!((*cb).alive) as *const AtomicU32))
                                .load(Ordering::Acquire)
                                != 0
                    };
                    if alive {
                        return Some((name.clone(), ProtocolKind::LaminarV1));
                    }
                }
                if read_spout2_sender_info(name).is_some() {
                    return Some((name.clone(), ProtocolKind::Spout2));
                }
                None
            }
            SenderSelector::ActiveSpout2 => {
                let name = read_active_spout2_sender()?;
                let id = sender_id_hex(&name);
                if MappedView::exists_w(&control_map_name(&id)) {
                    Some((name, ProtocolKind::LaminarV1))
                } else if read_spout2_sender_info(&name).is_some() {
                    Some((name, ProtocolKind::Spout2))
                } else {
                    None
                }
            }
            SenderSelector::FirstAvailable => {
                let first = discover_streams().into_iter().next()?;
                Some((first.name, first.protocol))
            }
        }
    }

    pub fn poll_frame(&mut self, selector: &SenderSelector) -> PollStatus {
        let Some((target_name, proto)) = self.resolve_target_name(selector) else {
            self.disconnect();
            return PollStatus::Disconnected;
        };

        match proto {
            ProtocolKind::LaminarV1 => {
                self.spout2_conn = None;
                self.poll_laminar(&target_name)
            }
            ProtocolKind::Spout2 => {
                self.laminar_conn = None;
                self.poll_spout2(&target_name)
            }
        }
    }

    fn poll_laminar(&mut self, name: &str) -> PollStatus {
        let need_open = self.laminar_conn.as_ref().is_none_or(|c| c.name != name);
        if need_open {
            let id_hex = sender_id_hex(name);
            let ctrl_name = control_map_name(&id_hex);
            let Some(control) = MappedView::open_w(&ctrl_name, true, CONTROL_BYTES) else {
                self.laminar_conn = None;
                return PollStatus::Disconnected;
            };
            self.laminar_conn = Some(LaminarConn {
                name: name.to_string(),
                id_hex,
                control,
                generation: 0,
                last_frame: 0,
                remote_textures: Vec::new(),
                remote_fence: None,
                staging_view: None,
                audio_reader: None,
                cross_gpu: false,
            });
        }

        let (
            gen,
            width,
            height,
            fmt,
            alpha_mode,
            color_space,
            owner_pid,
            adapter_luid,
            fence_h_val,
            pub_frame,
            pub_slot,
            ts,
            has_audio,
            has_staging,
        ) = {
            let Some(conn) = self.laminar_conn.as_ref() else {
                return PollStatus::Disconnected;
            };
            unsafe {
                let cb = conn.control.ptr as *const LaminarControlBlock;
                let magic = std::ptr::addr_of!((*cb).magic).read();
                let alive = (&*(std::ptr::addr_of!((*cb).alive) as *const AtomicU32))
                    .load(Ordering::Acquire);
                if magic != CONTROL_MAGIC || alive == 0 {
                    self.laminar_conn = None;
                    return PollStatus::Disconnected;
                }
                let gen = (&*(std::ptr::addr_of!((*cb).generation) as *const AtomicU64))
                    .load(Ordering::Acquire);
                let width = std::ptr::addr_of!((*cb).width).read();
                let height = std::ptr::addr_of!((*cb).height).read();
                let fmt = std::ptr::addr_of!((*cb).dxgi_format).read();
                let alpha = AlphaMode::try_from(std::ptr::addr_of!((*cb).alpha_mode).read())
                    .unwrap_or(AlphaMode::Premultiplied);
                let cs = ColorSpace::try_from(std::ptr::addr_of!((*cb).color_space).read())
                    .unwrap_or(ColorSpace::Srgb);
                let pid = std::ptr::addr_of!((*cb).owner_pid).read();
                let luid = std::ptr::addr_of!((*cb).adapter_luid).read();
                let fh = std::ptr::addr_of!((*cb).fence_shared_handle).read();
                let pf = (&*(std::ptr::addr_of!((*cb).published_frame) as *const AtomicU64))
                    .load(Ordering::Acquire);
                let ps = (&*(std::ptr::addr_of!((*cb).published_slot) as *const AtomicU32))
                    .load(Ordering::Acquire);
                let ts = (&*(std::ptr::addr_of!((*cb).timestamp_ns) as *const AtomicU64))
                    .load(Ordering::Acquire);
                let ha = (&*(std::ptr::addr_of!((*cb).has_audio) as *const AtomicU32))
                    .load(Ordering::Acquire)
                    != 0;
                let hs = (&*(std::ptr::addr_of!((*cb).has_staging_fallback) as *const AtomicU32))
                    .load(Ordering::Acquire)
                    != 0;
                (
                    gen, width, height, fmt, alpha, cs, pid, luid, fh, pf, ps, ts, ha, hs,
                )
            }
        };

        if gen == 0 || width == 0 || height == 0 || pub_frame == 0 {
            return PollStatus::NoNewFrame;
        }

        let cross_gpu = self.force_cross_gpu || adapter_luid != self.adapter_luid;

        // Re-open textures/fence on generation change.
        let need_rebind = self
            .laminar_conn
            .as_ref()
            .is_some_and(|c| c.generation != gen || c.cross_gpu != cross_gpu);
        if need_rebind {
            let id_hex = self.laminar_conn.as_ref().unwrap().id_hex.clone();
            let mut remote_textures = Vec::new();
            let mut remote_fence = None;

            if cross_gpu {
                // Ask sender to activate its lazy CPU staging mirror.
                if let Some(ref conn) = self.laminar_conn {
                    unsafe {
                        let cb = conn.control.ptr as *mut LaminarControlBlock;
                        (&*(std::ptr::addr_of!((*cb).receiver_staging_request)
                            as *const AtomicU32))
                            .store(1, Ordering::Release);
                    }
                }
            } else {
                let Ok(dev1) = self.device.cast::<ID3D11Device1>() else {
                    return PollStatus::Disconnected;
                };
                for slot in 0..LAMINAR_RING_SLOTS as u32 {
                    let nt = texture_nt_name(&id_hex, gen, slot);
                    let nt_w = to_wide_nul(&nt);
                    let Ok(tex) = (unsafe {
                        dev1.OpenSharedResourceByName::<_, ID3D11Texture2D>(
                            PCWSTR(nt_w.as_ptr()),
                            DXGI_SHARED_RESOURCE_READ.0,
                        )
                    }) else {
                        return PollStatus::NoNewFrame;
                    };
                    remote_textures.push(tex);
                }

                // Optionally duplicate sender's shared ID3D11Fence for exact GPU-timeline sync.
                if fence_h_val != 0 {
                    remote_fence = try_open_remote_fence(&self.device, owner_pid, fence_h_val);
                }
            }

            if let Some(ref mut conn) = self.laminar_conn {
                conn.generation = gen;
                conn.last_frame = 0;
                conn.remote_textures = remote_textures;
                conn.remote_fence = remote_fence;
                conn.staging_view = None;
                conn.audio_reader = None;
                conn.cross_gpu = cross_gpu;
            }
        }

        // Open audio ring if sender has published audio.
        if has_audio {
            let open_audio = self
                .laminar_conn
                .as_ref()
                .is_some_and(|c| c.audio_reader.is_none());
            if open_audio {
                let id_hex = self.laminar_conn.as_ref().unwrap().id_hex.clone();
                let reader = AudioRingReader::open(&audio_map_name(&id_hex, gen));
                if let Some(ref mut conn) = self.laminar_conn {
                    conn.audio_reader = reader;
                }
            }
        }

        let last_frame = self
            .laminar_conn
            .as_ref()
            .map(|c| c.last_frame)
            .unwrap_or(0);
        if pub_frame == last_frame {
            return PollStatus::NoNewFrame;
        }

        let Ok(local_tex) = self.ensure_local_tex(width, height, fmt).cloned() else {
            return PollStatus::NoNewFrame;
        };

        if cross_gpu {
            if !has_staging {
                return PollStatus::NoNewFrame;
            }
            let need_staging = self
                .laminar_conn
                .as_ref()
                .is_some_and(|c| c.staging_view.is_none());
            if need_staging {
                let id_hex = self.laminar_conn.as_ref().unwrap().id_hex.clone();
                let st_view = MappedView::open_w(&staging_map_name(&id_hex, gen), false, 0);
                if let Some(ref mut conn) = self.laminar_conn {
                    conn.staging_view = st_view;
                }
            }
            let copied = {
                let Some(ref conn) = self.laminar_conn else {
                    return PollStatus::Disconnected;
                };
                let Some(ref st_view) = conn.staging_view else {
                    return PollStatus::NoNewFrame;
                };
                if st_view.size < std::mem::size_of::<StagingMirrorHeader>() {
                    false
                } else {
                    unsafe {
                        let hdr = st_view.ptr as *const StagingMirrorHeader;
                        if std::ptr::addr_of!((*hdr).magic).read() != STAGING_MAGIC {
                            false
                        } else {
                            let st_frame = (&*(std::ptr::addr_of!((*hdr).published_frame)
                                as *const AtomicU64))
                                .load(Ordering::Acquire);
                            if st_frame == 0 {
                                false
                            } else {
                                let st_slot = (&*(std::ptr::addr_of!((*hdr).published_slot)
                                    as *const AtomicU32))
                                    .load(Ordering::Acquire)
                                    as usize;
                                let row_bytes =
                                    std::ptr::addr_of!((*hdr).row_bytes).read() as usize;
                                let frame_bytes = row_bytes.saturating_mul(height as usize);
                                let offset = std::mem::size_of::<StagingMirrorHeader>()
                                    + (st_slot & 1) * frame_bytes;
                                if offset + frame_bytes <= st_view.size {
                                    let src = st_view.ptr.add(offset);
                                    self.context.UpdateSubresource(
                                        &local_tex,
                                        0,
                                        None,
                                        src.cast(),
                                        row_bytes as u32,
                                        0,
                                    );
                                    true
                                } else {
                                    false
                                }
                            }
                        }
                    }
                }
            };
            if !copied {
                return PollStatus::NoNewFrame;
            }
        } else {
            let slot = (pub_slot as usize).min(LAMINAR_RING_SLOTS - 1);
            let Some(ref conn) = self.laminar_conn else {
                return PollStatus::Disconnected;
            };
            let Some(remote_tex) = conn.remote_textures.get(slot) else {
                return PollStatus::NoNewFrame;
            };
            unsafe {
                if let Some(ref fence) = conn.remote_fence {
                    if let Ok(ctx4) = self.context.cast::<ID3D11DeviceContext4>() {
                        let _ = ctx4.Wait(fence, pub_frame);
                    }
                }
                self.context.CopyResource(&local_tex, remote_tex);
            }
        }

        if let Some(ref mut conn) = self.laminar_conn {
            conn.last_frame = pub_frame;
        }
        let meta = FrameMetadata {
            width,
            height,
            dxgi_format: canonical_texture_format(fmt),
            alpha_mode,
            color_space,
            protocol: ProtocolKind::LaminarV1,
            frame_number: pub_frame,
            timestamp_ns: ts,
            has_audio,
            cross_gpu_fallback: cross_gpu,
        };
        self.last_meta = Some(meta);
        PollStatus::Updated(meta)
    }

    fn poll_spout2(&mut self, name: &str) -> PollStatus {
        let Some(info) = read_spout2_sender_info(name) else {
            self.spout2_conn = None;
            return PollStatus::Disconnected;
        };
        if info.width == 0 || info.height == 0 || info.share_handle == 0 {
            return PollStatus::NoNewFrame;
        }

        let need_open = self.spout2_conn.as_ref().is_none_or(|c| {
            c.name != name
                || c.share_handle != info.share_handle
                || c.width != info.width
                || c.height != info.height
                || c.format != info.format
        });
        if need_open {
            let mut opened: Option<ID3D11Texture2D> = None;
            let raw_h = HANDLE(info.share_handle as usize as *mut _);
            if unsafe { self.device.OpenSharedResource(raw_h, &mut opened) }.is_err() {
                self.spout2_conn = None;
                return PollStatus::Disconnected;
            }
            let Some(remote_tex) = opened else {
                self.spout2_conn = None;
                return PollStatus::Disconnected;
            };
            let keyed_mutex: Option<IDXGIKeyedMutex> = remote_tex.cast().ok();
            let access_mutex = NamedMutex::open_a(&spout_access_mutex_name(name));
            let semaphore = NamedSemaphore::open_a(&spout_frame_semaphore_name(name));
            self.spout2_conn = Some(Spout2Conn {
                name: name.to_string(),
                share_handle: info.share_handle,
                width: info.width,
                height: info.height,
                format: info.format,
                remote_tex,
                keyed_mutex,
                access_mutex,
                semaphore,
                last_sem_count: None,
                frame_counter: 0,
            });
        }

        // Skip redundant copies if the sender's frame-count semaphore didn't advance.
        if let Some(ref mut conn) = self.spout2_conn {
            if let Some(ref sem) = conn.semaphore {
                if let Some(count) = sem.peek_spout2_frame() {
                    if conn.last_sem_count == Some(count) {
                        return PollStatus::NoNewFrame;
                    }
                    conn.last_sem_count = Some(count);
                }
            }
        }

        let fmt = canonical_texture_format(info.format);
        let Ok(local_tex) = self.ensure_local_tex(info.width, info.height, fmt).cloned() else {
            return PollStatus::NoNewFrame;
        };

        let copied = if let Some(ref conn) = self.spout2_conn {
            if let Some(ref km) = conn.keyed_mutex {
                if unsafe { km.AcquireSync(0, SPOUT_SYNC_TIMEOUT_MS).is_ok() } {
                    unsafe {
                        self.context.CopyResource(&local_tex, &conn.remote_tex);
                        let _ = km.ReleaseSync(0);
                    }
                    true
                } else {
                    false
                }
            } else if let Some(ref mtx) = conn.access_mutex {
                if let Some(_g) = mtx.lock(SPOUT_SYNC_TIMEOUT_MS) {
                    unsafe {
                        self.context.CopyResource(&local_tex, &conn.remote_tex);
                    }
                    true
                } else {
                    false
                }
            } else {
                unsafe {
                    self.context.CopyResource(&local_tex, &conn.remote_tex);
                }
                true
            }
        } else {
            false
        };

        if !copied {
            return PollStatus::NoNewFrame;
        }
        let frame_number = if let Some(ref mut conn) = self.spout2_conn {
            conn.frame_counter = conn.frame_counter.wrapping_add(1);
            conn.frame_counter
        } else {
            0
        };
        let meta = FrameMetadata {
            width: info.width,
            height: info.height,
            dxgi_format: fmt,
            alpha_mode: AlphaMode::Premultiplied,
            color_space: infer_spout2_color_space(info.format),
            protocol: ProtocolKind::Spout2,
            frame_number,
            timestamp_ns: 0,
            has_audio: false,
            cross_gpu_fallback: false,
        };
        self.last_meta = Some(meta);
        PollStatus::Updated(meta)
    }

    /// Reads newly available synced PCM audio frames from the active Laminar sender.
    pub fn poll_audio(&mut self, out: &mut Vec<f32>, max_frames: usize) -> Option<AudioChunkMeta> {
        let conn = self.laminar_conn.as_mut()?;
        let reader = conn.audio_reader.as_mut()?;
        reader.read_available(out, max_frames)
    }

    /// Copies the receiver's current `local_tex` into a tightly packed CPU byte buffer.
    pub fn readback_current_cpu(&mut self, out: &mut Vec<u8>) -> Result<FrameMetadata, String> {
        let meta = self
            .last_meta
            .ok_or_else(|| "no frame available for readback".to_string())?;
        let local = self
            .local_tex
            .clone()
            .ok_or_else(|| "missing local texture".to_string())?;

        let need_staging = match self.readback_tex {
            Some(ref t) => {
                let mut d = D3D11_TEXTURE2D_DESC::default();
                unsafe { t.GetDesc(&mut d) };
                d.Width != meta.width
                    || d.Height != meta.height
                    || d.Format.0 as u32 != meta.dxgi_format
            }
            None => true,
        };
        if need_staging {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: meta.width,
                Height: meta.height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT(meta.dxgi_format as i32),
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
            unsafe {
                self.device
                    .CreateTexture2D(&desc, None, Some(&mut st))
                    .map_err(|e| format!("CreateTexture2D(readback) failed: {e}"))?;
            }
            self.readback_tex = st;
        }
        let st = self
            .readback_tex
            .as_ref()
            .ok_or_else(|| "missing staging readback texture".to_string())?;
        let row_bytes = (meta.width as usize).saturating_mul(bytes_per_pixel(meta.dxgi_format));
        out.resize(row_bytes.saturating_mul(meta.height as usize), 0);

        unsafe {
            self.context.CopyResource(st, &local);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.context
                .Map(st, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .map_err(|e| format!("Map(readback) failed: {e}"))?;
            let src = mapped.pData.cast::<u8>();
            let pitch = mapped.RowPitch as usize;
            for y in 0..meta.height as usize {
                std::ptr::copy_nonoverlapping(
                    src.add(y * pitch),
                    out.as_mut_ptr().add(y * row_bytes),
                    row_bytes,
                );
            }
            self.context.Unmap(st, 0);
        }
        Ok(meta)
    }
}

fn try_open_remote_fence(
    device: &ID3D11Device,
    owner_pid: u32,
    remote_handle_val: u64,
) -> Option<ID3D11Fence> {
    let dev5: ID3D11Device5 = device.cast().ok()?;
    let src_proc = unsafe { OpenProcess(PROCESS_DUP_HANDLE, false, owner_pid).ok()? };
    let src_proc = laminar_proto::win32_ipc::OwnedHandle::from_raw(src_proc)?;
    let mut dup = HANDLE::default();
    let ok = unsafe {
        DuplicateHandle(
            src_proc.raw(),
            HANDLE(remote_handle_val as usize as *mut _),
            GetCurrentProcess(),
            &mut dup,
            0,
            false,
            DUPLICATE_SAME_ACCESS,
        )
        .is_ok()
    };
    if !ok {
        return None;
    }
    let dup_owned = laminar_proto::win32_ipc::OwnedHandle::from_raw(dup)?;
    let mut fence: Option<ID3D11Fence> = None;
    unsafe {
        dev5.OpenSharedFence(dup_owned.raw(), &mut fence).ok()?;
    }
    fence
}
