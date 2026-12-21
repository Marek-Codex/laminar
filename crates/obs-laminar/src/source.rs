//! `Laminar Capture` OBS 33 input source: receives Laminar Native v1 (zero-copy NT handle +
//! fence + metadata + synced audio) AND legacy Spout2 senders seamlessly.

use crate::obs_ffi::{
    channels_to_obs_speakers, dxgi_to_gs_format, read_cstr, GsTexture, ObsApi, ObsData,
    ObsProperties, ObsProperty, ObsSource, ObsSourceAudio, ObsSourceInfo, AUDIO_FORMAT_FLOAT,
    GS_CS_709_SCRGB, GS_CS_SRGB, GS_CS_SRGB_16F, LOG_WARNING, OBS_COMBO_FORMAT_INT,
    OBS_COMBO_FORMAT_STRING, OBS_COMBO_TYPE_LIST, OBS_EFFECT_DEFAULT, OBS_EFFECT_OPAQUE,
    OBS_EFFECT_PREMULTIPLIED_ALPHA, OBS_SOURCE_AUDIO, OBS_SOURCE_CUSTOM_DRAW, OBS_SOURCE_SRGB,
    OBS_SOURCE_TYPE_INPUT, OBS_SOURCE_VIDEO,
};
use crate::obs_module_text;
use laminar_d3d11::{LaminarReceiver, PollStatus, SenderSelector};
use laminar_proto::{discover_streams, AlphaMode, ColorSpace, ProtocolKind};
use std::ffi::{c_char, c_void, CString};
use windows::core::Interface;
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11Texture2D};

const SENDER_ACTIVE_SPOUT2: &str = "__laminar_active_spout2__";
const PRIMARY_PROBE_INTERVAL: u32 = 30;

const ALPHA_AUTO: i64 = 0;
const ALPHA_PREMULT: i64 = 1;
const ALPHA_STRAIGHT: i64 = 2;
const ALPHA_OPAQUE: i64 = 3;

const CS_AUTO: i64 = 0;
const CS_SRGB: i64 = 1;
const CS_SRGB_16F: i64 = 2;
const CS_HDR_SCRGB: i64 = 3;

const DISCONNECT_CLEAR: i64 = 0;
const DISCONNECT_FREEZE: i64 = 1;

struct LaminarSource {
    source: *mut ObsSource,
    sender_name: String,
    backup_sender: String,
    using_backup: bool,
    primary_probe_counter: u32,
    alpha_override: i64,
    show_advanced: bool,
    cs_override: i64,
    disconnect_behavior: i64,
    enable_audio: bool,

    receiver: Option<LaminarReceiver>,
    gs_tex: *mut GsTexture,
    tex_width: u32,
    tex_height: u32,
    tex_gs_fmt: i32,
    detected_alpha: AlphaMode,
    detected_cs: ColorSpace,
    has_frame: bool,
    audio_scratch: Vec<f32>,
}

impl LaminarSource {
    fn new(source: *mut ObsSource) -> Self {
        Self {
            source,
            sender_name: String::new(),
            backup_sender: String::new(),
            using_backup: false,
            primary_probe_counter: 0,
            alpha_override: ALPHA_AUTO,
            show_advanced: false,
            cs_override: CS_AUTO,
            disconnect_behavior: DISCONNECT_CLEAR,
            enable_audio: true,
            receiver: None,
            gs_tex: std::ptr::null_mut(),
            tex_width: 0,
            tex_height: 0,
            tex_gs_fmt: 0,
            detected_alpha: AlphaMode::Premultiplied,
            detected_cs: ColorSpace::Srgb,
            has_frame: false,
            audio_scratch: Vec::with_capacity(4096 * 2),
        }
    }

    fn selector(&self) -> SenderSelector {
        if self.sender_name.is_empty() {
            SenderSelector::FirstAvailable
        } else if self.sender_name == SENDER_ACTIVE_SPOUT2 {
            SenderSelector::ActiveSpout2
        } else {
            SenderSelector::Pinned(self.sender_name.clone())
        }
    }

    fn resolved_alpha(&self) -> AlphaMode {
        match self.alpha_override {
            ALPHA_PREMULT => AlphaMode::Premultiplied,
            ALPHA_STRAIGHT => AlphaMode::Straight,
            ALPHA_OPAQUE => AlphaMode::Opaque,
            _ => self.detected_alpha,
        }
    }

