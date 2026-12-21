//! Laminar Native v1 wire protocol: hashed kernel names, global directory with automatic
//! dead-PID GC, triple-buffered per-sender control block, and on-demand cross-GPU staging mirror.

use crate::types::{
    bytes_per_pixel, read_fixed_utf8, write_fixed_utf8, AlphaMode, ColorSpace, ProtocolKind,
    StreamInfo,
};
use crate::win32_ipc::{is_pid_alive, MappedView, NamedMutex};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

pub const DIRECTORY_MAGIC: u32 = 0x444E_4D4C; // "LMND"
pub const DIRECTORY_VERSION: u32 = 1;
pub const DIRECTORY_MAX_SLOTS: usize = 128;
pub const DIRECTORY_NAME: &str = r"Local\LaminarDirectory_v1";
pub const DIRECTORY_MUTEX_NAME: &str = r"Local\LaminarDirectory_v1_mutex";

pub const CONTROL_MAGIC: u32 = 0x434E_4D4C; // "LMNC"
pub const CONTROL_VERSION: u32 = 1;
pub const CONTROL_BYTES: usize = 4096;
pub const LAMINAR_RING_SLOTS: usize = 3;

pub const STAGING_MAGIC: u32 = 0x534E_4D4C; // "LMNS"
pub const STAGING_VERSION: u32 = 1;

const MUTEX_TIMEOUT_MS: u32 = 50;

