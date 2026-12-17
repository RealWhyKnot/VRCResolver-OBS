use std::ffi::{CString, c_char, c_float, c_int, c_void};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use parking_lot::Mutex;

pub use crate::config::{
    LiveStatus, current_status, format_stop_summary, set_status_error, status_lock,
};
use crate::config::{PluginConfig, copy_to_clipboard, from_obs_settings, save_live_url};
use crate::obs_ffi::{
    self, EncoderPacket, LOG_ERROR, LOG_INFO, LOG_WARNING, OBS_OUTPUT_AUDIO, OBS_OUTPUT_AV,
    OBS_OUTPUT_CONNECT_FAILED, OBS_OUTPUT_DISCONNECTED, OBS_OUTPUT_ENCODED, ObsData, ObsEncoder,
    ObsEncoderType, ObsOutput, ObsOutputInfo,
};
use crate::protocol::{NegotiateParams, PublisherEvent, PublisherHandle, runtime, start_publisher};
use crate::segmenter::{CaptureMode, Segmenter};
use crate::ts_mux::AudioFormat;

pub const VIDEO_OUTPUT_ID: &str = "vrcresolver_live_output";
pub const AUDIO_OUTPUT_ID: &str = "vrcresolver_audio_output";

struct OutputState {
    output: *mut ObsOutput,
    output_ref: Arc<Mutex<Option<usize>>>,
    audio_only: bool,
    config: PluginConfig,
    segmenter: Mutex<Segmenter>,
    publisher: Mutex<Option<PublisherHandle>>,
    extra_loaded: AtomicBool,
    active: AtomicBool,
    segments_sent: AtomicU64,
    total_bytes: AtomicU64,
    dropped: AtomicU64,
    peak_viewers: Arc<AtomicU32>,
}

fn record_segment_result(state: &OutputState, byte_len: u64, sent: bool) {
    if sent {
        state.segments_sent.fetch_add(1, Ordering::AcqRel);
        let total = state.total_bytes.fetch_add(byte_len, Ordering::AcqRel) + byte_len;
        status_lock().lock().bytes_sent = total;
    } else {
        let dropped = state.dropped.fetch_add(1, Ordering::AcqRel) + 1;
        status_lock().lock().dropped_segments = dropped;
    }
}

// SAFETY: Access to raw OBS pointers is serialized by OBS lifecycle callbacks and mutexes.
unsafe impl Send for OutputState {}
// SAFETY: Shared fields use atomic or mutex synchronization.
unsafe impl Sync for OutputState {}

fn apply_encoder_bitrate(encoder: *mut ObsEncoder, bitrate_kbps: u32) {
    let Some(obs) = obs_ffi::api() else {
        return;
    };
    if encoder.is_null() {
        return;
    }
    // SAFETY: encoder pointer is owned by active output; settings handle is released immediately.
    unsafe {
        let settings = (obs.encoder_get_settings)(encoder);
        if settings.is_null() {
            return;
        }
        (obs.data_set_int)(settings, c"bitrate".as_ptr(), i64::from(bitrate_kbps));
        (obs.encoder_update)(encoder, settings);
        (obs.data_release)(settings);
    }
}

fn apply_output_bitrate(output: *mut ObsOutput, audio_only: bool, bitrate_kbps: u32) {
    let Some(obs) = obs_ffi::api() else {
        return;
    };
    if output.is_null() {
        return;
    }
    // SAFETY: output pointer is valid for the active output lifetime.
    let encoder = unsafe {
        if audio_only {
            (obs.output_get_audio_encoder)(output, 0)
        } else {
            (obs.output_get_video_encoder)(output)
        }
    };
    apply_encoder_bitrate(encoder, bitrate_kbps);
}

fn set_last_error(output: *mut ObsOutput, message: &str) {
    let Some(obs) = obs_ffi::api() else {
        return;
    };
    if let Ok(c_msg) = CString::new(message) {
        // SAFETY: output is valid during start/stop callbacks and c_msg is NUL-terminated.
        unsafe {
            (obs.output_set_last_error)(output, c_msg.as_ptr());
        }
    }
}