    fn resolved_gs_color_space(&self) -> i32 {
        match self.cs_override {
            CS_SRGB => GS_CS_SRGB,
            CS_SRGB_16F => GS_CS_SRGB_16F,
            CS_HDR_SCRGB => GS_CS_709_SCRGB,
            _ => match self.detected_cs {
                ColorSpace::HdrScRgb | ColorSpace::Hdr10Pq => GS_CS_709_SCRGB,
                ColorSpace::LinearSrgb => GS_CS_SRGB_16F,
                ColorSpace::Srgb => GS_CS_SRGB,
            },
        }
    }

    unsafe fn ensure_receiver(&mut self, api: &ObsApi) -> bool {
        if self.receiver.is_some() {
            return true;
        }
        let dev_raw = (api.gs_get_device_obj)();
        let Some(dev) = ID3D11Device::from_raw_borrowed(&dev_raw) else {
            return false;
        };
        match LaminarReceiver::with_device(dev.clone()) {
            Ok(r) => {
                self.receiver = Some(r);
                true
            }
            Err(e) => {
                api.log_str(
                    LOG_WARNING,
                    &format!("[obs-laminar] receiver init failed: {e}"),
                );
                false
            }
        }
    }

    unsafe fn ensure_gs_texture(&mut self, api: &ObsApi, w: u32, h: u32, dxgi_fmt: u32) -> bool {
        let gs_fmt = dxgi_to_gs_format(dxgi_fmt);
        if !self.gs_tex.is_null()
            && self.tex_width == w
            && self.tex_height == h
            && self.tex_gs_fmt == gs_fmt
        {
            return true;
        }
        if !self.gs_tex.is_null() {
            (api.gs_texture_destroy)(self.gs_tex);
            self.gs_tex = std::ptr::null_mut();
        }
        let tex = (api.gs_texture_create)(w, h, gs_fmt, 1, std::ptr::null(), 0);
        if tex.is_null() {
            return false;
        }
        self.gs_tex = tex;
        self.tex_width = w;
        self.tex_height = h;
        self.tex_gs_fmt = gs_fmt;
        true
    }
}

unsafe extern "C" fn source_name(_: *mut c_void) -> *const c_char {
    obs_module_text(c"LaminarCapture".as_ptr())
}

unsafe extern "C" fn source_defaults(settings: *mut ObsData) {
    let Some(api) = ObsApi::get() else { return };
    (api.obs_data_set_default_string)(settings, c"sender_name".as_ptr(), c"".as_ptr());
    (api.obs_data_set_default_string)(settings, c"backup_sender".as_ptr(), c"".as_ptr());
    (api.obs_data_set_default_int)(settings, c"alpha_mode".as_ptr(), ALPHA_AUTO);
    (api.obs_data_set_default_bool)(settings, c"show_advanced".as_ptr(), false);
    (api.obs_data_set_default_int)(settings, c"color_space".as_ptr(), CS_AUTO);
    (api.obs_data_set_default_int)(settings, c"disconnect_behavior".as_ptr(), DISCONNECT_CLEAR);
    (api.obs_data_set_default_bool)(settings, c"enable_audio".as_ptr(), true);
}

unsafe extern "C" fn source_create(settings: *mut ObsData, source: *mut ObsSource) -> *mut c_void {
    let ptr = Box::into_raw(Box::new(LaminarSource::new(source)));
    source_update(ptr.cast(), settings);
    ptr.cast()
}

unsafe extern "C" fn source_destroy(data: *mut c_void) {
    if data.is_null() {
        return;
    }
    let mut src = Box::from_raw(data.cast::<LaminarSource>());
    if let Some(api) = ObsApi::get() {
        (api.obs_enter_graphics)();
        if !src.gs_tex.is_null() {
            (api.gs_texture_destroy)(src.gs_tex);
            src.gs_tex = std::ptr::null_mut();
        }
        src.receiver = None;
        (api.obs_leave_graphics)();
    }
}

