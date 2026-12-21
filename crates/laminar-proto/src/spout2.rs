//! 100% wire-compatible Spout2 IPC implementation (zero `SpoutLibrary.dll` dependency).
//! Verified against upstream `leadedge/Spout2` headers:
//! - Registry: `HKCU\Software\Leading Edge\Spout\MaxSenders` (default 64)
//! - Sender list map: `"SpoutSenderNames"` + `"SpoutSenderNames_mutex"`
//! - Active sender map: `"ActiveSenderName"` (256B) + `"ActiveSenderName_mutex"`
//! - Per-sender info map: `<SenderName>` (280B `SharedTextureInfo`) + `"<SenderName>_mutex"`
//! - Access mutex: `"<SenderName>_SpoutAccessMutex"`
//! - Frame count semaphore: `"<SenderName>_Count_Semaphore"`

use crate::types::{
    infer_spout2_color_space, read_fixed_utf8, write_fixed_utf8, AlphaMode, ProtocolKind,
    StreamInfo,
};
use crate::win32_ipc::{MappedView, NamedMutex, NamedSemaphore};
use windows::core::PCWSTR;
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};

pub const SPOUT_MAX_NAME_LEN: usize = 256;
pub const SPOUT_DEFAULT_MAX_SENDERS: usize = 64;
pub const SPOUT_SENDER_NAMES_MAP: &str = "SpoutSenderNames";
pub const SPOUT_SENDER_NAMES_MUTEX: &str = "SpoutSenderNames_mutex";
pub const SPOUT_ACTIVE_SENDER_MAP: &str = "ActiveSenderName";
pub const SPOUT_ACTIVE_SENDER_MUTEX: &str = "ActiveSenderName_mutex";
pub const SPOUT_SYNC_TIMEOUT_MS: u32 = 8;

/// Exact 280-byte Spout2 `SharedTextureInfo` layout.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct SpoutSharedTextureInfo {
    pub share_handle: u32,
    pub width: u32,
    pub height: u32,
    pub format: u32,
    pub usage: u32,
    pub description: [u8; 256],
    pub partner_id: u32,
}

impl Default for SpoutSharedTextureInfo {
    fn default() -> Self {
        Self {
            share_handle: 0,
            width: 0,
            height: 0,
            format: 0,
            usage: 0,
            description: [0; 256],
            partner_id: 0,
        }
    }
}

pub fn spout_access_mutex_name(sender_name: &str) -> String {
    format!("{sender_name}_SpoutAccessMutex")
}

pub fn spout_info_mutex_name(sender_name: &str) -> String {
    format!("{sender_name}_mutex")
}

pub fn spout_frame_semaphore_name(sender_name: &str) -> String {
    format!("{sender_name}_Count_Semaphore")
}

/// Reads `HKCU\Software\Leading Edge\Spout\MaxSenders`, defaulting to 64.
pub fn spout_max_senders() -> usize {
    let subkey = crate::win32_ipc::to_wide_nul(r"Software\Leading Edge\Spout");
    let value = crate::win32_ipc::to_wide_nul("MaxSenders");
    let mut data: u32 = SPOUT_DEFAULT_MAX_SENDERS as u32;
    let mut size: u32 = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            PCWSTR(value.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut data as *mut u32).cast()),
            Some(&mut size),
        )
    };
    if status.is_ok() && (1..=1024).contains(&data) {
        data as usize
    } else {
        SPOUT_DEFAULT_MAX_SENDERS
    }
}

pub fn read_active_spout2_sender() -> Option<String> {
    let mutex = NamedMutex::open_a(SPOUT_ACTIVE_SENDER_MUTEX);
    let _guard = mutex.as_ref().and_then(|m| m.lock(SPOUT_SYNC_TIMEOUT_MS));
    let view = MappedView::open_a(SPOUT_ACTIVE_SENDER_MAP, false, SPOUT_MAX_NAME_LEN)?;
    if view.size < SPOUT_MAX_NAME_LEN {
        return None;
    }
    let slice = unsafe { std::slice::from_raw_parts(view.ptr, SPOUT_MAX_NAME_LEN) };
    let name = read_fixed_utf8(slice);
    (!name.is_empty()).then_some(name)
}

pub fn set_active_spout2_sender(name: &str) {
    let Some(mutex) = NamedMutex::create_a(SPOUT_ACTIVE_SENDER_MUTEX) else {
        return;
    };
    let Some(_guard) = mutex.lock(50) else {
        return;
    };
    if let Some((view, _)) = MappedView::create_rw_a(SPOUT_ACTIVE_SENDER_MAP, SPOUT_MAX_NAME_LEN) {
        let slice = unsafe { std::slice::from_raw_parts_mut(view.ptr, SPOUT_MAX_NAME_LEN) };
        write_fixed_utf8(slice, name);
    }
}