/// Deterministic 128-bit FNV-1a-derived identifier (32 uppercase hex chars) so arbitrary
/// UTF-8 sender names (spaces, slashes, Unicode) always map to valid short Win32 kernel names.
pub fn sender_id_hex(name: &str) -> String {
    let mut h1: u64 = 0xcbf2_9ce4_8422_2325;
    let mut h2: u64 = 0x8422_2325_cbf2_9ce4;
    for &b in name.as_bytes() {
        h1 ^= b as u64;
        h1 = h1.wrapping_mul(0x0000_0100_0000_01b3);
        h2 = h2.rotate_left(7) ^ (b as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        h2 = h2.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    }
    h1 ^= name.len() as u64;
    h2 ^= (name.len() as u64).wrapping_mul(0x94d0_49bb_1331_11eb);
    format!("{h1:016X}{h2:016X}")
}

pub fn control_map_name(id_hex: &str) -> String {
    format!(r"Local\Laminar_S_{id_hex}")
}

pub fn texture_nt_name(id_hex: &str, generation: u64, slot: u32) -> String {
    format!(r"Local\Laminar_T_{id_hex}_{generation}_{slot}")
}

pub fn audio_map_name(id_hex: &str, generation: u64) -> String {
    format!(r"Local\Laminar_A_{id_hex}_{generation}")
}

pub fn staging_map_name(id_hex: &str, generation: u64) -> String {
    format!(r"Local\Laminar_C_{id_hex}_{generation}")
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DirectoryHeader {
    pub magic: u32,
    pub version: u32,
    pub max_slots: u32,
    pub _reserved: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DirectorySlot {
    pub active: u32,
    pub owner_pid: u32,
    pub id_hex: [u8; 32],
    pub name: [u8; 208],
    pub _reserved: [u8; 8],
}

pub const DIRECTORY_BYTES: usize = std::mem::size_of::<DirectoryHeader>()
    + DIRECTORY_MAX_SLOTS * std::mem::size_of::<DirectorySlot>();

#[repr(C, align(64))]
pub struct LaminarControlBlock {
    pub magic: u32,
    pub version: u32,
    pub owner_pid: u32,
    pub alive: u32,
    pub adapter_luid: i64,
    pub generation: u64,
    pub width: u32,
    pub height: u32,
    pub dxgi_format: u32,
    pub alpha_mode: u32,
    pub color_space: u32,
    pub sdr_white_nits: f32,
    pub fps_num: u32,
    pub fps_den: u32,
    pub slot_count: u32,
    pub _pad0: u32,
    pub fence_shared_handle: u64,
    pub published_frame: u64,
    pub published_slot: u32,
    pub _pad1: u32,
    pub timestamp_ns: u64,
    pub has_staging_fallback: u32,
    pub receiver_staging_request: u32,
    pub has_audio: u32,
    pub _pad2: u32,
    pub name: [u8; 256],
    pub app_description: [u8; 256],
}

#[repr(C, align(64))]
pub struct StagingMirrorHeader {
    pub magic: u32,
    pub version: u32,
    pub width: u32,
    pub height: u32,
    pub dxgi_format: u32,
    pub row_bytes: u32,
    pub published_slot: u32,
    pub _pad: u32,
    pub published_frame: u64,
}

/// Keeps `Local\LaminarDirectory_v1` and its mutex alive in the Windows kernel
/// for as long as at least one sender (or directory test) holds it.
pub struct DirectoryKeepAlive {
    _view: MappedView,
    _mutex: NamedMutex,
}

fn open_or_create_directory() -> Option<(MappedView, NamedMutex)> {
    let mutex = NamedMutex::create_w(DIRECTORY_MUTEX_NAME)?;
    let _guard = mutex.lock(MUTEX_TIMEOUT_MS)?;
    let (view, _existed) = MappedView::create_rw_w(DIRECTORY_NAME, DIRECTORY_BYTES)?;
    unsafe {
        let hdr = view.ptr as *mut DirectoryHeader;
        if std::ptr::addr_of!((*hdr).magic).read() != DIRECTORY_MAGIC
            || std::ptr::addr_of!((*hdr).version).read() != DIRECTORY_VERSION
        {
            std::ptr::write_bytes(view.ptr, 0, DIRECTORY_BYTES);
            std::ptr::addr_of_mut!((*hdr).magic).write(DIRECTORY_MAGIC);
            std::ptr::addr_of_mut!((*hdr).version).write(DIRECTORY_VERSION);
            std::ptr::addr_of_mut!((*hdr).max_slots).write(DIRECTORY_MAX_SLOTS as u32);
        }
    }
    drop(_guard);
    Some((view, mutex))
}

fn slot_is_alive(slot: &DirectorySlot) -> bool {
    if slot.active == 0 {
        return false;
    }
    if !is_pid_alive(slot.owner_pid) {
        return false;
    }
    let id = read_fixed_utf8(&slot.id_hex);
    if id.is_empty() {
        return false;
    }
    let ctrl_name = control_map_name(&id);
    let Some(view) = MappedView::open_w(&ctrl_name, false, CONTROL_BYTES) else {
        return false;
    };
    unsafe {
        let cb = view.ptr as *const LaminarControlBlock;
        let magic = std::ptr::addr_of!((*cb).magic).read();
        let alive =
            (&*(std::ptr::addr_of!((*cb).alive) as *const AtomicU32)).load(Ordering::Acquire);
        magic == CONTROL_MAGIC && alive != 0
    }
}

/// Registers a sender name in `Local\LaminarDirectory_v1`, reaping dead slots automatically.
/// Callers must hold the returned `DirectoryKeepAlive` for the sender's lifetime so the
/// pagefile-backed directory section and mutex stay alive in the Windows kernel.
pub fn register_sender_in_directory(
    name: &str,
    id_hex: &str,
    owner_pid: u32,
) -> Option<DirectoryKeepAlive> {
    let (view, mutex) = open_or_create_directory()?;
    let guard = mutex.lock(MUTEX_TIMEOUT_MS)?;
    let ok = unsafe {
        let base = view.ptr.add(std::mem::size_of::<DirectoryHeader>()) as *mut DirectorySlot;
        let mut free_idx: Option<usize> = None;
        let mut updated_existing = false;
        for i in 0..DIRECTORY_MAX_SLOTS {
            let slot = &mut *base.add(i);
            if slot.active != 0 {
                let existing_id = read_fixed_utf8(&slot.id_hex);
                if existing_id == id_hex {
                    slot.owner_pid = owner_pid;
                    write_fixed_utf8(&mut slot.name, name);
                    updated_existing = true;
                    break;
                }
                if !slot_is_alive(slot) {
                    std::ptr::write_bytes(slot, 0, 1);
                    if free_idx.is_none() {
                        free_idx = Some(i);
                    }
                }
            } else if free_idx.is_none() {
                free_idx = Some(i);
            }
        }
        if updated_existing {
            true
        } else if let Some(idx) = free_idx {
            let slot = &mut *base.add(idx);
            std::ptr::write_bytes(slot, 0, 1);
            slot.active = 1;
            slot.owner_pid = owner_pid;
            let id_bytes = id_hex.as_bytes();
            let id_len = id_bytes.len().min(slot.id_hex.len());
            slot.id_hex[..id_len].copy_from_slice(&id_bytes[..id_len]);
            write_fixed_utf8(&mut slot.name, name);
            true
        } else {
            false
        }
    };
    drop(guard);
    ok.then_some(DirectoryKeepAlive {
        _view: view,
        _mutex: mutex,
    })
}

/// Removes a sender from `Local\LaminarDirectory_v1`.
pub fn unregister_sender_from_directory(id_hex: &str) {
    let Some((view, mutex)) = open_or_create_directory() else {
        return;
    };
    let Some(_guard) = mutex.lock(MUTEX_TIMEOUT_MS) else {
        return;
    };
    unsafe {
        let base = view.ptr.add(std::mem::size_of::<DirectoryHeader>()) as *mut DirectorySlot;
        for i in 0..DIRECTORY_MAX_SLOTS {
            let slot = &mut *base.add(i);
            if slot.active != 0 && read_fixed_utf8(&slot.id_hex) == id_hex {
                std::ptr::write_bytes(slot, 0, 1);
            }
        }
    }
}

/// Removes dead/orphaned Laminar directory slots and returns the number of entries reaped.
pub fn clean_orphaned_laminar_senders() -> usize {
    let Some((view, mutex)) = open_or_create_directory() else {
        return 0;
    };
    let Some(_guard) = mutex.lock(MUTEX_TIMEOUT_MS) else {
        return 0;
    };
    let mut cleaned = 0usize;
    unsafe {
        let base = view.ptr.add(std::mem::size_of::<DirectoryHeader>()) as *mut DirectorySlot;
        for i in 0..DIRECTORY_MAX_SLOTS {
            let slot = &mut *base.add(i);
            if slot.active != 0 && !slot_is_alive(slot) {
                std::ptr::write_bytes(slot, 0, 1);
                cleaned += 1;
            }
        }
    }
    cleaned
}

/// Discovers all live Laminar Native v1 streams, automatically reaping orphaned slots.
pub fn discover_laminar_streams() -> Vec<StreamInfo> {
    let mut results = Vec::new();
    let Some(mutex) = NamedMutex::open_w(DIRECTORY_MUTEX_NAME) else {
        return results;
    };
    let Some(_guard) = mutex.lock(MUTEX_TIMEOUT_MS) else {
        return results;
    };
    let Some(view) = MappedView::open_w(DIRECTORY_NAME, true, DIRECTORY_BYTES) else {
        return results;
    };
    unsafe {
        let hdr = view.ptr as *const DirectoryHeader;
        if std::ptr::addr_of!((*hdr).magic).read() != DIRECTORY_MAGIC
            || std::ptr::addr_of!((*hdr).version).read() != DIRECTORY_VERSION
        {
            return results;
        }
        let base = view.ptr.add(std::mem::size_of::<DirectoryHeader>()) as *mut DirectorySlot;
        for i in 0..DIRECTORY_MAX_SLOTS {
            let slot = &mut *base.add(i);
            if slot.active == 0 {
                continue;
            }
            if !slot_is_alive(slot) {
                std::ptr::write_bytes(slot, 0, 1);
                continue;
            }
            let id = read_fixed_utf8(&slot.id_hex);
            let ctrl_name = control_map_name(&id);
            let Some(ctrl_view) = MappedView::open_w(&ctrl_name, false, CONTROL_BYTES) else {
                continue;
            };
            let cb = ctrl_view.ptr as *const LaminarControlBlock;
            let name = read_fixed_utf8(&(*cb).name);
            let width = std::ptr::addr_of!((*cb).width).read();
            let height = std::ptr::addr_of!((*cb).height).read();
            let dxgi_format = std::ptr::addr_of!((*cb).dxgi_format).read();
            let alpha_raw = std::ptr::addr_of!((*cb).alpha_mode).read();
            let cs_raw = std::ptr::addr_of!((*cb).color_space).read();
            let owner_pid = std::ptr::addr_of!((*cb).owner_pid).read();
            let adapter_luid = std::ptr::addr_of!((*cb).adapter_luid).read();
            let has_audio = (&*(std::ptr::addr_of!((*cb).has_audio) as *const AtomicU32))
                .load(Ordering::Acquire)
                != 0;
            let frame_number = (&*(std::ptr::addr_of!((*cb).published_frame) as *const AtomicU64))
                .load(Ordering::Acquire);

            results.push(StreamInfo {
                name,
                protocol: ProtocolKind::LaminarV1,
                also_spout2: false,
                width,
                height,
                dxgi_format,
                alpha_mode: AlphaMode::try_from(alpha_raw).unwrap_or(AlphaMode::Premultiplied),
                color_space: ColorSpace::try_from(cs_raw).unwrap_or(ColorSpace::Srgb),
                owner_pid: Some(owner_pid),
                adapter_luid: Some(adapter_luid),
                has_audio,
                frame_number,
            });
        }
    }
    results
}

/// Initializes a freshly mapped `LaminarControlBlock` in place (never on the stack).
///
/// # Safety
/// `ptr` must point to a valid writable allocation of at least `CONTROL_BYTES` bytes.
pub unsafe fn init_control_block(
    ptr: *mut u8,
    name: &str,
    owner_pid: u32,
    adapter_luid: i64,
    alpha_mode: AlphaMode,
    color_space: ColorSpace,
) {
    std::ptr::write_bytes(ptr, 0, CONTROL_BYTES);
    let cb = ptr as *mut LaminarControlBlock;
    std::ptr::addr_of_mut!((*cb).magic).write(CONTROL_MAGIC);
    std::ptr::addr_of_mut!((*cb).version).write(CONTROL_VERSION);
    std::ptr::addr_of_mut!((*cb).owner_pid).write(owner_pid);
    std::ptr::addr_of_mut!((*cb).alive).write(1);
    std::ptr::addr_of_mut!((*cb).adapter_luid).write(adapter_luid);
    std::ptr::addr_of_mut!((*cb).alpha_mode).write(alpha_mode as u32);
    std::ptr::addr_of_mut!((*cb).color_space).write(color_space as u32);
    std::ptr::addr_of_mut!((*cb).sdr_white_nits).write(80.0);
    std::ptr::addr_of_mut!((*cb).slot_count).write(LAMINAR_RING_SLOTS as u32);
    write_fixed_utf8(&mut (*cb).name, name);
    write_fixed_utf8(&mut (*cb).app_description, "Laminar v1.0 (Plexus Forge)");
}

pub fn staging_mirror_bytes(width: u32, height: u32, dxgi_format: u32) -> usize {
    let bpp = bytes_per_pixel(dxgi_format);
    let frame_bytes = (width as usize)
        .saturating_mul(height as usize)
        .saturating_mul(bpp);
    std::mem::size_of::<StagingMirrorHeader>() + frame_bytes * 2
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_struct_sizes_fit_bounds() {
        assert_eq!(std::mem::size_of::<DirectoryHeader>(), 16);
        assert_eq!(std::mem::size_of::<DirectorySlot>(), 256);
        assert!(std::mem::size_of::<LaminarControlBlock>() <= CONTROL_BYTES);
        assert_eq!(std::mem::align_of::<LaminarControlBlock>(), 64);
    }

    #[test]
    fn sender_id_hash_handles_unicode_and_slashes() {
        let id1 = sender_id_hex("VTube Studio / Main Avatar (60fps)");
        let id2 = sender_id_hex("VTube Studio / Main Avatar (60fps)");
        let id3 = sender_id_hex("OBS Program");
        assert_eq!(id1.len(), 32);
        assert_eq!(id1, id2);
        assert_ne!(id1, id3);
        assert!(id1.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn directory_registers_and_reaps_dead_pid() {
        let dead_name = format!("__laminar_dead_test_{}", std::process::id());
        let dead_id = sender_id_hex(&dead_name);
        // PID 0 is never alive, so cleanup must reap it immediately.
        let _keepalive =
            register_sender_in_directory(&dead_name, &dead_id, 0).expect("register dead slot");
        let reaped = clean_orphaned_laminar_senders();
        assert!(reaped >= 1, "expected dead slot to be reaped");
    }
}
