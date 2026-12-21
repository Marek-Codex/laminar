//! Minimal, exact runtime FFI bindings to OBS Studio 33.x (`obs.dll`).

#![allow(non_camel_case_types, dead_code)]

use laminar_proto::win32_ipc::to_wide_nul;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::sync::OnceLock;
use windows::core::{PCSTR, PCWSTR};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};

pub const MAX_AV_PLANES: usize = 8;

pub const OBS_SOURCE_TYPE_INPUT: u32 = 0;
pub const OBS_SOURCE_TYPE_FILTER: u32 = 1;

pub const OBS_SOURCE_VIDEO: u32 = 1 << 0;
pub const OBS_SOURCE_AUDIO: u32 = 1 << 1;
pub const OBS_SOURCE_CUSTOM_DRAW: u32 = 1 << 3;
pub const OBS_SOURCE_SRGB: u32 = 1 << 15;

pub const OBS_COMBO_TYPE_LIST: i32 = 2;
pub const OBS_COMBO_FORMAT_INT: i32 = 1;
pub const OBS_COMBO_FORMAT_STRING: i32 = 3;
pub const OBS_TEXT_DEFAULT: i32 = 0;

pub const GS_RGBA: i32 = 3;
pub const GS_BGRX: i32 = 4;
pub const GS_BGRA: i32 = 5;
pub const GS_R10G10B10A2: i32 = 6;
pub const GS_RGBA16: i32 = 7;
pub const GS_RGBA16F: i32 = 9;
pub const GS_ZS_NONE: i32 = 0;

pub const GS_CS_SRGB: i32 = 0;
pub const GS_CS_SRGB_16F: i32 = 1;
pub const GS_CS_709_EXTENDED: i32 = 2;
pub const GS_CS_709_SCRGB: i32 = 3;

pub const OBS_EFFECT_DEFAULT: i32 = 0;
pub const OBS_EFFECT_OPAQUE: i32 = 2;
pub const OBS_EFFECT_PREMULTIPLIED_ALPHA: i32 = 7;

pub const AUDIO_FORMAT_FLOAT: i32 = 4;
pub const SPEAKERS_UNKNOWN: i32 = 0;
pub const SPEAKERS_MONO: i32 = 1;
pub const SPEAKERS_STEREO: i32 = 2;
pub const SPEAKERS_2POINT1: i32 = 3;
pub const SPEAKERS_4POINT0: i32 = 4;
pub const SPEAKERS_4POINT1: i32 = 5;
pub const SPEAKERS_5POINT1: i32 = 6;
pub const SPEAKERS_7POINT1: i32 = 8;

/// Maps Laminar channel count (`1..=8`) to OBS `speaker_layout` enum values.
pub const fn channels_to_obs_speakers(channels: u32) -> Option<i32> {
    match channels {
        1 => Some(SPEAKERS_MONO),
        2 => Some(SPEAKERS_STEREO),
        3 => Some(SPEAKERS_2POINT1),
        4 => Some(SPEAKERS_4POINT0),
        5 => Some(SPEAKERS_4POINT1),
        6 => Some(SPEAKERS_5POINT1),
        8 => Some(SPEAKERS_7POINT1),
        _ => None,
    }
}

pub const LOG_ERROR: c_int = 100;
pub const LOG_WARNING: c_int = 200;
pub const LOG_INFO: c_int = 300;

#[repr(C)]
pub struct ObsModule {
    _private: [u8; 0],
}
#[repr(C)]
pub struct ObsSource {
    _private: [u8; 0],
}
#[repr(C)]
pub struct ObsData {
    _private: [u8; 0],
}
#[repr(C)]
pub struct ObsProperties {
    _private: [u8; 0],
}
#[repr(C)]
pub struct ObsProperty {
    _private: [u8; 0],
}
#[repr(C)]
pub struct GsTexture {
    _private: [u8; 0],
}
#[repr(C)]
pub struct GsTexRender {
    _private: [u8; 0],
}
#[repr(C)]
pub struct GsEffect {
    _private: [u8; 0],
}
#[repr(C)]
pub struct GsEParam {
    _private: [u8; 0],
}
#[repr(C)]
pub struct AudioOutput {
    _private: [u8; 0],
}

