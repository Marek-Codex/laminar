//! `Laminar Video Output` OBS 33 effect filter: shares any source or scene zero-copy
//! over Laminar Native v1 and/or Spout2, with optional synced source audio capture.

use crate::obs_ffi::{
    read_cstr, GsEffect, GsTexRender, ObsApi, ObsAudioData, ObsData, ObsProperties, ObsSource,
    ObsSourceInfo, GS_BGRA, GS_ZS_NONE, LOG_WARNING, OBS_COMBO_FORMAT_INT, OBS_COMBO_TYPE_LIST,
    OBS_EFFECT_DEFAULT, OBS_SOURCE_SRGB, OBS_SOURCE_TYPE_FILTER, OBS_SOURCE_VIDEO,
    OBS_TEXT_DEFAULT,
};
use crate::obs_module_text;
use laminar_d3d11::{LaminarAudioSender, LaminarSender};
use laminar_proto::{AlphaMode, BroadcastMode, ColorSpace};
use std::ffi::{c_char, c_void};
use std::sync::{Arc, Mutex};
use windows::core::Interface;
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11Texture2D};

struct FilterAudioCtx {
    tx: Option<LaminarAudioSender>,
    interleave_buf: Vec<f32>,
}

struct LaminarFilter {
    source: *mut ObsSource,
    enabled: bool,
    include_audio: bool,
    sender_name_override: String,
    broadcast_mode: BroadcastMode,
    sender: Option<LaminarSender>,
    active_sender_name: String,
    active_mode: BroadcastMode,
    texrender: *mut GsTexRender,
    audio_ctx: Arc<Mutex<FilterAudioCtx>>,
    attached_audio_parent: *mut ObsSource,
}

