//! Rust core staticlib for the native OBS Studio 33+ Laminar plugin (`Laminar Capture` source,
//! `Laminar Video Output` effect filter, and Program Output capture backend).
//! Linked into `obs-laminar.dll` alongside the Plexus Forge Signature Qt6 frontend (`ui/`).

mod filter;
mod obs_ffi;
mod program_out;
mod source;

use obs_ffi::{read_cstr, ObsApi, ObsSourceInfo, LOG_INFO};
use std::ffi::{c_char, c_void, CStr, CString};
use std::path::PathBuf;
use std::sync::atomic::{AtomicPtr, Ordering};

pub type ObsModuleTextFn = unsafe extern "C" fn(lookup_val: *const c_char) -> *const c_char;

static OBS_TEXT_FN: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());

fn fallback_locale_str(key: &str) -> Option<*const c_char> {
    match key {
        "LaminarCapture" => Some(c"Laminar Capture".as_ptr()),
        "LaminarFilter" => Some(c"Laminar Video Output".as_ptr()),
        "LaminarProgramOutput" => Some(c"Laminar Program Output...".as_ptr()),
        "Description" => Some(
            c"Zero-copy GPU video and synced audio transport for OBS Studio 33+ with native Spout2 compatibility (Plexus Forge)."
                .as_ptr(),
        ),
        "UseFirstAvailable" => Some(c"Use first available sender".as_ptr()),
        "FollowActiveSpout2" => Some(c"Follow active Spout2 sender".as_ptr()),
        "SenderName" => Some(c"Sender".as_ptr()),
        "RefreshSenders" => Some(c"Refresh Sender List".as_ptr()),
        "AlphaMode" => Some(c"Composite Mode".as_ptr()),
        "AlphaAuto" => Some(c"Auto (Default)".as_ptr()),
        "AlphaPremultiplied" => Some(c"Premultiplied Alpha".as_ptr()),
        "AlphaStraight" => Some(c"Straight Alpha".as_ptr()),
        "AlphaOpaque" => Some(c"Opaque (Ignore Alpha)".as_ptr()),
        "ShowAdvanced" => Some(c"Show Advanced Options".as_ptr()),
        "ColorSpace" => Some(c"Color Space".as_ptr()),
        "CsAuto" => Some(c"Auto (Recommended)".as_ptr()),
        "CsSrgb" => Some(c"sRGB (SDR)".as_ptr()),
        "CsSrgb16F" => Some(c"sRGB 16-bit Linear".as_ptr()),
        "CsHdrScRgb" => Some(c"Rec. 709 / scRGB (HDR Linear)".as_ptr()),
        "DisconnectBehavior" => Some(c"When Sender Disconnects".as_ptr()),
        "DisconnectClear" => Some(c"Clear to Transparent".as_ptr()),
        "DisconnectFreeze" => Some(c"Freeze Last Frame".as_ptr()),
        "EnableAudio" => Some(c"Receive Synced Audio (Laminar Native)".as_ptr()),
        "BackupSender" => Some(c"Backup Sender (Auto-Failover)".as_ptr()),
        "BackupNone" => Some(c"None (Disabled)".as_ptr()),
        "EnableOutput" => Some(c"Enable Output".as_ptr()),
        "IncludeAudio" => Some(c"Include Source Audio (Laminar Native)".as_ptr()),
        "FilterSenderName" => Some(c"Sender Name".as_ptr()),
        "BroadcastMode" => Some(c"Protocol".as_ptr()),
        "BroadcastDual" => Some(c"Laminar + Spout2 (Dual — Recommended)".as_ptr()),
        "BroadcastLaminarOnly" => Some(c"Laminar Native Only".as_ptr()),
        "BroadcastSpout2Only" => Some(c"Spout2 Legacy Only".as_ptr()),
        "HotkeyStartProgram" => Some(c"Start Laminar Program Output".as_ptr()),
        "HotkeyStopProgram" => Some(c"Stop Laminar Program Output".as_ptr()),
        _ => None,
    }
}

/// # Safety
/// `lookup_val` must be a valid NUL-terminated UTF-8 C string.
pub unsafe fn obs_module_text(lookup_val: *const c_char) -> *const c_char {
    let raw_fn = OBS_TEXT_FN.load(Ordering::Acquire);
    if !raw_fn.is_null() && !lookup_val.is_null() {
        let text_fn: ObsModuleTextFn = std::mem::transmute(raw_fn);
        let translated = text_fn(lookup_val);
        if !translated.is_null() {
            return translated;
        }
    }
    if !lookup_val.is_null() {
        if let Ok(key) = CStr::from_ptr(lookup_val).to_str() {
            if let Some(fb) = fallback_locale_str(key) {
                return fb;
            }
        }
    }
    lookup_val
}