unsafe extern "C" fn source_update(data: *mut c_void, settings: *mut ObsData) {
    let Some(api) = ObsApi::get() else { return };
    if data.is_null() || settings.is_null() {
        return;
    }
    let src = &mut *data.cast::<LaminarSource>();
    let new_name = read_cstr((api.obs_data_get_string)(settings, c"sender_name".as_ptr()));
    if new_name != src.sender_name {
        src.sender_name = new_name;
        src.using_backup = false;
        src.primary_probe_counter = 0;
        src.has_frame = false;
        if let Some(ref mut recv) = src.receiver {
            recv.disconnect();
        }
    }
    let new_backup = read_cstr((api.obs_data_get_string)(
        settings,
        c"backup_sender".as_ptr(),
    ));
    if new_backup != src.backup_sender {
        src.backup_sender = new_backup;
        if src.using_backup {
            src.using_backup = false;
            src.primary_probe_counter = 0;
            if let Some(ref mut recv) = src.receiver {
                recv.disconnect();
            }
        }
    }
    src.alpha_override = (api.obs_data_get_int)(settings, c"alpha_mode".as_ptr());
    src.show_advanced = (api.obs_data_get_bool)(settings, c"show_advanced".as_ptr());
    src.cs_override = (api.obs_data_get_int)(settings, c"color_space".as_ptr());
    src.disconnect_behavior = (api.obs_data_get_int)(settings, c"disconnect_behavior".as_ptr());
    src.enable_audio = (api.obs_data_get_bool)(settings, c"enable_audio".as_ptr());
}

unsafe extern "C" fn source_width(data: *mut c_void) -> u32 {
    data.cast::<LaminarSource>()
        .as_ref()
        .filter(|s| s.has_frame)
        .map(|s| s.tex_width)
        .unwrap_or(0)
}

unsafe extern "C" fn source_height(data: *mut c_void) -> u32 {
    data.cast::<LaminarSource>()
        .as_ref()
        .filter(|s| s.has_frame)
        .map(|s| s.tex_height)
        .unwrap_or(0)
}

unsafe extern "C" fn source_get_color_space(
    data: *mut c_void,
    _count: usize,
    _preferred: *const i32,
) -> i32 {
    data.cast::<LaminarSource>()
        .as_ref()
        .map(LaminarSource::resolved_gs_color_space)
        .unwrap_or(GS_CS_SRGB)
}

unsafe extern "C" fn source_tick(data: *mut c_void, _seconds: f32) {
    let Some(api) = ObsApi::get() else { return };
    if data.is_null() {
        return;
    }
    let src = &mut *data.cast::<LaminarSource>();
    if !src.enable_audio || src.source.is_null() {
        return;
    }
    let Some(ref mut recv) = src.receiver else {
        return;
    };
    if let Some(meta) = recv.poll_audio(&mut src.audio_scratch, 4096) {
        if let Some(speakers) = channels_to_obs_speakers(meta.channels) {
            let mut audio = ObsSourceAudio {
                data: [std::ptr::null(); 8],
                frames: meta.frames as u32,
                speakers,
                format: AUDIO_FORMAT_FLOAT,
                samples_per_sec: meta.sample_rate,
                timestamp: {
                    let obs_now = (api.os_gettime_ns)();
                    if meta.timestamp_ns > 0 && obs_now.abs_diff(meta.timestamp_ns) <= 2_000_000_000
                    {
                        meta.timestamp_ns
                    } else {
                        obs_now
                    }
                },
            };
            audio.data[0] = src.audio_scratch.as_ptr().cast();
            (api.obs_source_output_audio)(src.source, &audio);
        }
    }
}

