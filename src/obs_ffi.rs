use std::ffi::{CStr, CString, c_char, c_double, c_float, c_int, c_void};
use std::sync::OnceLock;

use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};

pub const OBS_MODULE_API_VER: u32 = 0x1E00_0000;

pub const OBS_OUTPUT_VIDEO: u32 = 1 << 0;
pub const OBS_OUTPUT_AUDIO: u32 = 1 << 1;
pub const OBS_OUTPUT_AV: u32 = OBS_OUTPUT_VIDEO | OBS_OUTPUT_AUDIO;
pub const OBS_OUTPUT_ENCODED: u32 = 1 << 2;

pub const OBS_OUTPUT_SUCCESS: c_int = 0;
pub const OBS_OUTPUT_CONNECT_FAILED: c_int = -2;
pub const OBS_OUTPUT_DISCONNECTED: c_int = -5;

pub const OBS_ENCODER_CAP_DEPRECATED: u32 = 1 << 0;
pub const OBS_ENCODER_CAP_DYN_BITRATE: u32 = 1 << 2;
pub const OBS_ENCODER_CAP_INTERNAL: u32 = 1 << 3;

pub const OBS_FRONTEND_EVENT_EXIT: c_int = 17;

pub const LOG_INFO: c_int = 300;
pub const LOG_WARNING: c_int = 200;
pub const LOG_ERROR: c_int = 100;

#[repr(C)]
pub struct ObsModule {
    _private: [u8; 0],
}

#[repr(C)]
pub struct ObsData {
    _private: [u8; 0],
}

#[repr(C)]
pub struct ObsOutput {
    _private: [u8; 0],
}

#[repr(C)]
pub struct ObsEncoder {
    _private: [u8; 0],
}

#[repr(C)]
pub struct ObsProperties {
    _private: [u8; 0],
}

#[repr(C)]
pub struct VideoT {
    _private: [u8; 0],
}

