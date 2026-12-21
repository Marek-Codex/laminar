//! Safe RAII wrappers for Win32 named shared memory, mutexes, semaphores, and PID liveness.

use std::ffi::c_void;
use windows::core::{PCSTR, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, HANDLE,
    INVALID_HANDLE_VALUE, WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows::Win32::System::Memory::{
    CreateFileMappingA, CreateFileMappingW, MapViewOfFile, OpenFileMappingA, OpenFileMappingW,
    UnmapViewOfFile, VirtualQuery, FILE_MAP_ALL_ACCESS, FILE_MAP_READ, MEMORY_BASIC_INFORMATION,
    MEMORY_MAPPED_VIEW_ADDRESS, PAGE_READWRITE,
};
use windows::Win32::System::Threading::{
    CreateMutexA, CreateMutexW, CreateSemaphoreA, OpenMutexW, OpenProcess, OpenSemaphoreW,
    ReleaseMutex, ReleaseSemaphore, WaitForSingleObject, PROCESS_SYNCHRONIZE, SEMAPHORE_ALL_ACCESS,
    SYNCHRONIZATION_ACCESS_RIGHTS,
};

pub fn to_wide_nul(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn to_ansi_nul(s: &str) -> Vec<u8> {
    let mut v: Vec<u8> = s.bytes().filter(|&b| b != 0).collect();
    v.push(0);
    v
}

#[derive(Debug)]
pub struct OwnedHandle(pub HANDLE);

// SAFETY: Kernel handles are safe to move and share between threads.
unsafe impl Send for OwnedHandle {}
unsafe impl Sync for OwnedHandle {}

impl OwnedHandle {
    pub fn from_raw(h: HANDLE) -> Option<Self> {
        if h.is_invalid() || h.0.is_null() {
            None
        } else {
            Some(Self(h))
        }
    }

    pub fn raw(&self) -> HANDLE {
        self.0
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() && !self.0 .0.is_null() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

pub struct MappedView {
    pub _mapping: OwnedHandle,
    pub ptr: *mut u8,
    pub size: usize,
}

// SAFETY: Views are backed by OS pagefile mappings; callers synchronize shared reads/writes.
unsafe impl Send for MappedView {}
unsafe impl Sync for MappedView {}

impl MappedView {
    /// Creates or opens a named wide-string file mapping with read/write access.
    /// Returns `(view, already_existed)`.
    pub fn create_rw_w(name: &str, size: usize) -> Option<(Self, bool)> {
        let name_w = to_wide_nul(name);
        let high = ((size as u64) >> 32) as u32;
        let low = size as u32;
        let h = unsafe {
            CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                None,
                PAGE_READWRITE,
                high,
                low,
                PCWSTR(name_w.as_ptr()),
            )
            .ok()?
        };
        let existed = unsafe { GetLastError() == ERROR_ALREADY_EXISTS };
        let mapping = OwnedHandle::from_raw(h)?;
        let addr = unsafe { MapViewOfFile(mapping.raw(), FILE_MAP_ALL_ACCESS, 0, 0, size) };
        if addr.Value.is_null() {
            return None;
        }
        Some((
            Self {
                _mapping: mapping,
                ptr: addr.Value.cast(),
                size,
            },
            existed,
        ))
    }

    /// Opens an existing named wide-string file mapping (read-only or read/write).
    pub fn open_w(name: &str, writable: bool, size: usize) -> Option<Self> {
        let name_w = to_wide_nul(name);
        let access = if writable {
            FILE_MAP_ALL_ACCESS
        } else {
            FILE_MAP_READ
        };
        let h = unsafe { OpenFileMappingW(access.0, false, PCWSTR(name_w.as_ptr())).ok()? };
        let mapping = OwnedHandle::from_raw(h)?;
        let addr = unsafe { MapViewOfFile(mapping.raw(), access, 0, 0, size) };
        if addr.Value.is_null() {
            return None;
        }
        let actual_size = if size == 0 {
            query_region_size(addr.Value)
        } else {
            size
        };
        Some(Self {
            _mapping: mapping,
            ptr: addr.Value.cast(),
            size: actual_size,
        })
    }

    /// Creates or opens a named ANSI file mapping (exact Spout2 compatibility).
    pub fn create_rw_a(name: &str, size: usize) -> Option<(Self, bool)> {
        let name_a = to_ansi_nul(name);
        let high = ((size as u64) >> 32) as u32;
        let low = size as u32;
        let h = unsafe {
            CreateFileMappingA(
                INVALID_HANDLE_VALUE,
                None,
                PAGE_READWRITE,
                high,
                low,
                PCSTR(name_a.as_ptr()),
            )
            .ok()?
        };
        let existed = unsafe { GetLastError() == ERROR_ALREADY_EXISTS };
        let mapping = OwnedHandle::from_raw(h)?;
        let addr = unsafe { MapViewOfFile(mapping.raw(), FILE_MAP_ALL_ACCESS, 0, 0, size) };
        if addr.Value.is_null() {
            return None;
        }
        Some((
            Self {
                _mapping: mapping,
                ptr: addr.Value.cast(),
                size,
            },
            existed,
        ))
    }

    /// Opens an existing ANSI file mapping, inspecting actual `RegionSize` via `VirtualQuery`
    /// when `size == 0` (handles Spout2 `MaxSenders` variations: 10, 40, 64, 128, etc.).
    pub fn open_a(name: &str, writable: bool, size: usize) -> Option<Self> {
        let name_a = to_ansi_nul(name);
        let access = if writable {
            FILE_MAP_ALL_ACCESS
        } else {
            FILE_MAP_READ
        };
        let h = unsafe { OpenFileMappingA(access.0, false, PCSTR(name_a.as_ptr())).ok()? };
        let mapping = OwnedHandle::from_raw(h)?;
        let addr = unsafe { MapViewOfFile(mapping.raw(), access, 0, 0, size) };
        if addr.Value.is_null() {
            return None;
        }
        let actual_size = if size == 0 {
            query_region_size(addr.Value)
        } else {
            size
        };
        Some(Self {
            _mapping: mapping,
            ptr: addr.Value.cast(),
            size: actual_size,
        })
    }

    pub fn exists_w(name: &str) -> bool {
        let name_w = to_wide_nul(name);
        unsafe {
            OpenFileMappingW(FILE_MAP_READ.0, false, PCWSTR(name_w.as_ptr()))
                .ok()
                .and_then(OwnedHandle::from_raw)
                .is_some()
        }
    }

    pub fn exists_a(name: &str) -> bool {
        let name_a = to_ansi_nul(name);
        unsafe {
            OpenFileMappingA(FILE_MAP_READ.0, false, PCSTR(name_a.as_ptr()))
                .ok()
                .and_then(OwnedHandle::from_raw)
                .is_some()
        }
    }
}

impl Drop for MappedView {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe {
                let _ = UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS {
                    Value: self.ptr.cast(),
                });
            }
            self.ptr = std::ptr::null_mut();
        }
    }
}