unsafe extern "C" fn source_render(data: *mut c_void, _effect: *mut crate::obs_ffi::GsEffect) {
    let Some(api) = ObsApi::get() else { return };
    if data.is_null() {
        return;
    }
    let src = &mut *data.cast::<LaminarSource>();
    if !src.ensure_receiver(api) {
        return;
    }

    let primary = src.selector();
    let can_failover = !src.backup_sender.is_empty() && src.backup_sender != src.sender_name;
    let mut poll = if src.using_backup && can_failover {
        src.primary_probe_counter = src.primary_probe_counter.wrapping_add(1);
        let mut switched_back = false;
        if src.primary_probe_counter >= PRIMARY_PROBE_INTERVAL {
            src.primary_probe_counter = 0;
            let streams = discover_streams();
            let primary_online = match &primary {
                SenderSelector::Pinned(n) => streams.iter().any(|s| s.name == *n),
                SenderSelector::ActiveSpout2 => !streams.is_empty(),
                SenderSelector::FirstAvailable => {
                    streams.iter().any(|s| s.name != src.backup_sender)
                }
            };
            if primary_online {
                src.using_backup = false;
                if let Some(ref mut r) = src.receiver {
                    r.disconnect();
                }
                switched_back = true;
            }
        }
        let active_sel = if switched_back {
            primary.clone()
        } else {
            SenderSelector::Pinned(src.backup_sender.clone())
        };
        src.receiver
            .as_mut()
            .map(|r| r.poll_frame(&active_sel))
            .unwrap_or(PollStatus::Disconnected)
    } else {
        src.using_backup = false;
        src.receiver
            .as_mut()
            .map(|r| r.poll_frame(&primary))
            .unwrap_or(PollStatus::Disconnected)
    };

    if matches!(poll, PollStatus::Disconnected) && !src.using_backup && can_failover {
        if let Some(ref mut r) = src.receiver {
            r.disconnect();
        }
        src.using_backup = true;
        src.primary_probe_counter = 0;
        let backup_sel = SenderSelector::Pinned(src.backup_sender.clone());
        poll = src
            .receiver
            .as_mut()
            .map(|r| r.poll_frame(&backup_sel))
            .unwrap_or(PollStatus::Disconnected);
    }

    match poll {
        PollStatus::Disconnected => {
            if src.disconnect_behavior == DISCONNECT_CLEAR {
                src.has_frame = false;
                return;
            }
        }
        PollStatus::NoNewFrame => {}
        PollStatus::Updated(meta) => {
            src.detected_alpha = meta.alpha_mode;
            src.detected_cs = meta.color_space;
            if src.ensure_gs_texture(api, meta.width, meta.height, meta.dxgi_format) {
                let dst_raw = (api.gs_texture_get_obj)(src.gs_tex);
                let src_tex = src.receiver.as_ref().and_then(|r| r.current_texture());
                let dev_raw = (api.gs_get_device_obj)();
                if let (Some(dst_tex), Some(src_tex), Some(dev)) = (
                    ID3D11Texture2D::from_raw_borrowed(&dst_raw),
                    src_tex,
                    ID3D11Device::from_raw_borrowed(&dev_raw),
                ) {
                    if let Ok(ctx) = dev.GetImmediateContext() {
                        ctx.CopyResource(dst_tex, src_tex);
                        src.has_frame = true;
                    }
                }
            }
        }
    }

    if !src.has_frame || src.gs_tex.is_null() {
        return;
    }

    let base_effect_id = match src.resolved_alpha() {
        AlphaMode::Premultiplied => OBS_EFFECT_PREMULTIPLIED_ALPHA,
        AlphaMode::Straight => OBS_EFFECT_DEFAULT,
        AlphaMode::Opaque => OBS_EFFECT_OPAQUE,
    };
    let effect = (api.obs_get_base_effect)(base_effect_id);
    if effect.is_null() {
        return;
    }
    let image_param = (api.gs_effect_get_param_by_name)(effect, c"image".as_ptr());
    if image_param.is_null() {
        return;
    }

    let prev_srgb = (api.gs_framebuffer_srgb_enabled)();
    let use_srgb = src.resolved_gs_color_space() == GS_CS_SRGB;
    (api.gs_enable_framebuffer_srgb)(use_srgb);
    if use_srgb {
        (api.gs_effect_set_texture_srgb)(image_param, src.gs_tex);
    } else {
        (api.gs_effect_set_texture)(image_param, src.gs_tex);
    }
    while (api.gs_effect_loop)(effect, c"Draw".as_ptr()) {
        (api.gs_draw_sprite)(src.gs_tex, 0, src.tex_width, src.tex_height);
    }
    (api.gs_enable_framebuffer_srgb)(prev_srgb);
}

unsafe fn populate_sender_dropdown(api: &ObsApi, list: *mut ObsProperty, current: &str) {
    (api.obs_property_list_clear)(list);
    (api.obs_property_list_add_string)(
        list,
        obs_module_text(c"UseFirstAvailable".as_ptr()),
        c"".as_ptr(),
    );
    (api.obs_property_list_add_string)(
        list,
        obs_module_text(c"FollowActiveSpout2".as_ptr()),
        c"__laminar_active_spout2__".as_ptr(),
    );

    let streams = discover_streams();
    let mut found_current = current.is_empty() || current == SENDER_ACTIVE_SPOUT2;
    for s in streams {
        if s.name == current {
            found_current = true;
        }
        let badge = match (s.protocol, s.has_audio) {
            (ProtocolKind::LaminarV1, true) => "Laminar · Audio",
            (ProtocolKind::LaminarV1, false) => "Laminar",
            (ProtocolKind::Spout2, _) => "Spout2",
        };
        let label = format!("{} [{badge} · {}×{}]", s.name, s.width, s.height);
        if let (Ok(cl), Ok(cn)) = (CString::new(label), CString::new(s.name)) {
            (api.obs_property_list_add_string)(list, cl.as_ptr(), cn.as_ptr());
        }
    }
    if !found_current {
        let label = format!("[Offline] {current}");
        if let (Ok(cl), Ok(cn)) = (CString::new(label), CString::new(current)) {
            (api.obs_property_list_add_string)(list, cl.as_ptr(), cn.as_ptr());
        }
    }
}