pub fn read_spout2_sender_info(name: &str) -> Option<SpoutSharedTextureInfo> {
    let mutex = NamedMutex::open_a(&spout_info_mutex_name(name));
    let _guard = mutex.as_ref().and_then(|m| m.lock(SPOUT_SYNC_TIMEOUT_MS));
    let view = MappedView::open_a(name, false, std::mem::size_of::<SpoutSharedTextureInfo>())?;
    if view.size < std::mem::size_of::<SpoutSharedTextureInfo>() {
        return None;
    }
    let info = unsafe { (view.ptr as *const SpoutSharedTextureInfo).read_unaligned() };
    Some(info)
}

/// Active Spout2 sender registration handle; unregisters cleanly on `Drop`.
pub struct Spout2SenderHandle {
    name: String,
    _info_view: MappedView,
    info_mutex: NamedMutex,
    access_mutex: NamedMutex,
    frame_semaphore: NamedSemaphore,
    _names_view: MappedView,
    _names_mutex: NamedMutex,
}

impl Spout2SenderHandle {
    pub fn register(name: &str, info: SpoutSharedTextureInfo) -> Option<Self> {
        let max_senders = spout_max_senders();
        let list_bytes = max_senders * SPOUT_MAX_NAME_LEN;
        let names_mutex = NamedMutex::create_a(SPOUT_SENDER_NAMES_MUTEX)?;
        let (names_view, _) = MappedView::create_rw_a(SPOUT_SENDER_NAMES_MAP, list_bytes)?;
        let info_mutex = NamedMutex::create_a(&spout_info_mutex_name(name))?;
        let (info_view, _) =
            MappedView::create_rw_a(name, std::mem::size_of::<SpoutSharedTextureInfo>())?;
        let access_mutex = NamedMutex::create_a(&spout_access_mutex_name(name))?;
        let frame_semaphore =
            NamedSemaphore::create_a(&spout_frame_semaphore_name(name), 0, i32::MAX)?;

        // Write initial 280-byte SharedTextureInfo.
        if let Some(_g) = info_mutex.lock(50) {
            unsafe {
                (info_view.ptr as *mut SpoutSharedTextureInfo).write_unaligned(info);
            }
        }

        // Insert into SpoutSenderNames table (preserving actual mapped RegionSize).
        if let Some(_g) = names_mutex.lock(50) {
            let slots = names_view.size / SPOUT_MAX_NAME_LEN;
            let mut free_slot: Option<usize> = None;
            let mut found = false;
            for i in 0..slots {
                let slice = unsafe {
                    std::slice::from_raw_parts_mut(
                        names_view.ptr.add(i * SPOUT_MAX_NAME_LEN),
                        SPOUT_MAX_NAME_LEN,
                    )
                };
                if slice[0] == 0 {
                    if free_slot.is_none() {
                        free_slot = Some(i);
                    }
                } else if read_fixed_utf8(slice) == name {
                    found = true;
                    break;
                }
            }
            if !found {
                if let Some(i) = free_slot {
                    let slice = unsafe {
                        std::slice::from_raw_parts_mut(
                            names_view.ptr.add(i * SPOUT_MAX_NAME_LEN),
                            SPOUT_MAX_NAME_LEN,
                        )
                    };
                    write_fixed_utf8(slice, name);
                }
            }
        }

        if read_active_spout2_sender().is_none() {
            set_active_spout2_sender(name);
        }

        Some(Self {
            name: name.to_string(),
            _info_view: info_view,
            info_mutex,
            access_mutex,
            frame_semaphore,
            _names_view: names_view,
            _names_mutex: names_mutex,
        })
    }

    pub fn update_info(&self, info: SpoutSharedTextureInfo) {
        if let Some(_g) = self.info_mutex.lock(SPOUT_SYNC_TIMEOUT_MS) {
            unsafe {
                (self._info_view.ptr as *mut SpoutSharedTextureInfo).write_unaligned(info);
            }
        }
    }

    pub fn access_mutex(&self) -> &NamedMutex {
        &self.access_mutex
    }

    pub fn signal_new_frame(&self) {
        self.frame_semaphore.signal_spout2_frame();
    }
}

impl Drop for Spout2SenderHandle {
    fn drop(&mut self) {
        if let Some(names_mutex) = NamedMutex::open_a(SPOUT_SENDER_NAMES_MUTEX) {
            if let Some(_g) = names_mutex.lock(50) {
                let slots = self._names_view.size / SPOUT_MAX_NAME_LEN;
                for i in 0..slots {
                    let slice = unsafe {
                        std::slice::from_raw_parts_mut(
                            self._names_view.ptr.add(i * SPOUT_MAX_NAME_LEN),
                            SPOUT_MAX_NAME_LEN,
                        )
                    };
                    if slice[0] != 0 && read_fixed_utf8(slice) == self.name {
                        slice.fill(0);
                    }
                }
            }
        }
    }
}