fn query_region_size(addr: *const c_void) -> usize {
    let mut mbi = MEMORY_BASIC_INFORMATION::default();
    let got = unsafe {
        VirtualQuery(
            Some(addr),
            &mut mbi,
            std::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
        )
    };
    if got == 0 {
        0
    } else {
        mbi.RegionSize
    }
}

pub struct NamedMutex(OwnedHandle);

impl NamedMutex {
    pub fn create_w(name: &str) -> Option<Self> {
        let name_w = to_wide_nul(name);
        let h = unsafe { CreateMutexW(None, false, PCWSTR(name_w.as_ptr())).ok()? };
        OwnedHandle::from_raw(h).map(Self)
    }

    pub fn open_w(name: &str) -> Option<Self> {
        let name_w = to_wide_nul(name);
        let h = unsafe {
            OpenMutexW(
                SYNCHRONIZATION_ACCESS_RIGHTS(0x0010_0000 | 0x0001),
                false,
                PCWSTR(name_w.as_ptr()),
            )
            .ok()?
        };
        OwnedHandle::from_raw(h).map(Self)
    }

    pub fn create_a(name: &str) -> Option<Self> {
        let name_a = to_ansi_nul(name);
        let h = unsafe { CreateMutexA(None, false, PCSTR(name_a.as_ptr())).ok()? };
        OwnedHandle::from_raw(h).map(Self)
    }