unsafe fn populate_backup_dropdown(api: &ObsApi, list: *mut ObsProperty, current: &str) {
    (api.obs_property_list_clear)(list);
    (api.obs_property_list_add_string)(list, obs_module_text(c"BackupNone".as_ptr()), c"".as_ptr());

    let streams = discover_streams();
    let mut found_current = current.is_empty();
    for s in streams {
        if s.name == current {
            found_current = true;
        }
        let badge = match (s.protocol, s.has_audio) {
            (ProtocolKind::LaminarV1, true) => "Laminar · Audio",
            (ProtocolKind::LaminarV1, false) => "Laminar",
            (ProtocolKind::Spout2, _) => "Spout2",
        };
        let label = format!("{} [{badge} · {}×{}]", s.name, s.width, s.height);
        if let (Ok(cl), Ok(cn)) = (CString::new(label), CString::new(s.name)) {
            (api.obs_property_list_add_string)(list, cl.as_ptr(), cn.as_ptr());
        }
    }
    if !found_current {
        let label = format!("[Offline] {current}");
        if let (Ok(cl), Ok(cn)) = (CString::new(label), CString::new(current)) {
            (api.obs_property_list_add_string)(list, cl.as_ptr(), cn.as_ptr());
        }
    }
}

unsafe extern "C" fn refresh_clicked(
    props: *mut ObsProperties,
    _prop: *mut ObsProperty,
    data: *mut c_void,
) -> bool {
    let Some(api) = ObsApi::get() else {
        return false;
    };
    let (current, current_backup) = data
        .cast::<LaminarSource>()
        .as_ref()
        .map(|s| (s.sender_name.as_str(), s.backup_sender.as_str()))
        .unwrap_or(("", ""));
    let list = (api.obs_properties_get)(props, c"sender_name".as_ptr());
    if !list.is_null() {
        populate_sender_dropdown(api, list, current);
    }
    let backup = (api.obs_properties_get)(props, c"backup_sender".as_ptr());
    if !backup.is_null() {
        populate_backup_dropdown(api, backup, current_backup);
    }
    true
}

unsafe extern "C" fn advanced_toggled(
    props: *mut ObsProperties,
    _prop: *mut ObsProperty,
    settings: *mut ObsData,
) -> bool {
    let Some(api) = ObsApi::get() else {
        return false;
    };
    let Some(set_vis) = api.obs_property_set_visible else {
        return false;
    };
    let show = (api.obs_data_get_bool)(settings, c"show_advanced".as_ptr());
    for key in [
        c"backup_sender".as_ptr(),
        c"color_space".as_ptr(),
        c"disconnect_behavior".as_ptr(),
        c"enable_audio".as_ptr(),
    ] {
        let p = (api.obs_properties_get)(props, key);
        if !p.is_null() {
            set_vis(p, show);
        }
    }
    true
}