/// Discovers live Spout2 senders, skipping orphaned names whose per-sender mapping is gone.
pub fn discover_spout2_streams() -> Vec<StreamInfo> {
    let mut results = Vec::new();
    let Some(names_mutex) = NamedMutex::open_a(SPOUT_SENDER_NAMES_MUTEX) else {
        return results;
    };
    let Some(_guard) = names_mutex.lock(50) else {
        return results;
    };
    // Size 0 maps the full existing section regardless of MaxSenders (10/40/64/etc).
    let Some(view) = MappedView::open_a(SPOUT_SENDER_NAMES_MAP, false, 0) else {
        return results;
    };
    let slots = view.size / SPOUT_MAX_NAME_LEN;
    let mut names = Vec::new();
    for i in 0..slots {
        let slice = unsafe {
            std::slice::from_raw_parts(view.ptr.add(i * SPOUT_MAX_NAME_LEN), SPOUT_MAX_NAME_LEN)
        };
        if slice[0] != 0 {
            let n = read_fixed_utf8(slice);
            if !n.is_empty() {
                names.push(n);
            }
        }
    }
    drop(_guard);

    for name in names {
        let Some(info) = read_spout2_sender_info(&name) else {
            continue;
        };
        if info.width == 0 || info.height == 0 || info.share_handle == 0 {
            continue;
        }
        let frame_number = NamedSemaphore::open_a(&spout_frame_semaphore_name(&name))
            .and_then(|s| s.peek_spout2_frame())
            .unwrap_or(0) as u64;
        results.push(StreamInfo {
            name,
            protocol: ProtocolKind::Spout2,
            also_spout2: false,
            width: info.width,
            height: info.height,
            dxgi_format: info.format,
            alpha_mode: AlphaMode::Premultiplied,
            color_space: infer_spout2_color_space(info.format),
            owner_pid: None,
            adapter_luid: None,
            has_audio: false,
            frame_number,
        });
    }
    results
}

/// Removes dead/orphaned names from `"SpoutSenderNames"` and returns how many were removed.
pub fn clean_orphaned_spout2_senders() -> usize {
    let Some(names_mutex) = NamedMutex::open_a(SPOUT_SENDER_NAMES_MUTEX) else {
        return 0;
    };
    let Some(_guard) = names_mutex.lock(50) else {
        return 0;
    };
    let Some(view) = MappedView::open_a(SPOUT_SENDER_NAMES_MAP, true, 0) else {
        return 0;
    };
    let slots = view.size / SPOUT_MAX_NAME_LEN;
    let mut cleaned = 0usize;
    for i in 0..slots {
        let slice = unsafe {
            std::slice::from_raw_parts_mut(view.ptr.add(i * SPOUT_MAX_NAME_LEN), SPOUT_MAX_NAME_LEN)
        };
        if slice[0] != 0 {
            let name = read_fixed_utf8(slice);
            if name.is_empty() || !MappedView::exists_a(&name) {
                slice.fill(0);
                cleaned += 1;
            }
        }
    }
    cleaned
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_texture_info_is_exact_280_bytes() {
        assert_eq!(std::mem::size_of::<SpoutSharedTextureInfo>(), 280);
    }

    #[test]
    fn spout2_registration_discovery_and_semaphore_peek() {
        let name = format!("__LaminarSpoutTest_{}", std::process::id());
        let info = SpoutSharedTextureInfo {
            share_handle: 0x1234,
            width: 320,
            height: 180,
            format: 87,
            usage: 0,
            description: [0; 256],
            partner_id: 0,
        };
        let handle = Spout2SenderHandle::register(&name, info).expect("register");
        handle.signal_new_frame();
        handle.signal_new_frame();

        let sem = NamedSemaphore::open_a(&spout_frame_semaphore_name(&name)).expect("sem");
        // Non-destructive peek preserves count for other receivers.
        let p1 = sem.peek_spout2_frame();
        let p2 = sem.peek_spout2_frame();
        assert_eq!(p1, p2);
        assert!(p1.unwrap_or(0) >= 1);

        let streams = discover_spout2_streams();
        assert!(streams
            .iter()
            .any(|s| s.name == name && s.width == 320 && s.height == 180));
        drop(handle);

        let after = discover_spout2_streams();
        assert!(!after.iter().any(|s| s.name == name));
    }
}
