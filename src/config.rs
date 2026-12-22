use std::path::PathBuf;
use std::sync::OnceLock;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use windows_sys::Win32::Foundation::GlobalFree;
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, HWND_MESSAGE};

const CF_UNICODETEXT: u32 = 13;

#[derive(Debug, Clone, Default)]
pub struct LiveStatus {
    pub active: bool,
    pub connecting: bool,
    pub mode: StreamModeChoice,
    pub stream_url: String,
    pub hls_url: String,
    pub direct_url: String,
    pub requested_kbps: u32,
    pub granted_kbps: u32,
    pub measured_kbps: u32,
    pub viewers: u32,
    pub peak_viewers: u32,
    pub segments_sent: u64,
    pub bytes_sent: u64,
    pub dropped_segments: u64,
    pub clamped: bool,
    pub link_copied: bool,
    pub note: String,
    pub last_error: String,
}

impl LiveStatus {
    pub fn preferred_url(&self, low_latency_ts: bool) -> &str {
        if self.mode != StreamModeChoice::LoopVideo && low_latency_ts && !self.direct_url.is_empty()
        {
            return &self.direct_url;
        }
        if !self.hls_url.is_empty() {
            return &self.hls_url;
        }
        &self.stream_url
    }

    pub(crate) fn mark_started(
        &mut self,
        config: &PluginConfig,
        stream: &crate::protocol::NegotiatedStream,
        copied: bool,
    ) {
        self.connecting = false;
        self.active = true;
        self.mode = config.mode;
        self.hls_url.clone_from(&stream.public_url);
        self.direct_url.clone_from(&stream.direct_url);
        self.stream_url = self.preferred_url(config.low_latency_url).to_owned();
        self.requested_kbps = config.requested_kbps;
        self.granted_kbps = stream.granted_kbps;
        self.measured_kbps = 0;
        self.viewers = 0;
        self.peak_viewers = 0;
        self.segments_sent = 0;
        self.bytes_sent = 0;
        self.dropped_segments = 0;
        self.clamped = stream.clamped;
        self.last_error.clear();
        self.link_copied = copied;
        "Live".clone_into(&mut self.note);
    }
}

impl LiveStatus {
    pub fn record_viewers(&mut self, viewers: u32) {
        self.viewers = viewers;
        self.peak_viewers = self.peak_viewers.max(viewers);
    }
}

pub fn format_stop_summary(
    segments: u64,
    dropped_segments: u64,
    bytes: u64,
    peak_viewers: u32,
) -> String {
    format!(
        "stream stopped (segments={segments}, dropped_segments={dropped_segments}, bytes={bytes}, peak_viewers={peak_viewers})"
    )
}

static STATUS: OnceLock<Mutex<LiveStatus>> = OnceLock::new();

pub fn status_lock() -> &'static Mutex<LiveStatus> {
    STATUS.get_or_init(|| Mutex::new(LiveStatus::default()))
}

pub fn current_status() -> LiveStatus {
    status_lock().lock().clone()
}

pub fn set_status_error(message: String) {
    let mut guard = status_lock().lock();
    guard.connecting = false;
    guard.active = false;
    guard.last_error = message;
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StreamModeChoice {
    #[default]
    Video,
    LoopVideo,
    Audio,
}

impl StreamModeChoice {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Video => "video",
            Self::LoopVideo | Self::Audio => "audio",
        }
    }

    pub fn is_audio_capture(self) -> bool {
        matches!(self, Self::LoopVideo | Self::Audio)
    }

    pub fn min_allowed_kbps(self) -> u32 {
        match self {
            Self::Video => 1_000,
            Self::LoopVideo | Self::Audio => 96,
        }
    }

    pub fn max_allowed_kbps(self) -> u32 {
        match self {
            Self::Video => 20_000,
            Self::LoopVideo | Self::Audio => 320,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LoopPresetChoice {
    #[default]
    Compact,
    Balanced,
    Poster,
}

impl LoopPresetChoice {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Compact => "compact",
            Self::Balanced => "balanced",
            Self::Poster => "poster",
        }
    }

    pub fn as_byte(self) -> u8 {
        match self {
            Self::Compact => 0,
            Self::Balanced => 1,
            Self::Poster => 2,
        }
    }
}

const fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginConfig {
    pub server_url: String,
    pub mode: StreamModeChoice,
    pub encoder_id: String,
    pub requested_kbps: u32,
    pub min_kbps: u32,
    pub audio_bitrate_kbps: u32,
    pub auto_step_down: bool,
    #[serde(default = "default_true")]
    pub low_latency_url: bool,
    #[serde(default)]
    pub loop_file_path: String,
    #[serde(default)]
    pub loop_preset: LoopPresetChoice,
    #[serde(default)]
    pub loop_id: String,
    #[serde(default)]
    pub loop_summary: String,
}

impl Default for PluginConfig {
    fn default() -> Self {
        Self {
            server_url: "https://vrcresolver.com".to_owned(),
            mode: StreamModeChoice::Video,
            encoder_id: String::new(),
            requested_kbps: 8_000,
            min_kbps: 2_000,
            audio_bitrate_kbps: 160,
            auto_step_down: true,
            low_latency_url: true,
            loop_file_path: String::new(),
            loop_preset: LoopPresetChoice::Compact,
            loop_id: String::new(),
            loop_summary: String::new(),
        }
    }
}

pub(crate) fn server_address(raw: &str) -> Option<String> {
    let mut url = url::Url::parse(raw.trim()).ok()?;
    if !url.has_host()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    match url.scheme() {
        "https" | "http" => {}
        "wss" => url.set_scheme("https").ok()?,
        "ws" => url.set_scheme("http").ok()?,
        _ => return None,
    }
    Some(url.as_str().trim_end_matches('/').to_owned())
}