fn load_encoder_headers(state: &OutputState) {
    if state.extra_loaded.swap(true, Ordering::AcqRel) {
        return;
    }
    let Some(obs) = obs_ffi::api() else {
        return;
    };
    let mut seg = state.segmenter.lock();
    // SAFETY: output pointer is valid during active capture callbacks.
    unsafe {
        if !state.audio_only {
            let video_enc = (obs.output_get_video_encoder)(state.output);
            if !video_enc.is_null() {
                let mut ptr: *mut u8 = std::ptr::null_mut();
                let mut size: usize = 0;
                if (obs.encoder_get_extra_data)(video_enc, &mut ptr, &mut size)
                    && !ptr.is_null()
                    && size > 0
                {
                    let slice = std::slice::from_raw_parts(ptr, size);
                    seg.load_video_extra_data(slice);
                }
            }
        }
        let audio_enc = (obs.output_get_audio_encoder)(state.output, 0);
        if !audio_enc.is_null() {
            let mut ptr: *mut u8 = std::ptr::null_mut();
            let mut size: usize = 0;
            let mut format = None;
            if (obs.encoder_get_extra_data)(audio_enc, &mut ptr, &mut size)
                && !ptr.is_null()
                && size >= 2
            {
                let slice = std::slice::from_raw_parts(ptr, size);
                format = AudioFormat::from_audio_specific_config(slice);
            }
            if format.is_none() {
                let rate = (obs.encoder_get_sample_rate)(audio_enc);
                let audio_ctx = (obs.get_audio)();
                let channels = if audio_ctx.is_null() {
                    2u8
                } else {
                    u8::try_from((obs.audio_output_get_channels)(audio_ctx)).unwrap_or(2)
                };
                if rate > 0 {
                    format = Some(AudioFormat {
                        sample_rate: rate,
                        channels: channels.clamp(1, 2),
                    });
                }
            }
            if let Some(detected) = format {
                seg.set_audio_format(detected);
            }
        }
    }
}

unsafe extern "C" fn video_get_name(_type_data: *mut c_void) -> *const c_char {
    c"VRCResolver Live Output".as_ptr()
}

unsafe extern "C" fn audio_get_name(_type_data: *mut c_void) -> *const c_char {
    c"VRCResolver Audio-Only Output".as_ptr()
}

unsafe extern "C" fn create_video(settings: *mut ObsData, output: *mut ObsOutput) -> *mut c_void {
    create_common(settings, output, false)
}

unsafe extern "C" fn create_audio(settings: *mut ObsData, output: *mut ObsOutput) -> *mut c_void {
    create_common(settings, output, true)
}

fn capture_mode_for(audio_only: bool, loop_id: &str) -> CaptureMode {
    if !audio_only {
        CaptureMode::Video
    } else if !loop_id.is_empty() {
        CaptureMode::AudioOnlyPure
    } else {
        CaptureMode::AudioOnly
    }
}

fn create_common(settings: *mut ObsData, output: *mut ObsOutput, audio_only: bool) -> *mut c_void {
    let config = from_obs_settings(settings, audio_only);
    let mode = capture_mode_for(audio_only, &config.loop_id);
    let state = Box::new(OutputState {
        output,
        output_ref: Arc::new(Mutex::new(None)),
        audio_only,
        config,
        segmenter: Mutex::new(Segmenter::new(mode, AudioFormat::default())),
        publisher: Mutex::new(None),
        extra_loaded: AtomicBool::new(false),
        active: AtomicBool::new(false),
        segments_sent: AtomicU64::new(0),
        total_bytes: AtomicU64::new(0),
        dropped: AtomicU64::new(0),
        peak_viewers: Arc::new(AtomicU32::new(0)),
    });
    Box::into_raw(state).cast::<c_void>()
}

unsafe extern "C" fn destroy_output(data: *mut c_void) {
    if data.is_null() {
        return;
    }
    // SAFETY: Pointer was created by Box::into_raw in create_common and is freed once here.
    let state = unsafe { Box::from_raw(data.cast::<OutputState>()) };
    *state.output_ref.lock() = None;
    if let Some(publisher) = state.publisher.lock().take() {
        publisher.stop();
    }
}