unsafe extern "C" fn filter_audio_capture_cb(
    param: *mut c_void,
    _source: *mut ObsSource,
    audio_data: *const ObsAudioData,
    muted: bool,
) {
    if muted || param.is_null() || audio_data.is_null() {
        return;
    }
    let Some(api) = ObsApi::get() else { return };
    let ad = &*audio_data;
    if ad.frames == 0 || ad.data[0].is_null() {
        return;
    }

    let (sample_rate, max_ch) = match (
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

    let mut ch = 0usize;
    for plane in ad.data.iter().take(max_ch) {
        if plane.is_null() {
            break;
        }
        ch += 1;
    }
    if ch == 0 {
        return;
    }

    let ctx_mutex = &*(param as *const Mutex<FilterAudioCtx>);
    let Ok(mut ctx) = ctx_mutex.try_lock() else {
        return;
    };
    let Some(tx) = ctx.tx.clone() else {
        return;
    };

    let frames = ad.frames as usize;
    ctx.interleave_buf.resize(frames * ch, 0.0);
    for c in 0..ch {
        let src_plane = std::slice::from_raw_parts(ad.data[c] as *const f32, frames);
        for (f, &sample) in src_plane.iter().enumerate() {
            ctx.interleave_buf[f * ch + c] = sample;
        }
    }
    let _ = tx.try_submit_audio(&ctx.interleave_buf, ch as u32, sample_rate, ad.timestamp);
}

impl LaminarFilter {
    fn new(source: *mut ObsSource) -> Self {
        Self {
            source,
            enabled: true,
            include_audio: true,
            sender_name_override: String::new(),
            broadcast_mode: BroadcastMode::Dual,
            sender: None,
            active_sender_name: String::new(),
            active_mode: BroadcastMode::Dual,
            texrender: std::ptr::null_mut(),
            audio_ctx: Arc::new(Mutex::new(FilterAudioCtx {
                tx: None,
                interleave_buf: Vec::with_capacity(1024 * 8),
            })),
            attached_audio_parent: std::ptr::null_mut(),
        }
    }

    unsafe fn effective_name(&self, api: &ObsApi) -> String {
        if !self.sender_name_override.trim().is_empty() {
            return self.sender_name_override.trim().to_string();
        }
        let parent = (api.obs_filter_get_parent)(self.source);
        if !parent.is_null() {
            let pname = read_cstr((api.obs_source_get_name)(parent));
            if !pname.is_empty() {
                return format!("{pname} (OBS)");
            }
        }
        "OBS Source Output".to_string()
    }

    fn set_audio_tx(&self, tx: Option<LaminarAudioSender>) {
        if let Ok(mut ctx) = self.audio_ctx.lock() {
            ctx.tx = tx;
        }
    }

    unsafe fn detach_audio(&mut self, api: &ObsApi) {
        self.set_audio_tx(None);
        if !self.attached_audio_parent.is_null() {
            if let Some(rem) = api.obs_source_remove_audio_capture_callback {
                rem(
                    self.attached_audio_parent,
                    filter_audio_capture_cb,
                    Arc::as_ptr(&self.audio_ctx) as *mut c_void,
                );
            }
            if let Some(rel) = api.obs_source_release {
                rel(self.attached_audio_parent);
            }
            self.attached_audio_parent = std::ptr::null_mut();
        }
    }

    unsafe fn sync_audio_attachment(&mut self, api: &ObsApi, parent: *mut ObsSource) {
        let want_audio = self.enabled
            && self.include_audio
            && self.broadcast_mode != BroadcastMode::Spout2Only
            && self.sender.is_some()
            && !parent.is_null();
        if !want_audio {
            self.detach_audio(api);
            return;
        }
        if self.attached_audio_parent != parent {
            self.detach_audio(api);
            if let (Some(add), Some(get_ref)) = (
                api.obs_source_add_audio_capture_callback,
                api.obs_source_get_ref,
            ) {
                let held = get_ref(parent);
                if !held.is_null() {
                    add(
                        held,
                        filter_audio_capture_cb,
                        Arc::as_ptr(&self.audio_ctx) as *mut c_void,
                    );
                    self.attached_audio_parent = held;
                }
            }
        }
        let tx = self.sender.as_ref().map(LaminarSender::audio_sender);
        self.set_audio_tx(tx);
    }

    unsafe fn teardown_graphics(&mut self, api: &ObsApi) {
        self.detach_audio(api);
        self.sender = None;
        self.active_sender_name.clear();
        if !self.texrender.is_null() {
            (api.gs_texrender_destroy)(self.texrender);
            self.texrender = std::ptr::null_mut();
        }
    }
}

unsafe extern "C" fn filter_name(_: *mut c_void) -> *const c_char {
    obs_module_text(c"LaminarFilter".as_ptr())
}

unsafe extern "C" fn filter_defaults(settings: *mut ObsData) {
    let Some(api) = ObsApi::get() else { return };
    (api.obs_data_set_default_bool)(settings, c"enabled_send".as_ptr(), true);
    (api.obs_data_set_default_bool)(settings, c"include_audio".as_ptr(), true);
    (api.obs_data_set_default_string)(settings, c"sender_name".as_ptr(), c"".as_ptr());
    (api.obs_data_set_default_int)(
        settings,
        c"broadcast_mode".as_ptr(),
        BroadcastMode::Dual as i64,
    );
}

unsafe extern "C" fn filter_create(settings: *mut ObsData, source: *mut ObsSource) -> *mut c_void {
    let ptr = Box::into_raw(Box::new(LaminarFilter::new(source)));
    filter_update(ptr.cast(), settings);
    ptr.cast()
}

unsafe extern "C" fn filter_destroy(data: *mut c_void) {
    if data.is_null() {
        return;
    }
    let mut filter = Box::from_raw(data.cast::<LaminarFilter>());
    if let Some(api) = ObsApi::get() {
        (api.obs_enter_graphics)();
        filter.teardown_graphics(api);
        (api.obs_leave_graphics)();
    }
}

unsafe extern "C" fn filter_remove(data: *mut c_void, _source: *mut ObsSource) {
    let Some(api) = ObsApi::get() else { return };
    if data.is_null() {
        return;
    }
    let filter = &mut *data.cast::<LaminarFilter>();
    (api.obs_enter_graphics)();
    filter.teardown_graphics(api);
    (api.obs_leave_graphics)();
}

unsafe extern "C" fn filter_update(data: *mut c_void, settings: *mut ObsData) {
    let Some(api) = ObsApi::get() else { return };
    if data.is_null() || settings.is_null() {
        return;
    }
    let filter = &mut *data.cast::<LaminarFilter>();
    filter.enabled = (api.obs_data_get_bool)(settings, c"enabled_send".as_ptr());
    filter.include_audio = (api.obs_data_get_bool)(settings, c"include_audio".as_ptr());
    filter.sender_name_override =
        read_cstr((api.obs_data_get_string)(settings, c"sender_name".as_ptr()));
    let mode_raw = (api.obs_data_get_int)(settings, c"broadcast_mode".as_ptr()) as u32;
    filter.broadcast_mode = BroadcastMode::from(mode_raw);
    if !filter.enabled {
        filter.detach_audio(api);
        filter.sender = None;
        filter.active_sender_name.clear();
    } else if !filter.include_audio || filter.broadcast_mode == BroadcastMode::Spout2Only {
        filter.detach_audio(api);
    }
}

unsafe extern "C" fn filter_render(data: *mut c_void, _effect: *mut GsEffect) {
    let Some(api) = ObsApi::get() else { return };
    if data.is_null() {
        return;
    }
    let filter = &mut *data.cast::<LaminarFilter>();
    let target = (api.obs_filter_get_target)(filter.source);
    if target.is_null() {
        return;
    }

    if !filter.enabled {
        (api.obs_source_video_render)(target);
        return;
    }

    let parent = (api.obs_filter_get_parent)(filter.source);
    let mut ovi = std::mem::zeroed();
    if !(api.obs_get_video_info)(&mut ovi) {
        (api.obs_source_video_render)(target);
        return;
    }
    let (cx, cy) = get_source_dim(api, target, parent, ovi.base_width, ovi.base_height);
    if cx == 0 || cy == 0 {
        (api.obs_source_video_render)(target);
        return;
    }

    if filter.texrender.is_null() {
        filter.texrender = (api.gs_texrender_create)(GS_BGRA, GS_ZS_NONE);
        if filter.texrender.is_null() {
            (api.obs_source_video_render)(target);
            return;
        }
    }

    (api.gs_texrender_reset)(filter.texrender);
    if !(api.gs_texrender_begin)(filter.texrender, cx, cy) {
        (api.obs_source_video_render)(target);
        return;
    }
    let clear_col = [0.0f32, 0.0, 0.0, 0.0];
    (api.gs_clear)(1, &clear_col, 0.0, 0);
    (api.gs_blend_state_push)();
    (api.gs_reset_blend_state)();
    (api.obs_source_video_render)(target);
    (api.gs_blend_state_pop)();
    (api.gs_texrender_end)(filter.texrender);

    let tex = (api.gs_texrender_get_texture)(filter.texrender);
    if tex.is_null() {
        return;
    }

    let desired_name = filter.effective_name(api);
    let need_sender = filter.sender.is_none()
        || filter.active_sender_name != desired_name
        || filter.active_mode != filter.broadcast_mode;
    if need_sender {
        filter.set_audio_tx(None);
        filter.sender = None;
        let dev_raw = (api.gs_get_device_obj)();
        if let Some(dev) = ID3D11Device::from_raw_borrowed(&dev_raw) {
            match LaminarSender::with_device(
                dev.clone(),
                &desired_name,
                filter.broadcast_mode,
                AlphaMode::Premultiplied,
                ColorSpace::Srgb,
            ) {
                Ok(s) => {
                    filter.sender = Some(s);
                    filter.active_sender_name = desired_name;
                    filter.active_mode = filter.broadcast_mode;
                }
                Err(e) => {
                    api.log_str(
                        LOG_WARNING,
                        &format!("[obs-laminar] filter sender failed: {e}"),
                    );
                }
            }
        }
    }

    if let Some(ref mut sender) = filter.sender {
        let tex_raw = (api.gs_texture_get_obj)(tex);
        if let Some(d3d_tex) = ID3D11Texture2D::from_raw_borrowed(&tex_raw) {
            let ts = (api.os_gettime_ns)();
            let _ = sender.submit_texture(d3d_tex, ts);
        }
    }
    filter.sync_audio_attachment(api, parent);

    let effect = (api.obs_get_base_effect)(OBS_EFFECT_DEFAULT);
    if !effect.is_null() {
        let img = (api.gs_effect_get_param_by_name)(effect, c"image".as_ptr());
        if !img.is_null() {
            (api.gs_effect_set_texture)(img, tex);
            while (api.gs_effect_loop)(effect, c"Draw".as_ptr()) {
                (api.gs_draw_sprite)(tex, 0, cx, cy);
            }
        }
    }
}

unsafe fn get_source_dim(
    api: &ObsApi,
    target: *mut ObsSource,
    parent: *mut ObsSource,
    fallback_w: u32,
    fallback_h: u32,
) -> (u32, u32) {
    let (Some(get_w), Some(get_h)) = (
        api.obs_source_get_base_width,
        api.obs_source_get_base_height,
    ) else {
        return (fallback_w, fallback_h);
    };
    let mut w = get_w(target);
    let mut h = get_h(target);
    if (w == 0 || h == 0) && !parent.is_null() {
        w = get_w(parent);
        h = get_h(parent);
    }
    if w == 0 || h == 0 {
        (fallback_w, fallback_h)
    } else {
        (w, h)
    }
}

unsafe extern "C" fn filter_properties(_data: *mut c_void) -> *mut ObsProperties {
    let Some(api) = ObsApi::get() else {
        return std::ptr::null_mut();
    };
    let props = (api.obs_properties_create)();
    (api.obs_properties_add_bool)(
        props,
        c"enabled_send".as_ptr(),
        obs_module_text(c"EnableOutput".as_ptr()),
    );
    (api.obs_properties_add_text)(
        props,
        c"sender_name".as_ptr(),
        obs_module_text(c"FilterSenderName".as_ptr()),
        OBS_TEXT_DEFAULT,
    );
    let mode = (api.obs_properties_add_list)(
        props,
        c"broadcast_mode".as_ptr(),
        obs_module_text(c"BroadcastMode".as_ptr()),
        OBS_COMBO_TYPE_LIST,
        OBS_COMBO_FORMAT_INT,
    );
    (api.obs_property_list_add_int)(
        mode,
        obs_module_text(c"BroadcastDual".as_ptr()),
        BroadcastMode::Dual as i64,
    );
    (api.obs_property_list_add_int)(
        mode,
        obs_module_text(c"BroadcastLaminarOnly".as_ptr()),
        BroadcastMode::LaminarOnly as i64,
    );
    (api.obs_property_list_add_int)(
        mode,
        obs_module_text(c"BroadcastSpout2Only".as_ptr()),
        BroadcastMode::Spout2Only as i64,
    );
    (api.obs_properties_add_bool)(
        props,
        c"include_audio".as_ptr(),
        obs_module_text(c"IncludeAudio".as_ptr()),
    );
    props
}

pub fn build_filter_info() -> ObsSourceInfo {
    ObsSourceInfo {
        id: c"obs_laminar_filter".as_ptr(),
        type_: OBS_SOURCE_TYPE_FILTER,
        output_flags: OBS_SOURCE_VIDEO | OBS_SOURCE_SRGB,
        get_name: Some(filter_name),
        create: Some(filter_create),
        destroy: Some(filter_destroy),
        filter_remove: Some(filter_remove),
        get_defaults: Some(filter_defaults),
        get_properties: Some(filter_properties),
        update: Some(filter_update),
        video_render: Some(filter_render),
        ..Default::default()
    }
}