#[repr(C)]
pub struct AudioT {
    _private: [u8; 0],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObsEncoderType {
    Audio = 0,
    Video = 1,
}

#[repr(C)]
pub struct EncoderPacket {
    pub data: *mut u8,
    pub size: usize,
    pub pts: i64,
    pub dts: i64,
    pub timebase_num: i32,
    pub timebase_den: i32,
    pub packet_type: ObsEncoderType,
    pub keyframe: bool,
    pub dts_usec: i64,
    pub sys_dts_usec: i64,
    pub priority: c_int,
    pub drop_priority: c_int,
    pub track_idx: usize,
    pub encoder: *mut ObsEncoder,
}

#[repr(C)]
pub struct ObsOutputInfo {
    pub id: *const c_char,
    pub flags: u32,
    pub get_name: Option<unsafe extern "C" fn(type_data: *mut c_void) -> *const c_char>,
    pub create:
        Option<unsafe extern "C" fn(settings: *mut ObsData, output: *mut ObsOutput) -> *mut c_void>,
    pub destroy: Option<unsafe extern "C" fn(data: *mut c_void)>,
    pub start: Option<unsafe extern "C" fn(data: *mut c_void) -> bool>,
    pub stop: Option<unsafe extern "C" fn(data: *mut c_void, ts: u64)>,
    pub raw_video: Option<unsafe extern "C" fn(data: *mut c_void, frame: *mut c_void)>,
    pub raw_audio: Option<unsafe extern "C" fn(data: *mut c_void, frames: *mut c_void)>,
    pub encoded_packet: Option<unsafe extern "C" fn(data: *mut c_void, packet: *mut EncoderPacket)>,
    pub update: Option<unsafe extern "C" fn(data: *mut c_void, settings: *mut ObsData)>,
    pub get_defaults: Option<unsafe extern "C" fn(settings: *mut ObsData)>,
    pub get_properties: Option<unsafe extern "C" fn(data: *mut c_void) -> *mut ObsProperties>,
    pub unused1: Option<unsafe extern "C" fn(data: *mut c_void)>,
    pub get_total_bytes: Option<unsafe extern "C" fn(data: *mut c_void) -> u64>,
    pub get_dropped_frames: Option<unsafe extern "C" fn(data: *mut c_void) -> c_int>,
    pub type_data: *mut c_void,
    pub free_type_data: Option<unsafe extern "C" fn(type_data: *mut c_void)>,
    pub get_congestion: Option<unsafe extern "C" fn(data: *mut c_void) -> c_float>,
    pub get_connect_time_ms: Option<unsafe extern "C" fn(data: *mut c_void) -> c_int>,
    pub encoded_video_codecs: *const c_char,
    pub encoded_audio_codecs: *const c_char,
    pub raw_audio2:
        Option<unsafe extern "C" fn(data: *mut c_void, idx: usize, frames: *mut c_void)>,
    pub protocols: *const c_char,
}

// SAFETY: Static registration descriptors only hold read-only pointers and function pointers.
unsafe impl Sync for ObsOutputInfo {}

pub type FrontendCb = unsafe extern "C" fn(private_data: *mut c_void);
pub type FrontendEventCb = unsafe extern "C" fn(event: c_int, private_data: *mut c_void);

pub struct ObsApi {
    pub register_output_s: unsafe extern "C" fn(info: *const ObsOutputInfo, size: usize),
    pub data_create: unsafe extern "C" fn() -> *mut ObsData,
    pub data_release: unsafe extern "C" fn(data: *mut ObsData),
    pub data_get_string:
        unsafe extern "C" fn(data: *mut ObsData, name: *const c_char) -> *const c_char,
    pub data_set_string:
        unsafe extern "C" fn(data: *mut ObsData, name: *const c_char, val: *const c_char),
    pub data_get_int: unsafe extern "C" fn(data: *mut ObsData, name: *const c_char) -> i64,
    pub data_set_int: unsafe extern "C" fn(data: *mut ObsData, name: *const c_char, val: i64),
    pub data_get_bool: unsafe extern "C" fn(data: *mut ObsData, name: *const c_char) -> bool,
    pub data_set_bool: unsafe extern "C" fn(data: *mut ObsData, name: *const c_char, val: bool),
    pub output_create: unsafe extern "C" fn(
        id: *const c_char,
        name: *const c_char,
        settings: *mut ObsData,
        hotkey_data: *mut ObsData,
    ) -> *mut ObsOutput,
    pub output_release: unsafe extern "C" fn(output: *mut ObsOutput),
    pub output_start: unsafe extern "C" fn(output: *mut ObsOutput) -> bool,
    pub output_stop: unsafe extern "C" fn(output: *mut ObsOutput),
    pub output_active: unsafe extern "C" fn(output: *const ObsOutput) -> bool,
    pub output_can_begin_data_capture:
        unsafe extern "C" fn(output: *mut ObsOutput, flags: u32) -> bool,
    pub output_initialize_encoders:
        unsafe extern "C" fn(output: *mut ObsOutput, flags: u32) -> bool,
    pub output_begin_data_capture: unsafe extern "C" fn(output: *mut ObsOutput, flags: u32) -> bool,
    pub output_end_data_capture: unsafe extern "C" fn(output: *mut ObsOutput),
    pub output_signal_stop: unsafe extern "C" fn(output: *mut ObsOutput, code: c_int),
    pub output_set_last_error: unsafe extern "C" fn(output: *mut ObsOutput, message: *const c_char),
    pub output_set_video_encoder:
        unsafe extern "C" fn(output: *mut ObsOutput, encoder: *mut ObsEncoder),
    pub output_set_audio_encoder:
        unsafe extern "C" fn(output: *mut ObsOutput, encoder: *mut ObsEncoder, idx: usize),
    pub output_get_video_encoder: unsafe extern "C" fn(output: *const ObsOutput) -> *mut ObsEncoder,
    pub output_get_audio_encoder:
        unsafe extern "C" fn(output: *const ObsOutput, idx: usize) -> *mut ObsEncoder,
    pub video_encoder_create: unsafe extern "C" fn(
        id: *const c_char,
        name: *const c_char,
        settings: *mut ObsData,
        hotkey_data: *mut ObsData,
    ) -> *mut ObsEncoder,
    pub audio_encoder_create: unsafe extern "C" fn(
        id: *const c_char,
        name: *const c_char,
        settings: *mut ObsData,
        mixer_idx: usize,
        hotkey_data: *mut ObsData,
    ) -> *mut ObsEncoder,
    pub encoder_release: unsafe extern "C" fn(encoder: *mut ObsEncoder),
    pub encoder_set_video: unsafe extern "C" fn(encoder: *mut ObsEncoder, video: *mut VideoT),
    pub encoder_set_audio: unsafe extern "C" fn(encoder: *mut ObsEncoder, audio: *mut AudioT),
    pub encoder_update: unsafe extern "C" fn(encoder: *mut ObsEncoder, settings: *mut ObsData),
    pub encoder_get_settings: unsafe extern "C" fn(encoder: *const ObsEncoder) -> *mut ObsData,
    pub encoder_get_extra_data: unsafe extern "C" fn(
        encoder: *const ObsEncoder,
        extra_data: *mut *mut u8,
        size: *mut usize,
    ) -> bool,
    pub encoder_get_sample_rate: unsafe extern "C" fn(encoder: *const ObsEncoder) -> u32,
    pub encoder_get_display_name: unsafe extern "C" fn(id: *const c_char) -> *const c_char,
    pub enum_encoder_types: unsafe extern "C" fn(idx: usize, id: *mut *const c_char) -> bool,
    pub get_encoder_codec: unsafe extern "C" fn(id: *const c_char) -> *const c_char,
    pub get_encoder_caps: unsafe extern "C" fn(id: *const c_char) -> u32,
    pub get_video: unsafe extern "C" fn() -> *mut VideoT,
    pub get_audio: unsafe extern "C" fn() -> *mut AudioT,
    pub audio_output_get_channels: unsafe extern "C" fn(audio: *const AudioT) -> usize,
    pub audio_output_get_sample_rate: unsafe extern "C" fn(audio: *const AudioT) -> u32,
    pub blog: Option<unsafe extern "C" fn(log_level: c_int, format: *const c_char, ...)>,
    pub frontend_add_tools_menu_item:
        Option<unsafe extern "C" fn(name: *const c_char, cb: FrontendCb, priv_data: *mut c_void)>,
    pub frontend_add_event_callback:
        Option<unsafe extern "C" fn(cb: FrontendEventCb, priv_data: *mut c_void)>,
    pub frontend_remove_event_callback:
        Option<unsafe extern "C" fn(cb: FrontendEventCb, priv_data: *mut c_void)>,
    pub frontend_get_main_window_handle: Option<unsafe extern "C" fn() -> *mut c_void>,
    pub _pad_double: c_double,
}

// SAFETY: Resolved function pointers inside loaded OBS DLLs remain valid for the process lifetime.
unsafe impl Send for ObsApi {}
// SAFETY: Resolved function pointers inside loaded OBS DLLs are immutable once initialized.
unsafe impl Sync for ObsApi {}

static API: OnceLock<Option<ObsApi>> = OnceLock::new();

fn wide_null(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe fn load_sym<Func: Copy>(module: *mut c_void, name: &'static [u8]) -> Option<Func> {
    // SAFETY: Caller passes a valid loaded module handle and a NUL-terminated ASCII symbol name.
    let proc = unsafe { GetProcAddress(module, name.as_ptr()) }?;
    // SAFETY: Caller specifies the exact C ABI function pointer type verified against obs.dll exports.
    let typed: Func = unsafe { std::mem::transmute_copy(&proc) };
    Some(typed)
}

fn init_api() -> Option<ObsApi> {
    let obs_wide = wide_null("obs.dll");
    // SAFETY: GetModuleHandleW accepts a NUL-terminated UTF-16 module name.
    let obs = unsafe { GetModuleHandleW(obs_wide.as_ptr()) };
    if obs.is_null() {
        return None;
    }

    let frontend_wide = wide_null("obs-frontend-api.dll");
    // SAFETY: GetModuleHandleW returns null cleanly if obs-frontend-api.dll is absent.
    let frontend = unsafe { GetModuleHandleW(frontend_wide.as_ptr()) };

    // SAFETY: Every symbol name and signature below is verified against obs.dll and obs-frontend-api.dll 32.2.2.
    unsafe {
        Some(ObsApi {
            register_output_s: load_sym(obs, b"obs_register_output_s\0")?,
            data_create: load_sym(obs, b"obs_data_create\0")?,
            data_release: load_sym(obs, b"obs_data_release\0")?,
            data_get_string: load_sym(obs, b"obs_data_get_string\0")?,
            data_set_string: load_sym(obs, b"obs_data_set_string\0")?,
            data_get_int: load_sym(obs, b"obs_data_get_int\0")?,
            data_set_int: load_sym(obs, b"obs_data_set_int\0")?,
            data_get_bool: load_sym(obs, b"obs_data_get_bool\0")?,
            data_set_bool: load_sym(obs, b"obs_data_set_bool\0")?,
            output_create: load_sym(obs, b"obs_output_create\0")?,
            output_release: load_sym(obs, b"obs_output_release\0")?,
            output_start: load_sym(obs, b"obs_output_start\0")?,
            output_stop: load_sym(obs, b"obs_output_stop\0")?,
            output_active: load_sym(obs, b"obs_output_active\0")?,
            output_can_begin_data_capture: load_sym(obs, b"obs_output_can_begin_data_capture\0")?,
            output_initialize_encoders: load_sym(obs, b"obs_output_initialize_encoders\0")?,
            output_begin_data_capture: load_sym(obs, b"obs_output_begin_data_capture\0")?,
            output_end_data_capture: load_sym(obs, b"obs_output_end_data_capture\0")?,
            output_signal_stop: load_sym(obs, b"obs_output_signal_stop\0")?,
            output_set_last_error: load_sym(obs, b"obs_output_set_last_error\0")?,
            output_set_video_encoder: load_sym(obs, b"obs_output_set_video_encoder\0")?,
            output_set_audio_encoder: load_sym(obs, b"obs_output_set_audio_encoder\0")?,
            output_get_video_encoder: load_sym(obs, b"obs_output_get_video_encoder\0")?,
            output_get_audio_encoder: load_sym(obs, b"obs_output_get_audio_encoder\0")?,
            video_encoder_create: load_sym(obs, b"obs_video_encoder_create\0")?,
            audio_encoder_create: load_sym(obs, b"obs_audio_encoder_create\0")?,
            encoder_release: load_sym(obs, b"obs_encoder_release\0")?,
            encoder_set_video: load_sym(obs, b"obs_encoder_set_video\0")?,
            encoder_set_audio: load_sym(obs, b"obs_encoder_set_audio\0")?,
            encoder_update: load_sym(obs, b"obs_encoder_update\0")?,
            encoder_get_settings: load_sym(obs, b"obs_encoder_get_settings\0")?,
            encoder_get_extra_data: load_sym(obs, b"obs_encoder_get_extra_data\0")?,
            encoder_get_sample_rate: load_sym(obs, b"obs_encoder_get_sample_rate\0")?,
            encoder_get_display_name: load_sym(obs, b"obs_encoder_get_display_name\0")?,
            enum_encoder_types: load_sym(obs, b"obs_enum_encoder_types\0")?,
            get_encoder_codec: load_sym(obs, b"obs_get_encoder_codec\0")?,
            get_encoder_caps: load_sym(obs, b"obs_get_encoder_caps\0")?,
            get_video: load_sym(obs, b"obs_get_video\0")?,
            get_audio: load_sym(obs, b"obs_get_audio\0")?,
            audio_output_get_channels: load_sym(obs, b"audio_output_get_channels\0")?,
            audio_output_get_sample_rate: load_sym(obs, b"audio_output_get_sample_rate\0")?,
            blog: load_sym(obs, b"blog\0"),
            frontend_add_tools_menu_item: if frontend.is_null() {
                None
            } else {
                load_sym(frontend, b"obs_frontend_add_tools_menu_item\0")
            },
            frontend_add_event_callback: if frontend.is_null() {
                None
            } else {
                load_sym(frontend, b"obs_frontend_add_event_callback\0")
            },
            frontend_remove_event_callback: if frontend.is_null() {
                None
            } else {
                load_sym(frontend, b"obs_frontend_remove_event_callback\0")
            },
            frontend_get_main_window_handle: if frontend.is_null() {
                None
            } else {
                load_sym(frontend, b"obs_frontend_get_main_window_handle\0")
            },
            _pad_double: 0.0,
        })
    }
}

pub fn api() -> Option<&'static ObsApi> {
    API.get_or_init(init_api).as_ref()
}

pub fn log_msg(level: c_int, message: &str) {
    let Some(obs) = api() else {
        return;
    };
    let Some(blog_fn) = obs.blog else {
        return;
    };
    let Ok(formatted) = CString::new(format!("[vrcresolver-obs] {message}")) else {
        return;
    };
    let fmt = c"%s";
    // SAFETY: blog accepts a printf format string followed by a NUL-terminated C string argument.
    unsafe {
        blog_fn(level, fmt.as_ptr(), formatted.as_ptr());
    }
}

unsafe fn c_str_to_string(ptr: *const c_char) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    // SAFETY: Caller guarantees ptr is a valid NUL-terminated C string from libobs.
    let text = unsafe { CStr::from_ptr(ptr) };
    Some(text.to_string_lossy().into_owned())
}