unsafe extern "C" fn start_output(data: *mut c_void) -> bool {
    if data.is_null() {
        return false;
    }
    let Some(obs) = obs_ffi::api() else {
        return false;
    };
    // SAFETY: data points to live OutputState owned by libobs until destroy_output.
    let state = unsafe { &*(data.cast::<OutputState>()) };
    let flags = if state.audio_only {
        OBS_OUTPUT_AUDIO
    } else {
        OBS_OUTPUT_AV
    };
    // SAFETY: state.output is valid during start_output.
    if !unsafe { (obs.output_can_begin_data_capture)(state.output, flags) } {
        return false;
    }

    {
        let mut status = status_lock().lock();
        status.connecting = true;
        status.active = false;
        status.mode = state.config.mode;
        status.requested_kbps = state.config.requested_kbps;
        status.last_error.clear();
        status.note = "Checking available bandwidth…".to_owned();
    }

    *state.output_ref.lock() = Some(state.output as usize);
    state.peak_viewers.store(0, Ordering::Release);
    let output_ref = Arc::clone(&state.output_ref);
    let peak_viewers = Arc::clone(&state.peak_viewers);
    let auto_step_down = state.config.auto_step_down;
    let audio_only = state.audio_only;

    let on_event: Arc<dyn Fn(PublisherEvent) + Send + Sync> = Arc::new(move |event| match event {
        PublisherEvent::Ack {
            sequence,
            viewers,
            granted_kbps,
            measured_kbps,
        } => {
            peak_viewers.fetch_max(viewers, Ordering::AcqRel);
            let mut status = status_lock().lock();
            status.segments_sent = sequence.saturating_add(1);
            status.record_viewers(viewers);
            if granted_kbps > 0 {
                status.granted_kbps = granted_kbps;
            }
            status.measured_kbps = measured_kbps;
        }
        PublisherEvent::CapUpdate {
            max_kbps,
            viewers,
            reason,
        } => {
            peak_viewers.fetch_max(viewers, Ordering::AcqRel);
            obs_ffi::log_msg(
                LOG_INFO,
                &format!("server cap update: {max_kbps} kbps (viewers={viewers}, reason={reason})"),
            );
            let summary_reason = match reason.as_str() {
                "viewer_load" => "viewer count",
                "bandwidth_tight" | "bandwidth_headroom" => "network load",
                "headroom_recovered" => "more headroom",
                _ => "server load",
            };
            {
                let mut status = status_lock().lock();
                status.granted_kbps = max_kbps;
                status.record_viewers(viewers);
                status.note =
                    format!("Adjusted to {max_kbps} kbps ({summary_reason}, {viewers} viewers)");
            }
            if auto_step_down {
                let guard = output_ref.lock();
                if let Some(addr) = *guard {
                    apply_output_bitrate(addr as *mut ObsOutput, audio_only, max_kbps);
                }
            }
        }
        PublisherEvent::Reconnected => {
            let mut status = status_lock().lock();
            status.note = "Reconnected to server".to_owned();
            obs_ffi::log_msg(LOG_INFO, "reconnected to VRCResolver mesh");
        }
        PublisherEvent::Error { message } => {
            obs_ffi::log_msg(LOG_ERROR, &message);
            let mut status = status_lock().lock();
            status.last_error = message;
            status.active = false;
            status.connecting = false;
            drop(status);
            let guard = output_ref.lock();
            if let (Some(addr), Some(obs_api)) = (*guard, obs_ffi::api()) {
                // SAFETY: output_ref lock guarantees ObsOutput is still live and unstopped.
                unsafe {
                    (obs_api.output_signal_stop)(addr as *mut ObsOutput, OBS_OUTPUT_DISCONNECTED);
                }
            }
        }
        PublisherEvent::Closed => {
            let mut status = status_lock().lock();
            status.active = false;
            status.connecting = false;
        }
    });

    let loop_id = (!state.config.loop_id.is_empty()).then(|| state.config.loop_id.clone());
    let params = NegotiateParams {
        server_url: state.config.server_url.clone(),
        mode: state.config.mode,
        requested_kbps: state.config.requested_kbps,
        min_kbps: state.config.min_kbps,
        loop_id,
    };

    let handle = match runtime().block_on(start_publisher(params, on_event)) {
        Ok(handle) => handle,
        Err(err) => {
            obs_ffi::log_msg(LOG_WARNING, &err);
            set_last_error(state.output, &err);
            set_status_error(err);
            // SAFETY: Signals connection refusal cleanly to libobs.
            unsafe {
                (obs.output_signal_stop)(state.output, OBS_OUTPUT_CONNECT_FAILED);
            }
            return false;
        }
    };

    let negotiated = handle.negotiated.clone();
    apply_output_bitrate(state.output, state.audio_only, negotiated.granted_kbps);

    // SAFETY: Encoders must be initialized after applying granted bitrate and before capture begins.
    if !unsafe { (obs.output_initialize_encoders)(state.output, flags) } {
        handle.stop();
        let message =
            "Failed to initialize OBS encoder (try switching encoder in VRCResolver Live).";
        set_last_error(state.output, message);
        set_status_error(message.to_owned());
        return false;
    }

    let mode = capture_mode_for(state.audio_only, &state.config.loop_id);
    *state.segmenter.lock() = Segmenter::new(mode, AudioFormat::default());
    state.extra_loaded.store(false, Ordering::Release);
    state.segments_sent.store(0, Ordering::Release);
    state.total_bytes.store(0, Ordering::Release);
    state.dropped.store(0, Ordering::Release);
    state.peak_viewers.store(0, Ordering::Release);
    *state.publisher.lock() = Some(handle);
    state.active.store(true, Ordering::Release);

    let copied = copy_to_clipboard(&negotiated.public_url);
    save_live_url(&negotiated.public_url);
    obs_ffi::log_msg(
        LOG_INFO,
        &format!("stream started at {} kbps", negotiated.granted_kbps),
    );

    {
        let mut status = status_lock().lock();
        status.connecting = false;
        status.active = true;
        status.mode = state.config.mode;
        status.stream_url = negotiated.public_url.clone();
        status.requested_kbps = state.config.requested_kbps;
        status.granted_kbps = negotiated.granted_kbps;
        status.measured_kbps = 0;
        status.viewers = 0;
        status.peak_viewers = 0;
        status.segments_sent = 0;
        status.bytes_sent = 0;
        status.dropped_segments = 0;
        status.clamped = negotiated.clamped;
        status.last_error.clear();
        status.note = if negotiated.clamped {
            format!(
                "Live (limited to {} kbps){}",
                negotiated.granted_kbps,
                if copied { " - URL copied" } else { "" }
            )
        } else if copied {
            "Live - Stream URL copied to clipboard".to_owned()
        } else {
            "Live".to_owned()
        };
    }

    // SAFETY: Encoders and network publisher are ready; begin receiving encoded packets.
    let started = unsafe { (obs.output_begin_data_capture)(state.output, flags) };
    if !started {
        state.active.store(false, Ordering::Release);
        if let Some(publisher) = state.publisher.lock().take() {
            publisher.stop();
        }
        set_status_error("OBS failed to begin data capture.".to_owned());
        return false;
    }
    true
}

