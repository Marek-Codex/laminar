//! `Laminar Program Output`: persistent config, main-render-callback Program capture,
//! raw OBS audio mix forwarding (Tracks 1–6), and JSON state/config helpers for Qt6 UI.

use crate::obs_ffi::{
    AudioConvertInfo, GsTexRender, ObsApi, ObsAudioData, AUDIO_FORMAT_FLOAT, GS_BGRA, GS_ZS_NONE,
    LOG_INFO, LOG_WARNING, SPEAKERS_UNKNOWN,
};
use laminar_d3d11::{LaminarAudioSender, LaminarSender};
use laminar_proto::{discover_streams, AlphaMode, BroadcastMode, ColorSpace, StreamInfo};
use serde::{Deserialize, Serialize};
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::Mutex;
use windows::core::Interface;
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11Texture2D};

fn default_audio_track() -> u32 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProgramOutputConfig {
    pub enabled: bool,
    pub auto_start: bool,
    pub sender_name: String,
    pub broadcast_mode: u32,
    /// `0` = Disabled (video only), `1..=6` = OBS Audio Track 1..6.
    #[serde(default = "default_audio_track")]
    pub audio_track: u32,
}

impl Default for ProgramOutputConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            auto_start: false,
            sender_name: "OBS Program".to_string(),
            broadcast_mode: BroadcastMode::Dual as u32,
            audio_track: default_audio_track(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
struct ProgramStateSnapshot {
    enabled: bool,
    auto_start: bool,
    sender_name: String,
    broadcast_mode: u32,
    audio_track: u32,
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
    registered_audio_mix: Option<usize>,
}

// SAFETY: `sender` and `texrender` are touched strictly on OBS's graphics thread
// inside `main_render_cb` or during `obs_enter_graphics()`/`obs_leave_graphics()`.
unsafe impl Send for ProgramRuntime {}

static STATE: Mutex<Option<ProgramRuntime>> = Mutex::new(None);
static PROGRAM_AUDIO_TX: Mutex<Option<LaminarAudioSender>> = Mutex::new(None);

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

fn set_program_audio_tx(tx: Option<LaminarAudioSender>) {
    if let Ok(mut g) = PROGRAM_AUDIO_TX.lock() {
        *g = tx;
    }
}

unsafe extern "C" fn program_raw_audio_cb(
    _param: *mut c_void,
    _mix_idx: usize,
    data: *mut ObsAudioData,
) {
    if data.is_null() {
        return;
    }
    let Some(api) = ObsApi::get() else { return };
    let ad = &*data;
    if ad.frames == 0 || ad.data[0].is_null() {
        return;
    }
    let Ok(guard) = PROGRAM_AUDIO_TX.try_lock() else {
        return;
    };
    let Some(ref tx) = *guard else {
        return;
    };
    let (sr, ch) = match (
        api.obs_get_audio,
        api.audio_output_get_sample_rate,
        api.audio_output_get_channels,
    ) {
        (Some(get_a), Some(get_sr), Some(get_ch)) => {
            let a = get_a();
            if a.is_null() {
                (48_000u32, 2usize)
            } else {
                (get_sr(a).max(8_000), get_ch(a).clamp(1, 8))
            }
        }
        _ => (48_000u32, 2usize),
    };
    let total = (ad.frames as usize).saturating_mul(ch);
    let interleaved = std::slice::from_raw_parts(ad.data[0] as *const f32, total);
    let _ = tx.try_submit_audio(interleaved, ch as u32, sr, ad.timestamp);
}

fn sync_program_audio_callback(api: &ObsApi, rt: &mut ProgramRuntime) {
    let want_mix = if rt.config.enabled
        && rt.config.broadcast_mode != BroadcastMode::Spout2Only as u32
        && (1..=6).contains(&rt.config.audio_track)
    {
        Some((rt.config.audio_track - 1) as usize)
    } else {
        None
    };
    if rt.registered_audio_mix == want_mix {
        return;
    }
    if let Some(old_mix) = rt.registered_audio_mix.take() {
        if let Some(rem) = api.obs_remove_raw_audio_callback {
            unsafe {
                rem(old_mix, program_raw_audio_cb, std::ptr::null_mut());
            }
        }
    }
    if let Some(new_mix) = want_mix {
        if let Some(add) = api.obs_add_raw_audio_callback {
            let conv = AudioConvertInfo {
                samples_per_sec: 0,
                format: AUDIO_FORMAT_FLOAT,
                speakers: SPEAKERS_UNKNOWN,
                allow_clipping: true,
            };
            unsafe {
                add(new_mix, &conv, program_raw_audio_cb, std::ptr::null_mut());
            }
            rt.registered_audio_mix = Some(new_mix);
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
            registered_audio_mix: None,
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
        if let Ok(mut guard) = STATE.lock() {
            if let Some(rt) = guard.as_mut() {
                rt.config.enabled = true;
            }
        }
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

pub fn is_enabled() -> bool {
    STATE
        .lock()
        .ok()
        .and_then(|g| g.as_ref().map(|rt| rt.config.enabled))
        .unwrap_or(false)
}

pub fn set_enabled(enabled: bool) -> bool {
    {
        let Ok(mut guard) = STATE.lock() else {
            return false;
        };
        let Some(rt) = guard.as_mut() else {
            return false;
        };
        rt.config.enabled = enabled;
        if let Some(ref path) = rt.config_path {
            save_config(path, &rt.config);
        }
    }
    if enabled {
        start_program_output();
    } else {
        stop_program_output();
    }
    true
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
            audio_track: cfg.audio_track,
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
    parsed.audio_track = parsed.audio_track.min(6);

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
    sync_program_audio_callback(api, rt);
}

fn stop_program_output() {
    let Some(api) = ObsApi::get() else { return };
    set_program_audio_tx(None);
    let (was_reg, old_mix, old_texrender, old_sender) = {
        let Ok(mut guard) = STATE.lock() else { return };
        let Some(rt) = guard.as_mut() else { return };
        let reg = rt.render_cb_registered;
        rt.render_cb_registered = false;
        let mix = rt.registered_audio_mix.take();
        rt.last_width = 0;
        rt.last_height = 0;
        let tr = rt.texrender;
        rt.texrender = std::ptr::null_mut();
        let snd = rt.sender.take();
        rt.active_name.clear();
        (reg, mix, tr, snd)
    };
    if let Some(mix) = old_mix {
        if let Some(rem) = api.obs_remove_raw_audio_callback {
            unsafe {
                rem(mix, program_raw_audio_cb, std::ptr::null_mut());
            }
        }
    }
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
        set_program_audio_tx(None);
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
                    let tx = (desired_mode != BroadcastMode::Spout2Only).then(|| s.audio_sender());
                    rt.sender = Some(s);
                    rt.active_name = desired_name;
                    rt.active_mode = desired_mode;
                    set_program_audio_tx(tx);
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