#[repr(C)]
pub struct ObsAudioData {
    pub data: [*const u8; MAX_AV_PLANES],
    pub frames: u32,
    pub timestamp: u64,
}

#[repr(C)]
pub struct AudioConvertInfo {
    pub samples_per_sec: u32,
    pub format: i32,
    pub speakers: i32,
    pub allow_clipping: bool,
}

#[repr(C)]
pub struct ObsVideoInfo {
    pub graphics_module: *const c_char,
    pub fps_num: u32,
    pub fps_den: u32,
    pub base_width: u32,
    pub base_height: u32,
    pub output_width: u32,
    pub output_height: u32,
    pub output_format: i32,
    pub adapter: u32,
    pub gpu_conversion: bool,
    pub colorspace: i32,
    pub range: i32,
    pub scale_type: i32,
}

#[repr(C)]
pub struct ObsSourceAudio {
    pub data: [*const u8; MAX_AV_PLANES],
    pub frames: u32,
    pub speakers: i32,
    pub format: i32,
    pub samples_per_sec: u32,
    pub timestamp: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ObsSourceInfo {
    pub id: *const c_char,
    pub type_: u32,
    pub output_flags: u32,

    pub get_name: Option<unsafe extern "C" fn(type_data: *mut c_void) -> *const c_char>,
    pub create:
        Option<unsafe extern "C" fn(settings: *mut ObsData, source: *mut ObsSource) -> *mut c_void>,
    pub destroy: Option<unsafe extern "C" fn(data: *mut c_void)>,
    pub get_width: Option<unsafe extern "C" fn(data: *mut c_void) -> u32>,
    pub get_height: Option<unsafe extern "C" fn(data: *mut c_void) -> u32>,

    pub get_defaults: Option<unsafe extern "C" fn(settings: *mut ObsData)>,
    pub get_properties: Option<unsafe extern "C" fn(data: *mut c_void) -> *mut ObsProperties>,
    pub update: Option<unsafe extern "C" fn(data: *mut c_void, settings: *mut ObsData)>,

    pub activate: Option<unsafe extern "C" fn(data: *mut c_void)>,
    pub deactivate: Option<unsafe extern "C" fn(data: *mut c_void)>,
    pub show: Option<unsafe extern "C" fn(data: *mut c_void)>,
    pub hide: Option<unsafe extern "C" fn(data: *mut c_void)>,

    pub video_tick: Option<unsafe extern "C" fn(data: *mut c_void, seconds: f32)>,
    pub video_render: Option<unsafe extern "C" fn(data: *mut c_void, effect: *mut GsEffect)>,
    pub filter_video:
        Option<unsafe extern "C" fn(data: *mut c_void, frame: *mut c_void) -> *mut c_void>,
    pub filter_audio:
        Option<unsafe extern "C" fn(data: *mut c_void, audio: *mut c_void) -> *mut c_void>,

    pub enum_active_sources: Option<
        unsafe extern "C" fn(data: *mut c_void, enum_callback: *mut c_void, param: *mut c_void),
    >,
    pub save: Option<unsafe extern "C" fn(data: *mut c_void, settings: *mut ObsData)>,
    pub load: Option<unsafe extern "C" fn(data: *mut c_void, settings: *mut ObsData)>,

    pub mouse_click: Option<
        unsafe extern "C" fn(
            data: *mut c_void,
            event: *const c_void,
            type_: i32,
            mouse_up: bool,
            click_count: u32,
        ),
    >,
    pub mouse_move:
        Option<unsafe extern "C" fn(data: *mut c_void, event: *const c_void, mouse_leave: bool)>,
    pub mouse_wheel: Option<
        unsafe extern "C" fn(
            data: *mut c_void,
            event: *const c_void,
            x_delta: c_int,
            y_delta: c_int,
        ),
    >,
    pub focus: Option<unsafe extern "C" fn(data: *mut c_void, focus: bool)>,
    pub key_click:
        Option<unsafe extern "C" fn(data: *mut c_void, event: *const c_void, key_up: bool)>,

    pub filter_remove: Option<unsafe extern "C" fn(data: *mut c_void, source: *mut ObsSource)>,

    pub type_data: *mut c_void,
    pub free_type_data: Option<unsafe extern "C" fn(type_data: *mut c_void)>,

    pub audio_render: Option<
        unsafe extern "C" fn(
            data: *mut c_void,
            ts_out: *mut u64,
            audio_output: *mut c_void,
            mixers: u32,
            channels: usize,
            sample_rate: usize,
        ) -> bool,
    >,

    pub enum_all_sources: Option<
        unsafe extern "C" fn(data: *mut c_void, enum_callback: *mut c_void, param: *mut c_void),
    >,

    pub transition_start: Option<unsafe extern "C" fn(data: *mut c_void)>,
    pub transition_stop: Option<unsafe extern "C" fn(data: *mut c_void)>,

    pub get_defaults2: Option<unsafe extern "C" fn(type_data: *mut c_void, settings: *mut ObsData)>,
    pub get_properties2: Option<
        unsafe extern "C" fn(data: *mut c_void, type_data: *mut c_void) -> *mut ObsProperties,
    >,

    pub audio_mix: Option<
        unsafe extern "C" fn(
            data: *mut c_void,
            ts_out: *mut u64,
            audio_output: *mut c_void,
            channels: usize,
            sample_rate: usize,
        ) -> bool,
    >,

    pub icon_type: i32,

    pub media_play_pause: Option<unsafe extern "C" fn(data: *mut c_void, pause: bool)>,
    pub media_restart: Option<unsafe extern "C" fn(data: *mut c_void)>,
    pub media_stop: Option<unsafe extern "C" fn(data: *mut c_void)>,
    pub media_next: Option<unsafe extern "C" fn(data: *mut c_void)>,
    pub media_previous: Option<unsafe extern "C" fn(data: *mut c_void)>,
    pub media_get_duration: Option<unsafe extern "C" fn(data: *mut c_void) -> i64>,
    pub media_get_time: Option<unsafe extern "C" fn(data: *mut c_void) -> i64>,
    pub media_set_time: Option<unsafe extern "C" fn(data: *mut c_void, milliseconds: i64)>,
    pub media_get_state: Option<unsafe extern "C" fn(data: *mut c_void) -> i32>,

    pub version: u32,
    pub unversioned_id: *const c_char,

    pub missing_files: Option<unsafe extern "C" fn(data: *mut c_void) -> *mut c_void>,
    pub video_get_color_space: Option<
        unsafe extern "C" fn(data: *mut c_void, count: usize, preferred_spaces: *const i32) -> i32,
    >,
    pub filter_add: Option<unsafe extern "C" fn(data: *mut c_void, source: *mut ObsSource)>,

    pub get_dark_icon: Option<unsafe extern "C" fn(type_data: *mut c_void) -> *const c_char>,
    pub get_light_icon: Option<unsafe extern "C" fn(type_data: *mut c_void) -> *const c_char>,
}

impl Default for ObsSourceInfo {
    fn default() -> Self {
        unsafe { std::mem::zeroed() }
    }
}

unsafe impl Sync for ObsSourceInfo {}
unsafe impl Send for ObsSourceInfo {}

pub type ObsPropertyClickedFn = unsafe extern "C" fn(
    props: *mut ObsProperties,
    property: *mut ObsProperty,
    data: *mut c_void,
) -> bool;

pub type ObsPropertyModifiedFn = unsafe extern "C" fn(
    props: *mut ObsProperties,
    property: *mut ObsProperty,
    settings: *mut ObsData,
) -> bool;

pub type ObsMainRenderCb = unsafe extern "C" fn(param: *mut c_void, cx: u32, cy: u32);
pub type ObsRawAudioCb =
    unsafe extern "C" fn(param: *mut c_void, mix_idx: usize, data: *mut ObsAudioData);
pub type ObsSourceAudioCaptureCb = unsafe extern "C" fn(
    param: *mut c_void,
    source: *mut ObsSource,
    audio_data: *const ObsAudioData,
    muted: bool,
);

pub struct ObsApi {
    pub obs_register_source_s: unsafe extern "C" fn(info: *const ObsSourceInfo, size: usize),
    pub obs_get_video_info: unsafe extern "C" fn(ovi: *mut ObsVideoInfo) -> bool,
    pub obs_enter_graphics: unsafe extern "C" fn(),
    pub obs_leave_graphics: unsafe extern "C" fn(),
    pub obs_get_base_effect: unsafe extern "C" fn(effect: i32) -> *mut GsEffect,
    pub obs_add_main_render_callback:
        unsafe extern "C" fn(draw: ObsMainRenderCb, param: *mut c_void),
    pub obs_remove_main_render_callback:
        unsafe extern "C" fn(draw: ObsMainRenderCb, param: *mut c_void),
    pub obs_render_main_texture: unsafe extern "C" fn(),
    pub obs_filter_get_target: unsafe extern "C" fn(filter: *const ObsSource) -> *mut ObsSource,
    pub obs_filter_get_parent: unsafe extern "C" fn(filter: *const ObsSource) -> *mut ObsSource,
    pub obs_source_get_name: unsafe extern "C" fn(source: *const ObsSource) -> *const c_char,
    pub obs_source_get_base_width: Option<unsafe extern "C" fn(source: *const ObsSource) -> u32>,
    pub obs_source_get_base_height: Option<unsafe extern "C" fn(source: *const ObsSource) -> u32>,
    pub obs_source_video_render: unsafe extern "C" fn(source: *mut ObsSource),
    pub obs_source_output_audio:
        unsafe extern "C" fn(source: *mut ObsSource, audio: *const ObsSourceAudio),
    pub obs_source_get_ref: Option<unsafe extern "C" fn(source: *mut ObsSource) -> *mut ObsSource>,
    pub obs_source_release: Option<unsafe extern "C" fn(source: *mut ObsSource)>,
    pub obs_get_audio: Option<unsafe extern "C" fn() -> *mut AudioOutput>,
    pub audio_output_get_sample_rate:
        Option<unsafe extern "C" fn(audio: *const AudioOutput) -> u32>,
    pub audio_output_get_channels: Option<unsafe extern "C" fn(audio: *const AudioOutput) -> usize>,
    pub obs_add_raw_audio_callback: Option<
        unsafe extern "C" fn(
            mix_idx: usize,
            conversion: *const AudioConvertInfo,
            callback: ObsRawAudioCb,
            param: *mut c_void,
        ),
    >,
    pub obs_remove_raw_audio_callback:
        Option<unsafe extern "C" fn(mix_idx: usize, callback: ObsRawAudioCb, param: *mut c_void)>,
    pub obs_source_add_audio_capture_callback: Option<
        unsafe extern "C" fn(
            source: *mut ObsSource,
            callback: ObsSourceAudioCaptureCb,
            param: *mut c_void,
        ),
    >,
    pub obs_source_remove_audio_capture_callback: Option<
        unsafe extern "C" fn(
            source: *mut ObsSource,
            callback: ObsSourceAudioCaptureCb,
            param: *mut c_void,
        ),
    >,
    pub os_gettime_ns: unsafe extern "C" fn() -> u64,