    pub fn open_a(name: &str) -> Option<Self> {
        // Windows stores named kernel objects in UTF-16, so OpenMutexW matches CreateMutexA.
        Self::open_w(name)
    }

    /// Acquires mutex with bounded timeout, recovering cleanly from `WAIT_ABANDONED`
    /// (e.g. if another process crashed while holding it).
    pub fn lock(&self, timeout_ms: u32) -> Option<MutexGuard<'_>> {
        let res = unsafe { WaitForSingleObject(self.0.raw(), timeout_ms) };
        if res == WAIT_OBJECT_0 || res == WAIT_ABANDONED {
            Some(MutexGuard { mutex: self })
        } else {
            None
        }
    }
}

pub struct MutexGuard<'a> {
    mutex: &'a NamedMutex,
}

impl Drop for MutexGuard<'_> {
    fn drop(&mut self) {
        unsafe {
            let _ = ReleaseMutex(self.mutex.0.raw());
        }
    }
}

pub struct NamedSemaphore(OwnedHandle);

impl NamedSemaphore {
    pub fn create_a(name: &str, initial: i32, max: i32) -> Option<Self> {
        let name_a = to_ansi_nul(name);
        let h = unsafe { CreateSemaphoreA(None, initial, max, PCSTR(name_a.as_ptr())).ok()? };
        OwnedHandle::from_raw(h).map(Self)
    }

    pub fn open_a(name: &str) -> Option<Self> {
        // Windows stores named kernel objects in UTF-16, so OpenSemaphoreW matches CreateSemaphoreA.
        let name_w = to_wide_nul(name);
        let h =
            unsafe { OpenSemaphoreW(SEMAPHORE_ALL_ACCESS, false, PCWSTR(name_w.as_ptr())).ok()? };
        OwnedHandle::from_raw(h).map(Self)
    }

    /// Spout2 `SetNewFrame` semaphore increment: wait(0), then release(2) (or release(1) if 0).
    pub fn signal_spout2_frame(&self) {
        let wait = unsafe { WaitForSingleObject(self.0.raw(), 0) };
        let release_count = if wait == WAIT_OBJECT_0 { 2 } else { 1 };
        unsafe {
            let _ = ReleaseSemaphore(self.0.raw(), release_count, None);
        }
    }

    /// Non-destructive Spout2 frame counter peek: acquires 1 token and immediately puts it back
    /// so other concurrent receivers never miss a frame transition.
    pub fn peek_spout2_frame(&self) -> Option<i32> {
        let wait = unsafe { WaitForSingleObject(self.0.raw(), 0) };
        if wait == WAIT_OBJECT_0 {
            let mut prev = 0i32;
            let ok = unsafe { ReleaseSemaphore(self.0.raw(), 1, Some(&mut prev)).is_ok() };
            ok.then_some(prev.saturating_add(1))
        } else {
            None
        }
    }
}

/// Checks if a Windows process ID is still alive.
/// Treats `ERROR_ACCESS_DENIED` as alive so elevated senders aren't falsely reaped.
pub fn is_pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    match unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) } {
        Ok(h) => {
            let Some(owned) = OwnedHandle::from_raw(h) else {
                return false;
            };
            unsafe { WaitForSingleObject(owned.raw(), 0) == WAIT_TIMEOUT }
        }
        Err(err) => err.code() == ERROR_ACCESS_DENIED.to_hresult(),
    }
}

/// Returns a monotonic nanosecond timestamp backed by Windows `QueryPerformanceCounter`
/// (same timebase OBS Studio's `os_gettime_ns()` uses), using `u128` math to avoid overflow.
pub fn qpc_now_ns() -> u64 {
    use std::sync::OnceLock;
    use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
    static QPF: OnceLock<i64> = OnceLock::new();
    let freq = *QPF.get_or_init(|| {
        let mut f = 0i64;
        unsafe {
            let _ = QueryPerformanceFrequency(&mut f);
        }
        f.max(1)
    });
    let mut counter = 0i64;
    unsafe {
        let _ = QueryPerformanceCounter(&mut counter);
    }
    ((counter.max(0) as u128).saturating_mul(1_000_000_000) / (freq as u128)) as u64
}