unsafe extern "C" fn stop_output(data: *mut c_void, _ts: u64) {
    if data.is_null() {
        return;
    }
    // SAFETY: data points to live OutputState owned by libobs until destroy_output.
    let state = unsafe { &*(data.cast::<OutputState>()) };
    let was_active = state.active.swap(false, Ordering::AcqRel);
    *state.output_ref.lock() = None;
    if let Some(obs) = obs_ffi::api() {
        // SAFETY: state.output is valid during stop_output.
        unsafe {
            (obs.output_end_data_capture)(state.output);
        }
    }
    let trailing = state.segmenter.lock().flush();
    if let Some(publisher) = state.publisher.lock().take() {
        if let Some(segment) = trailing {
            let byte_len = u64::try_from(segment.ts_bytes.len()).unwrap_or(0);
            let sent = publisher.try_send_segment(segment);
            record_segment_result(state, byte_len, sent);
        }
        publisher.stop();
    }
    let (segments, dropped, bytes, peak_viewers) = {
        let mut status = status_lock().lock();
        status.active = false;
        status.connecting = false;
        if status.last_error.is_empty() {
            status.note = "Stopped".to_owned();
        }
        let segments = state
            .segments_sent
            .load(Ordering::Acquire)
            .max(status.segments_sent);
        let dropped = state.dropped.load(Ordering::Acquire);
        let bytes = state.total_bytes.load(Ordering::Acquire);
        let peak_viewers = state
            .peak_viewers
            .load(Ordering::Acquire)
            .max(status.peak_viewers);
        (segments, dropped, bytes, peak_viewers)
    };
    if was_active {
        obs_ffi::log_msg(
            LOG_INFO,
            &format_stop_summary(segments, dropped, bytes, peak_viewers),
        );
    }
}