    pub obs_data_set_default_int:
        unsafe extern "C" fn(data: *mut ObsData, name: *const c_char, val: i64),
    pub obs_data_set_default_string:
        unsafe extern "C" fn(data: *mut ObsData, name: *const c_char, val: *const c_char),
    pub obs_data_set_default_bool:
        unsafe extern "C" fn(data: *mut ObsData, name: *const c_char, val: bool),
    pub obs_data_get_int: unsafe extern "C" fn(data: *mut ObsData, name: *const c_char) -> i64,
    pub obs_data_get_string:
        unsafe extern "C" fn(data: *mut ObsData, name: *const c_char) -> *const c_char,
    pub obs_data_get_bool: unsafe extern "C" fn(data: *mut ObsData, name: *const c_char) -> bool,

    pub obs_properties_create: unsafe extern "C" fn() -> *mut ObsProperties,
    pub obs_properties_get:
        unsafe extern "C" fn(props: *mut ObsProperties, name: *const c_char) -> *mut ObsProperty,
    pub obs_properties_add_list: unsafe extern "C" fn(
        props: *mut ObsProperties,
        name: *const c_char,
        desc: *const c_char,
        combo_type: i32,
        combo_format: i32,
    ) -> *mut ObsProperty,
    pub obs_properties_add_bool: unsafe extern "C" fn(
        props: *mut ObsProperties,
        name: *const c_char,
        desc: *const c_char,
    ) -> *mut ObsProperty,
    pub obs_properties_add_text: unsafe extern "C" fn(
        props: *mut ObsProperties,
        name: *const c_char,
        desc: *const c_char,
        text_type: i32,
    ) -> *mut ObsProperty,
    pub obs_properties_add_button2: unsafe extern "C" fn(
        props: *mut ObsProperties,
        name: *const c_char,
        text: *const c_char,
        callback: ObsPropertyClickedFn,
        priv_: *mut c_void,
    ) -> *mut ObsProperty,
    pub obs_property_list_clear: unsafe extern "C" fn(p: *mut ObsProperty),
    pub obs_property_list_add_int:
        unsafe extern "C" fn(p: *mut ObsProperty, name: *const c_char, val: i64) -> usize,
    pub obs_property_list_add_string:
        unsafe extern "C" fn(p: *mut ObsProperty, name: *const c_char, val: *const c_char) -> usize,
    pub obs_property_set_visible: Option<unsafe extern "C" fn(p: *mut ObsProperty, visible: bool)>,
    pub obs_property_set_modified_callback:
        Option<unsafe extern "C" fn(p: *mut ObsProperty, cb: ObsPropertyModifiedFn)>,