unsafe extern "C" fn source_properties(data: *mut c_void) -> *mut ObsProperties {
    let Some(api) = ObsApi::get() else {
        return std::ptr::null_mut();
    };
    let props = (api.obs_properties_create)();

    let list = (api.obs_properties_add_list)(
        props,
        c"sender_name".as_ptr(),
        obs_module_text(c"SenderName".as_ptr()),
        OBS_COMBO_TYPE_LIST,
        OBS_COMBO_FORMAT_STRING,
    );
    let (current, current_backup, show_adv) = data
        .cast::<LaminarSource>()
        .as_ref()
        .map(|s| {
            (
                s.sender_name.as_str(),
                s.backup_sender.as_str(),
                s.show_advanced,
            )
        })
        .unwrap_or(("", "", false));
    populate_sender_dropdown(api, list, current);

    (api.obs_properties_add_button2)(
        props,
        c"refresh_senders".as_ptr(),
        obs_module_text(c"RefreshSenders".as_ptr()),
        refresh_clicked,
        data,
    );

    let alpha = (api.obs_properties_add_list)(
        props,
        c"alpha_mode".as_ptr(),
        obs_module_text(c"AlphaMode".as_ptr()),
        OBS_COMBO_TYPE_LIST,
        OBS_COMBO_FORMAT_INT,
    );
    (api.obs_property_list_add_int)(alpha, obs_module_text(c"AlphaAuto".as_ptr()), ALPHA_AUTO);
    (api.obs_property_list_add_int)(
        alpha,
        obs_module_text(c"AlphaPremultiplied".as_ptr()),
        ALPHA_PREMULT,
    );
    (api.obs_property_list_add_int)(
        alpha,
        obs_module_text(c"AlphaStraight".as_ptr()),
        ALPHA_STRAIGHT,
    );
    (api.obs_property_list_add_int)(
        alpha,
        obs_module_text(c"AlphaOpaque".as_ptr()),
        ALPHA_OPAQUE,
    );

    let adv = (api.obs_properties_add_bool)(
        props,
        c"show_advanced".as_ptr(),
        obs_module_text(c"ShowAdvanced".as_ptr()),
    );
    if let Some(set_mod) = api.obs_property_set_modified_callback {
        set_mod(adv, advanced_toggled);
    }

    let backup = (api.obs_properties_add_list)(
        props,
        c"backup_sender".as_ptr(),
        obs_module_text(c"BackupSender".as_ptr()),
        OBS_COMBO_TYPE_LIST,
        OBS_COMBO_FORMAT_STRING,
    );
    populate_backup_dropdown(api, backup, current_backup);

    let cs = (api.obs_properties_add_list)(
        props,
        c"color_space".as_ptr(),
        obs_module_text(c"ColorSpace".as_ptr()),
        OBS_COMBO_TYPE_LIST,
        OBS_COMBO_FORMAT_INT,
    );
    (api.obs_property_list_add_int)(cs, obs_module_text(c"CsAuto".as_ptr()), CS_AUTO);
    (api.obs_property_list_add_int)(cs, obs_module_text(c"CsSrgb".as_ptr()), CS_SRGB);
    (api.obs_property_list_add_int)(cs, obs_module_text(c"CsSrgb16F".as_ptr()), CS_SRGB_16F);
    (api.obs_property_list_add_int)(cs, obs_module_text(c"CsHdrScRgb".as_ptr()), CS_HDR_SCRGB);

    let dc = (api.obs_properties_add_list)(
        props,
        c"disconnect_behavior".as_ptr(),
        obs_module_text(c"DisconnectBehavior".as_ptr()),
        OBS_COMBO_TYPE_LIST,
        OBS_COMBO_FORMAT_INT,
    );
    (api.obs_property_list_add_int)(
        dc,
        obs_module_text(c"DisconnectClear".as_ptr()),
        DISCONNECT_CLEAR,
    );
    (api.obs_property_list_add_int)(
        dc,
        obs_module_text(c"DisconnectFreeze".as_ptr()),
        DISCONNECT_FREEZE,
    );

    let aud = (api.obs_properties_add_bool)(
        props,
        c"enable_audio".as_ptr(),
        obs_module_text(c"EnableAudio".as_ptr()),
    );

    if let Some(set_vis) = api.obs_property_set_visible {
        set_vis(backup, show_adv);
        set_vis(cs, show_adv);
        set_vis(dc, show_adv);
        set_vis(aud, show_adv);
    }

    props
}

pub fn build_source_info() -> ObsSourceInfo {
    ObsSourceInfo {
        id: c"obs_laminar_source".as_ptr(),
        type_: OBS_SOURCE_TYPE_INPUT,
        output_flags: OBS_SOURCE_VIDEO
            | OBS_SOURCE_CUSTOM_DRAW
            | OBS_SOURCE_SRGB
            | OBS_SOURCE_AUDIO,
        get_name: Some(source_name),
        create: Some(source_create),
        destroy: Some(source_destroy),
        get_width: Some(source_width),
        get_height: Some(source_height),
        get_defaults: Some(source_defaults),
        get_properties: Some(source_properties),
        update: Some(source_update),
        video_tick: Some(source_tick),
        video_render: Some(source_render),
        video_get_color_space: Some(source_get_color_space),
        ..Default::default()
    }
}
