//! `Laminar Program Output`: persistent config, main-render-callback Program capture,
//! and JSON state/config helpers consumed by the Plexus Forge Qt6 UI dialog.

use crate::obs_ffi::{GsTexRender, ObsApi, GS_BGRA, GS_ZS_NONE, LOG_INFO, LOG_WARNING};
use laminar_d3d11::LaminarSender;
use laminar_proto::{discover_streams, AlphaMode, BroadcastMode, ColorSpace, StreamInfo};
use serde::{Deserialize, Serialize};
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::Mutex;
use windows::core::Interface;
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11Texture2D};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProgramOutputConfig {
    pub enabled: bool,
    pub auto_start: bool,
    pub sender_name: String,
    pub broadcast_mode: u32,
}

impl Default for ProgramOutputConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            auto_start: false,
            sender_name: "OBS Program".to_string(),
            broadcast_mode: BroadcastMode::Dual as u32,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
struct ProgramStateSnapshot {
    enabled: bool,
    auto_start: bool,
    sender_name: String,
    broadcast_mode: u32,
    is_live: bool,
    width: u32,
    height: u32,
    frame_count: u64,
    streams: Vec<StreamInfo>,
}

struct ProgramRuntime {
    config_path: Option<PathBuf>,
    config: ProgramOutputConfig,
    sender: Option<LaminarSender>,
    active_name: String,
    active_mode: BroadcastMode,
    last_width: u32,
    last_height: u32,
    texrender: *mut GsTexRender,
    render_cb_registered: bool,
}

// SAFETY: `sender` and `texrender` are touched strictly on OBS's graphics thread
// inside `main_render_cb` or during `obs_enter_graphics()`/`obs_leave_graphics()`.
unsafe impl Send for ProgramRuntime {}

static STATE: Mutex<Option<ProgramRuntime>> = Mutex::new(None);

fn load_config(path: &PathBuf) -> ProgramOutputConfig {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_config(path: &PathBuf, cfg: &ProgramOutputConfig) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(cfg) {
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, json).is_ok() && std::fs::rename(&tmp, path).is_err() {
            let _ = std::fs::remove_file(path);
            let _ = std::fs::rename(&tmp, path);
        }
    }
}

pub fn init(config_path: Option<PathBuf>) {
    let cfg = config_path.as_ref().map(load_config).unwrap_or_default();
    if let Ok(mut guard) = STATE.lock() {
        *guard = Some(ProgramRuntime {
            config_path,
            config: cfg,
            sender: None,
            active_name: String::new(),
            active_mode: BroadcastMode::Dual,
            last_width: 0,
            last_height: 0,
            texrender: std::ptr::null_mut(),
            render_cb_registered: false,
        });
    }
}

pub fn on_finished_loading() {
    let should_start = STATE
        .lock()
        .ok()
        .and_then(|g| {
            g.as_ref()
                .map(|rt| rt.config.auto_start || rt.config.enabled)
        })
        .unwrap_or(false);
    if should_start {
        start_program_output();
    }
}

pub fn on_exit() {
    stop_program_output();
}

pub fn shutdown() {
    stop_program_output();
    if let Ok(mut guard) = STATE.lock() {
        *guard = None;
    }
}

pub fn get_state_json() -> String {
    let snap = {
        let guard = STATE.lock().ok();
        let rt = guard.as_ref().and_then(|g| g.as_ref());
        let (cfg, is_live, width, height, frame_count) = match rt {
            Some(r) => (
                r.config.clone(),
                r.render_cb_registered && r.config.enabled && r.sender.is_some(),
                r.last_width,
                r.last_height,
                r.sender
                    .as_ref()
                    .map(LaminarSender::frame_count)
                    .unwrap_or(0),
            ),
            None => (ProgramOutputConfig::default(), false, 0, 0, 0),
        };
        ProgramStateSnapshot {
            enabled: cfg.enabled,
            auto_start: cfg.auto_start,
            sender_name: cfg.sender_name,
            broadcast_mode: cfg.broadcast_mode,
            is_live,
            width,
            height,
            frame_count,
            streams: discover_streams(),
        }
    };
    serde_json::to_string(&snap).unwrap_or_else(|_| "{}".to_string())
}