impl PluginConfig {
    pub fn sanitized(mut self) -> Self {
        let trimmed = self.server_url.trim().trim_end_matches('/').to_owned();
        self.server_url = if trimmed.is_empty() {
            "https://vrcresolver.com".to_owned()
        } else {
            server_address(&trimmed).unwrap_or(trimmed)
        };
        let floor = self.mode.min_allowed_kbps();
        let ceil = self.mode.max_allowed_kbps();
        self.requested_kbps = self.requested_kbps.clamp(floor, ceil);
        self.min_kbps = self.min_kbps.clamp(floor, self.requested_kbps);
        self.audio_bitrate_kbps = self.audio_bitrate_kbps.clamp(96, 320);
        self
    }
}

pub fn config_dir() -> PathBuf {
    if let Some(appdata) = std::env::var_os("APPDATA") {
        return PathBuf::from(appdata).join("VRCResolver");
    }
    std::env::temp_dir().join("VRCResolver")
}

pub fn config_path() -> PathBuf {
    config_dir().join("obs-plugin.json")
}

pub fn live_url_path() -> PathBuf {
    config_dir().join("obs-live-url.txt")
}

pub fn load_config() -> PluginConfig {
    let path = config_path();
    std::fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<PluginConfig>(&raw).ok())
        .map(PluginConfig::sanitized)
        .unwrap_or_default()
}

pub fn save_config(config: &PluginConfig) {
    let _ = try_save_config(config);
}

pub(crate) fn try_save_config(config: &PluginConfig) -> std::io::Result<()> {
    let json = serde_json::to_vec_pretty(config)?;
    write_atomic(&config_path(), &json)
}

pub fn save_live_url(url: &str) {
    let path = live_url_path();
    let _ = write_atomic(&path, url.as_bytes());
}

fn write_atomic(path: &PathBuf, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

pub fn copy_to_clipboard(text: &str) -> bool {
    if text.is_empty() || text.contains('\0') {
        return false;
    }
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let byte_len = std::mem::size_of_val(wide.as_slice());
    // SAFETY: The message-only owner lives through CloseClipboard. Only successful SetClipboardData transfers the movable allocation.
    unsafe {
        let mem = GlobalAlloc(GMEM_MOVEABLE, byte_len);
        if mem.is_null() {
            return false;
        }
        let ptr = GlobalLock(mem);
        if ptr.is_null() {
            GlobalFree(mem);
            return false;
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr().cast::<u8>(), ptr.cast::<u8>(), byte_len);
        GlobalUnlock(mem);
        let owner = CreateWindowExW(
            0,
            windows_sys::core::w!("STATIC"),
            std::ptr::null(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
        );
        let mut copied = false;
        if !owner.is_null() {
            if OpenClipboard(owner) != 0 {
                copied = EmptyClipboard() != 0 && !SetClipboardData(CF_UNICODETEXT, mem).is_null();
                CloseClipboard();
            }
            DestroyWindow(owner);
        }
        if !copied {
            GlobalFree(mem);
        }
        copied
    }
}

unsafe fn read_obs_string(
    obs: &crate::obs_ffi::ObsApi,
    settings: *mut crate::obs_ffi::ObsData,
    key: &std::ffi::CStr,
) -> Option<String> {
    // SAFETY: Caller guarantees settings is a valid non-null obs_data_t.
    let ptr = unsafe { (obs.data_get_string)(settings, key.as_ptr()) };
    if ptr.is_null() {
        return None;
    }
    // SAFETY: Non-null pointer returned by obs_data_get_string is NUL-terminated UTF-8.
    let text = unsafe { std::ffi::CStr::from_ptr(ptr) }.to_string_lossy();
    (!text.is_empty()).then(|| text.into_owned())
}

unsafe fn read_obs_u32(
    obs: &crate::obs_ffi::ObsApi,
    settings: *mut crate::obs_ffi::ObsData,
    key: &std::ffi::CStr,
    fallback: u32,
) -> u32 {
    // SAFETY: Caller guarantees settings is a valid non-null obs_data_t.
    let raw = unsafe { (obs.data_get_int)(settings, key.as_ptr()) };
    if raw > 0 {
        u32::try_from(raw).unwrap_or(fallback)
    } else {
        fallback
    }
}

pub(crate) fn from_obs_settings(
    settings: *mut crate::obs_ffi::ObsData,
    audio_only: bool,
) -> PluginConfig {
    let mut cfg = PluginConfig::default();
    if audio_only {
        cfg.mode = StreamModeChoice::Audio;
        cfg.requested_kbps = 256;
        cfg.min_kbps = 96;
    }
    let Some(obs) = crate::obs_ffi::api() else {
        return cfg;
    };
    if settings.is_null() {
        return cfg;
    }
    // SAFETY: settings is a valid non-null obs_data_t passed by libobs.
    unsafe {
        if let Some(url) = read_obs_string(obs, settings, c"server_url") {
            cfg.server_url = url;
        }
        cfg.requested_kbps = read_obs_u32(obs, settings, c"requested_kbps", cfg.requested_kbps);
        cfg.min_kbps = read_obs_u32(obs, settings, c"min_kbps", cfg.min_kbps);
        cfg.auto_step_down = (obs.data_get_bool)(settings, c"auto_step_down".as_ptr());
        cfg.low_latency_url = (obs.data_get_bool)(settings, c"low_latency_url".as_ptr());
        if let Some(loop_id) = read_obs_string(obs, settings, c"loop_id") {
            cfg.loop_id = loop_id;
            cfg.mode = StreamModeChoice::LoopVideo;
        }
    }
    cfg.sanitized()
}