/// Initializes the Rust graphics/IPC backend and registers the OBS source + filter.
///
/// # Safety
/// Must be called from `obs_module_load()` inside OBS Studio with valid pointers (or null config path / text fn).
#[no_mangle]
pub unsafe extern "C" fn obs_laminar_rust_init(
    _obs_module: *mut c_void,
    config_path_utf8: *const c_char,
    text_fn: Option<ObsModuleTextFn>,
) -> bool {
    let fn_ptr = match text_fn {
        Some(f) => f as *const () as *mut c_void,
        None => std::ptr::null_mut(),
    };
    OBS_TEXT_FN.store(fn_ptr, Ordering::Release);
    let api = match ObsApi::init() {
        Ok(api) => api,
        Err(_) => return false,
    };
    let size = std::mem::size_of::<ObsSourceInfo>();
    let src_info = source::build_source_info();
    let flt_info = filter::build_filter_info();
    (api.obs_register_source_s)(&src_info, size);
    (api.obs_register_source_s)(&flt_info, size);

    let cfg_path = if !config_path_utf8.is_null() {
        let s = read_cstr(config_path_utf8);
        (!s.is_empty()).then(|| PathBuf::from(s))
    } else {
        None
    };
    program_out::init(cfg_path);
    api.log_str(
        LOG_INFO,
        "[obs-laminar] Loaded Laminar v1.1.0 (Laminar Capture, Laminar Video Output, Tools -> Laminar Program Output)",
    );
    true
}

#[no_mangle]
pub extern "C" fn obs_laminar_rust_on_finished_loading() {
    program_out::on_finished_loading();
}

#[no_mangle]
pub extern "C" fn obs_laminar_rust_on_exit() {
    program_out::on_exit();
}

#[no_mangle]
pub extern "C" fn obs_laminar_rust_shutdown() {
    program_out::shutdown();
}

#[no_mangle]
pub extern "C" fn obs_laminar_program_is_enabled() -> bool {
    program_out::is_enabled()
}

#[no_mangle]
pub extern "C" fn obs_laminar_program_set_enabled(enabled: bool) -> bool {
    program_out::set_enabled(enabled)
}

#[no_mangle]
pub extern "C" fn obs_laminar_program_get_state_json() -> *mut c_char {
    let json = program_out::get_state_json();
    CString::new(json)
        .unwrap_or_else(|_| CString::new("{}").expect("valid json"))
        .into_raw()
}

/// # Safety
/// `json_utf8` must be a valid NUL-terminated UTF-8 C string.
#[no_mangle]
pub unsafe extern "C" fn obs_laminar_program_apply_config_json(json_utf8: *const c_char) -> bool {
    if json_utf8.is_null() {
        return false;
    }
    let json = read_cstr(json_utf8);
    program_out::apply_config_json(&json)
}

#[no_mangle]
pub extern "C" fn obs_laminar_clean_orphans() -> u32 {
    let (lam, spout) = laminar_proto::clean_all_orphans();
    lam.saturating_add(spout) as u32
}

/// # Safety
/// `ptr` must be null or a pointer returned by `obs_laminar_program_get_state_json`.
#[no_mangle]
pub unsafe extern "C" fn obs_laminar_free_string(ptr: *mut c_char) {
    if !ptr.is_null() {
        let _ = CString::from_raw(ptr);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use obs_ffi::{
        OBS_SOURCE_AUDIO, OBS_SOURCE_CUSTOM_DRAW, OBS_SOURCE_SRGB, OBS_SOURCE_TYPE_FILTER,
        OBS_SOURCE_TYPE_INPUT, OBS_SOURCE_VIDEO,
    };

    #[test]
    fn source_and_filter_invariants() {
        let src = source::build_source_info();
        assert_eq!(src.type_, OBS_SOURCE_TYPE_INPUT);
        assert_eq!(
            src.output_flags,
            OBS_SOURCE_VIDEO | OBS_SOURCE_CUSTOM_DRAW | OBS_SOURCE_SRGB | OBS_SOURCE_AUDIO
        );
        assert!(src.video_render.is_some());
        assert!(src.video_tick.is_some());
        assert!(src.video_get_color_space.is_some());

        let flt = filter::build_filter_info();
        assert_eq!(flt.type_, OBS_SOURCE_TYPE_FILTER);
        assert_eq!(flt.output_flags, OBS_SOURCE_VIDEO | OBS_SOURCE_SRGB);
        assert!(flt.video_render.is_some());
        assert!(flt.filter_remove.is_some());

        unsafe {
            assert_eq!(
                CStr::from_ptr(src.id).to_str().unwrap(),
                "obs_laminar_source"
            );
            assert_eq!(
                CStr::from_ptr(flt.id).to_str().unwrap(),
                "obs_laminar_filter"
            );
            assert_eq!(
                CStr::from_ptr(obs_module_text(c"LaminarCapture".as_ptr()))
                    .to_str()
                    .unwrap(),
                "Laminar Capture"
            );
            assert_eq!(
                CStr::from_ptr(obs_module_text(c"LaminarFilter".as_ptr()))
                    .to_str()
                    .unwrap(),
                "Laminar Video Output"
            );
        }
    }
}