pub fn apply_config_json(json: &str) -> bool {
    let Ok(mut parsed) = serde_json::from_str::<ProgramOutputConfig>(json) else {
        return false;
    };
    let trimmed = parsed.sender_name.trim();
    parsed.sender_name = if trimmed.is_empty() {
        "OBS Program".to_string()
    } else {
        trimmed.to_string()
    };
    parsed.broadcast_mode = parsed.broadcast_mode.min(2);

    let enabled = parsed.enabled;
    {
        let Ok(mut guard) = STATE.lock() else {
            return false;
        };
        let Some(rt) = guard.as_mut() else {
            return false;
        };
        rt.config = parsed.clone();
        if let Some(ref path) = rt.config_path {
            save_config(path, &parsed);
        }
    }
    if enabled {
        start_program_output();
    } else {
        stop_program_output();
    }
    true
}

fn start_program_output() {
    let Some(api) = ObsApi::get() else { return };
    let Ok(mut guard) = STATE.lock() else { return };
    let Some(rt) = guard.as_mut() else { return };
    if !rt.render_cb_registered {
        unsafe {
            (api.obs_add_main_render_callback)(main_render_cb, std::ptr::null_mut());
        }
        rt.render_cb_registered = true;
        api.log_str(LOG_INFO, "[obs-laminar] Program output enabled");
    }
}

fn stop_program_output() {
    let Some(api) = ObsApi::get() else { return };
    let (was_reg, old_texrender, old_sender) = {
        let Ok(mut guard) = STATE.lock() else { return };
        let Some(rt) = guard.as_mut() else { return };
        let reg = rt.render_cb_registered;
        rt.render_cb_registered = false;
        rt.last_width = 0;
        rt.last_height = 0;
        let tr = rt.texrender;
        rt.texrender = std::ptr::null_mut();
        let snd = rt.sender.take();
        rt.active_name.clear();
        (reg, tr, snd)
    };
    if was_reg {
        unsafe {
            (api.obs_remove_main_render_callback)(main_render_cb, std::ptr::null_mut());
        }
    }
    if !old_texrender.is_null() || old_sender.is_some() {
        unsafe {
            (api.obs_enter_graphics)();
            drop(old_sender);
            if !old_texrender.is_null() {
                (api.gs_texrender_destroy)(old_texrender);
            }
            (api.obs_leave_graphics)();
        }
    }
}

unsafe extern "C" fn main_render_cb(_param: *mut c_void, cx: u32, cy: u32) {
    let Some(api) = ObsApi::get() else { return };
    let Ok(mut guard) = STATE.try_lock() else {
        return;
    };
    let Some(rt) = guard.as_mut() else {
        return;
    };
    if !rt.config.enabled || cx == 0 || cy == 0 {
        return;
    }

    if rt.texrender.is_null() {
        rt.texrender = (api.gs_texrender_create)(GS_BGRA, GS_ZS_NONE);
        if rt.texrender.is_null() {
            return;
        }
    }

    (api.gs_texrender_reset)(rt.texrender);
    if !(api.gs_texrender_begin)(rt.texrender, cx, cy) {
        return;
    }
    let clear = [0.0f32, 0.0, 0.0, 0.0];
    (api.gs_clear)(1, &clear, 0.0, 0);
    (api.obs_render_main_texture)();
    (api.gs_texrender_end)(rt.texrender);

    let tex = (api.gs_texrender_get_texture)(rt.texrender);
    if tex.is_null() {
        return;
    }

    let desired_name = if rt.config.sender_name.trim().is_empty() {
        "OBS Program".to_string()
    } else {
        rt.config.sender_name.trim().to_string()
    };
    let desired_mode = BroadcastMode::from(rt.config.broadcast_mode);
    if rt.sender.is_none() || rt.active_name != desired_name || rt.active_mode != desired_mode {
        rt.sender = None;
        let dev_raw = (api.gs_get_device_obj)();
        if let Some(dev) = ID3D11Device::from_raw_borrowed(&dev_raw) {
            match LaminarSender::with_device(
                dev.clone(),
                &desired_name,
                desired_mode,
                AlphaMode::Premultiplied,
                ColorSpace::Srgb,
            ) {
                Ok(s) => {
                    rt.sender = Some(s);
                    rt.active_name = desired_name;
                    rt.active_mode = desired_mode;
                }
                Err(e) => {
                    api.log_str(
                        LOG_WARNING,
                        &format!("[obs-laminar] program sender failed: {e}"),
                    );
                }
            }
        }
    }

    if let Some(ref mut sender) = rt.sender {
        let tex_raw = (api.gs_texture_get_obj)(tex);
        if let Some(d3d_tex) = ID3D11Texture2D::from_raw_borrowed(&tex_raw) {
            let ts = (api.os_gettime_ns)();
            if sender.submit_texture(d3d_tex, ts).is_ok() {
                rt.last_width = cx;
                rt.last_height = cy;
            }
        }
    }
}