pub fn list_h264_encoders() -> Vec<(String, String)> {
    let Some(obs) = api() else {
        return Vec::new();
    };
    let mut found = Vec::new();
    let mut idx = 0usize;
    loop {
        let mut id_ptr: *const c_char = std::ptr::null();
        // SAFETY: enum_encoder_types writes a static encoder id pointer for valid indices.
        let ok = unsafe { (obs.enum_encoder_types)(idx, &mut id_ptr) };
        if !ok {
            break;
        }
        idx += 1;
        if id_ptr.is_null() {
            continue;
        }
        // SAFETY: id_ptr comes directly from obs_enum_encoder_types.
        let codec_ptr = unsafe { (obs.get_encoder_codec)(id_ptr) };
        // SAFETY: codec_ptr is either null or a static NUL-terminated C string from libobs.
        let Some(codec) = (unsafe { c_str_to_string(codec_ptr) }) else {
            continue;
        };
        if !codec.eq_ignore_ascii_case("h264") {
            continue;
        }
        // SAFETY: id_ptr comes directly from obs_enum_encoder_types.
        let caps = unsafe { (obs.get_encoder_caps)(id_ptr) };
        if caps & (OBS_ENCODER_CAP_DEPRECATED | OBS_ENCODER_CAP_INTERNAL) != 0 {
            continue;
        }
        // SAFETY: id_ptr is a static NUL-terminated C string from libobs.
        let Some(id) = (unsafe { c_str_to_string(id_ptr) }) else {
            continue;
        };
        // SAFETY: encoder_get_display_name returns a static NUL-terminated C string or null.
        let display = unsafe { c_str_to_string((obs.encoder_get_display_name)(id_ptr)) }
            .unwrap_or_else(|| id.clone());
        found.push((id, display));
    }
    found.sort_by_key(|(id, _)| encoder_priority(id));
    found
}

fn encoder_priority(id: &str) -> u8 {
    match id {
        "obs_nvenc_h264_tex" | "jim_nvenc" => 0,
        "h264_texture_amf" => 1,
        "obs_qsv11_v2" | "obs_qsv11" => 2,
        "ffmpeg_nvenc" => 3,
        "obs_x264" => 4,
        _ => 10,
    }
}