    pub gs_get_device_obj: unsafe extern "C" fn() -> *mut c_void,
    pub gs_texture_create: unsafe extern "C" fn(
        width: u32,
        height: u32,
        color_format: i32,
        levels: u32,
        data: *const *const u8,
        flags: u32,
    ) -> *mut GsTexture,
    pub gs_texture_destroy: unsafe extern "C" fn(tex: *mut GsTexture),
    pub gs_texture_get_obj: unsafe extern "C" fn(tex: *mut GsTexture) -> *mut c_void,
    pub gs_texrender_create: unsafe extern "C" fn(format: i32, zsformat: i32) -> *mut GsTexRender,
    pub gs_texrender_destroy: unsafe extern "C" fn(texrender: *mut GsTexRender),
    pub gs_texrender_begin:
        unsafe extern "C" fn(texrender: *mut GsTexRender, cx: u32, cy: u32) -> bool,
    pub gs_texrender_end: unsafe extern "C" fn(texrender: *mut GsTexRender),
    pub gs_texrender_reset: unsafe extern "C" fn(texrender: *mut GsTexRender),
    pub gs_texrender_get_texture:
        unsafe extern "C" fn(texrender: *const GsTexRender) -> *mut GsTexture,
    pub gs_effect_get_param_by_name:
        unsafe extern "C" fn(effect: *const GsEffect, name: *const c_char) -> *mut GsEParam,
    pub gs_effect_set_texture: unsafe extern "C" fn(param: *mut GsEParam, val: *mut GsTexture),
    pub gs_effect_set_texture_srgb: unsafe extern "C" fn(param: *mut GsEParam, val: *mut GsTexture),
    pub gs_effect_loop: unsafe extern "C" fn(effect: *mut GsEffect, name: *const c_char) -> bool,
    pub gs_draw_sprite:
        unsafe extern "C" fn(tex: *mut GsTexture, flip: u32, width: u32, height: u32),
    pub gs_enable_framebuffer_srgb: unsafe extern "C" fn(enable: bool),
    pub gs_framebuffer_srgb_enabled: unsafe extern "C" fn() -> bool,
    pub gs_blend_state_push: unsafe extern "C" fn(),
    pub gs_blend_state_pop: unsafe extern "C" fn(),
    pub gs_reset_blend_state: unsafe extern "C" fn(),
    pub gs_clear: unsafe extern "C" fn(flags: u32, color: *const [f32; 4], depth: f32, stencil: u8),