unsafe extern "C" fn encoded_packet(data: *mut c_void, packet: *mut EncoderPacket) {
    if data.is_null() || packet.is_null() {
        return;
    }
    // SAFETY: data and packet are valid pointers provided by libobs during active capture.
    let (state, pkt) = unsafe { (&*(data.cast::<OutputState>()), &*packet) };
    if !state.active.load(Ordering::Acquire) || pkt.data.is_null() || pkt.size == 0 {
        return;
    }
    load_encoder_headers(state);
    // SAFETY: pkt.data points to pkt.size readable bytes for the duration of encoded_packet.
    let bytes = unsafe { std::slice::from_raw_parts(pkt.data, pkt.size) };

    let ready = {
        let mut segmenter = state.segmenter.lock();
        match pkt.packet_type {
            ObsEncoderType::Video => segmenter.push_video(
                pkt.pts,
                pkt.dts,
                pkt.timebase_num,
                pkt.timebase_den,
                pkt.keyframe,
                bytes,
            ),
            ObsEncoderType::Audio => {
                segmenter.push_audio(pkt.pts, pkt.dts, pkt.timebase_num, pkt.timebase_den, bytes)
            }
        }
    };

    if let Some(segment) = ready {
        let byte_len = u64::try_from(segment.ts_bytes.len()).unwrap_or(0);
        let sent = state
            .publisher
            .lock()
            .as_ref()
            .is_some_and(|publisher| publisher.try_send_segment(segment));
        record_segment_result(state, byte_len, sent);
    }
}

unsafe extern "C" fn get_total_bytes(data: *mut c_void) -> u64 {
    if data.is_null() {
        return 0;
    }
    // SAFETY: data points to live OutputState.
    let state = unsafe { &*(data.cast::<OutputState>()) };
    state.total_bytes.load(Ordering::Acquire)
}

unsafe extern "C" fn get_dropped_frames(data: *mut c_void) -> c_int {
    if data.is_null() {
        return 0;
    }
    // SAFETY: data points to live OutputState.
    let state = unsafe { &*(data.cast::<OutputState>()) };
    c_int::try_from(state.dropped.load(Ordering::Acquire)).unwrap_or(c_int::MAX)
}

unsafe extern "C" fn get_congestion(_data: *mut c_void) -> c_float {
    0.0
}

static VIDEO_OUTPUT_INFO: ObsOutputInfo = ObsOutputInfo {
    id: c"vrcresolver_live_output".as_ptr(),
    flags: OBS_OUTPUT_AV | OBS_OUTPUT_ENCODED,
    get_name: Some(video_get_name),
    create: Some(create_video),
    destroy: Some(destroy_output),
    start: Some(start_output),
    stop: Some(stop_output),
    raw_video: None,
    raw_audio: None,
    encoded_packet: Some(encoded_packet),
    update: None,
    get_defaults: None,
    get_properties: None,
    unused1: None,
    get_total_bytes: Some(get_total_bytes),
    get_dropped_frames: Some(get_dropped_frames),
    type_data: std::ptr::null_mut(),
    free_type_data: None,
    get_congestion: Some(get_congestion),
    get_connect_time_ms: None,
    encoded_video_codecs: c"h264".as_ptr(),
    encoded_audio_codecs: c"aac".as_ptr(),
    raw_audio2: None,
    protocols: c"VRCRESOLVER".as_ptr(),
};

static AUDIO_OUTPUT_INFO: ObsOutputInfo = ObsOutputInfo {
    id: c"vrcresolver_audio_output".as_ptr(),
    flags: OBS_OUTPUT_AUDIO | OBS_OUTPUT_ENCODED,
    get_name: Some(audio_get_name),
    create: Some(create_audio),
    destroy: Some(destroy_output),
    start: Some(start_output),
    stop: Some(stop_output),
    raw_video: None,
    raw_audio: None,
    encoded_packet: Some(encoded_packet),
    update: None,
    get_defaults: None,
    get_properties: None,
    unused1: None,
    get_total_bytes: Some(get_total_bytes),
    get_dropped_frames: Some(get_dropped_frames),
    type_data: std::ptr::null_mut(),
    free_type_data: None,
    get_congestion: Some(get_congestion),
    get_connect_time_ms: None,
    encoded_video_codecs: std::ptr::null(),
    encoded_audio_codecs: c"aac".as_ptr(),
    raw_audio2: None,
    protocols: c"VRCRESOLVER".as_ptr(),
};

pub fn register_outputs() {
    let Some(obs) = obs_ffi::api() else {
        return;
    };
    let size = std::mem::size_of::<ObsOutputInfo>();
    // SAFETY: Static ObsOutputInfo descriptors match libobs 32.2.2 ABI and remain valid for process lifetime.
    unsafe {
        (obs.register_output_s)(&VIDEO_OUTPUT_INFO, size);
        (obs.register_output_s)(&AUDIO_OUTPUT_INFO, size);
    }
}