    pub blog: Option<unsafe extern "C" fn(log_level: c_int, format: *const c_char, ...)>,
}

unsafe impl Sync for ObsApi {}
unsafe impl Send for ObsApi {}

static OBS_API: OnceLock<ObsApi> = OnceLock::new();

unsafe fn load_sym<T: Copy>(
    module: windows::Win32::Foundation::HMODULE,
    name: &CStr,
) -> Result<T, &'static str> {
    let f = GetProcAddress(module, PCSTR(name.as_ptr().cast()));
    let Some(func) = f else {
        return Err("missing required obs.dll symbol");
    };
    let ptr: *const () = func as *const ();
    debug_assert_eq!(std::mem::size_of::<T>(), std::mem::size_of::<*const ()>());
    Ok(std::mem::transmute_copy(&ptr))
}

unsafe fn load_opt_sym<T: Copy>(
    module: windows::Win32::Foundation::HMODULE,
    name: &CStr,
) -> Option<T> {
    let func = GetProcAddress(module, PCSTR(name.as_ptr().cast()))?;
    let ptr: *const () = func as *const ();
    debug_assert_eq!(std::mem::size_of::<T>(), std::mem::size_of::<*const ()>());
    Some(std::mem::transmute_copy(&ptr))
}

impl ObsApi {
    pub fn get() -> Option<&'static ObsApi> {
        OBS_API.get()
    }

    /// # Safety
    /// Must only be called inside OBS Studio where `obs.dll` is loaded.
    pub unsafe fn init() -> Result<&'static ObsApi, &'static str> {
        if let Some(api) = OBS_API.get() {
            return Ok(api);
        }
        let obs_w = to_wide_nul("obs.dll");
        let obs = GetModuleHandleW(PCWSTR(obs_w.as_ptr())).map_err(|_| "obs.dll not loaded")?;

        let api = ObsApi {
            obs_register_source_s: load_sym(obs, c"obs_register_source_s")?,
            obs_get_video_info: load_sym(obs, c"obs_get_video_info")?,
            obs_enter_graphics: load_sym(obs, c"obs_enter_graphics")?,
            obs_leave_graphics: load_sym(obs, c"obs_leave_graphics")?,
            obs_get_base_effect: load_sym(obs, c"obs_get_base_effect")?,
            obs_add_main_render_callback: load_sym(obs, c"obs_add_main_render_callback")?,
            obs_remove_main_render_callback: load_sym(obs, c"obs_remove_main_render_callback")?,
            obs_render_main_texture: load_sym(obs, c"obs_render_main_texture")?,
            obs_filter_get_target: load_sym(obs, c"obs_filter_get_target")?,
            obs_filter_get_parent: load_sym(obs, c"obs_filter_get_parent")?,
            obs_source_get_name: load_sym(obs, c"obs_source_get_name")?,
            obs_source_get_base_width: load_opt_sym(obs, c"obs_source_get_base_width"),
            obs_source_get_base_height: load_opt_sym(obs, c"obs_source_get_base_height"),
            obs_source_video_render: load_sym(obs, c"obs_source_video_render")?,
            obs_source_output_audio: load_sym(obs, c"obs_source_output_audio")?,
            obs_source_get_ref: load_opt_sym(obs, c"obs_source_get_ref"),
            obs_source_release: load_opt_sym(obs, c"obs_source_release"),
            obs_get_audio: load_opt_sym(obs, c"obs_get_audio"),
            audio_output_get_sample_rate: load_opt_sym(obs, c"audio_output_get_sample_rate"),
            audio_output_get_channels: load_opt_sym(obs, c"audio_output_get_channels"),
            obs_add_raw_audio_callback: load_opt_sym(obs, c"obs_add_raw_audio_callback"),
            obs_remove_raw_audio_callback: load_opt_sym(obs, c"obs_remove_raw_audio_callback"),
            obs_source_add_audio_capture_callback: load_opt_sym(
                obs,
                c"obs_source_add_audio_capture_callback",
            ),
            obs_source_remove_audio_capture_callback: load_opt_sym(
                obs,
                c"obs_source_remove_audio_capture_callback",
            ),
            os_gettime_ns: load_sym(obs, c"os_gettime_ns")?,
            obs_data_set_default_int: load_sym(obs, c"obs_data_set_default_int")?,
            obs_data_set_default_string: load_sym(obs, c"obs_data_set_default_string")?,
            obs_data_set_default_bool: load_sym(obs, c"obs_data_set_default_bool")?,
            obs_data_get_int: load_sym(obs, c"obs_data_get_int")?,
            obs_data_get_string: load_sym(obs, c"obs_data_get_string")?,
            obs_data_get_bool: load_sym(obs, c"obs_data_get_bool")?,
            obs_properties_create: load_sym(obs, c"obs_properties_create")?,
            obs_properties_get: load_sym(obs, c"obs_properties_get")?,
            obs_properties_add_list: load_sym(obs, c"obs_properties_add_list")?,
            obs_properties_add_bool: load_sym(obs, c"obs_properties_add_bool")?,
            obs_properties_add_text: load_sym(obs, c"obs_properties_add_text")?,
            obs_properties_add_button2: load_sym(obs, c"obs_properties_add_button2")?,
            obs_property_list_clear: load_sym(obs, c"obs_property_list_clear")?,
            obs_property_list_add_int: load_sym(obs, c"obs_property_list_add_int")?,
            obs_property_list_add_string: load_sym(obs, c"obs_property_list_add_string")?,
            obs_property_set_visible: load_opt_sym(obs, c"obs_property_set_visible"),
            obs_property_set_modified_callback: load_opt_sym(
                obs,
                c"obs_property_set_modified_callback",
            ),
            gs_get_device_obj: load_sym(obs, c"gs_get_device_obj")?,
            gs_texture_create: load_sym(obs, c"gs_texture_create")?,
            gs_texture_destroy: load_sym(obs, c"gs_texture_destroy")?,
            gs_texture_get_obj: load_sym(obs, c"gs_texture_get_obj")?,
            gs_texrender_create: load_sym(obs, c"gs_texrender_create")?,
            gs_texrender_destroy: load_sym(obs, c"gs_texrender_destroy")?,
            gs_texrender_begin: load_sym(obs, c"gs_texrender_begin")?,
            gs_texrender_end: load_sym(obs, c"gs_texrender_end")?,
            gs_texrender_reset: load_sym(obs, c"gs_texrender_reset")?,
            gs_texrender_get_texture: load_sym(obs, c"gs_texrender_get_texture")?,
            gs_effect_get_param_by_name: load_sym(obs, c"gs_effect_get_param_by_name")?,
            gs_effect_set_texture: load_sym(obs, c"gs_effect_set_texture")?,
            gs_effect_set_texture_srgb: load_sym(obs, c"gs_effect_set_texture_srgb")?,
            gs_effect_loop: load_sym(obs, c"gs_effect_loop")?,
            gs_draw_sprite: load_sym(obs, c"gs_draw_sprite")?,
            gs_enable_framebuffer_srgb: load_sym(obs, c"gs_enable_framebuffer_srgb")?,
            gs_framebuffer_srgb_enabled: load_sym(obs, c"gs_framebuffer_srgb_enabled")?,
            gs_blend_state_push: load_sym(obs, c"gs_blend_state_push")?,
            gs_blend_state_pop: load_sym(obs, c"gs_blend_state_pop")?,
            gs_reset_blend_state: load_sym(obs, c"gs_reset_blend_state")?,
            gs_clear: load_sym(obs, c"gs_clear")?,
            blog: load_opt_sym(obs, c"blog"),
        };
        let _ = OBS_API.set(api);
        Ok(OBS_API.get().expect("OBS_API set"))
    }

    pub fn log_str(&self, level: c_int, message: &str) {
        let Some(blog_fn) = self.blog else {
            return;
        };
        if let Ok(c_msg) = CString::new(message) {
            unsafe {
                blog_fn(level, c"%s".as_ptr(), c_msg.as_ptr());
            }
        }
    }
}

pub fn dxgi_to_gs_format(dxgi_format: u32) -> i32 {
    match dxgi_format {
        laminar_proto::types::DXGI_FORMAT_R16G16B16A16_FLOAT => GS_RGBA16F,
        laminar_proto::types::DXGI_FORMAT_R16G16B16A16_UNORM => GS_RGBA16,
        laminar_proto::types::DXGI_FORMAT_R10G10B10A2_UNORM => GS_R10G10B10A2,
        laminar_proto::types::DXGI_FORMAT_R8G8B8A8_UNORM
        | laminar_proto::types::DXGI_FORMAT_R8G8B8A8_UNORM_SRGB => GS_RGBA,
        laminar_proto::types::DXGI_FORMAT_B8G8R8X8_UNORM => GS_BGRX,
        _ => GS_BGRA,
    }
}

pub unsafe fn read_cstr(ptr: *const c_char) -> String {
    if ptr.is_null() {
        String::new()
    } else {
        CStr::from_ptr(ptr).to_string_lossy().into_owned()
    }
}
