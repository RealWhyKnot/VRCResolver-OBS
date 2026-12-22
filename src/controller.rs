use std::ffi::{CStr, CString};
use std::sync::OnceLock;

use parking_lot::Mutex;

use crate::config::{PluginConfig, StreamModeChoice, save_config};
use crate::obs_ffi::{self, LOG_ERROR, LOG_INFO, ObsData, ObsEncoder, ObsOutput};
use crate::output::{AUDIO_OUTPUT_ID, VIDEO_OUTPUT_ID, set_status_error};

struct ActiveSession {
    output: *mut ObsOutput,
    video_encoder: *mut ObsEncoder,
    audio_encoder: *mut ObsEncoder,
}

// SAFETY: The worker takes exclusive ownership of retained libobs references and returns them before UI access.
unsafe impl Send for ActiveSession {}

static SESSION: OnceLock<Mutex<Option<ActiveSession>>> = OnceLock::new();

fn session_lock() -> &'static Mutex<Option<ActiveSession>> {
    SESSION.get_or_init(|| Mutex::new(None))
}

fn release_session(session: &ActiveSession) {
    let Some(obs) = obs_ffi::api() else {
        return;
    };
    // SAFETY: Handles were created by obs_*_create in prepare and are released once here.
    unsafe {
        if !session.output.is_null() {
            if (obs.output_active)(session.output) {
                (obs.output_stop)(session.output);
            }
            (obs.output_release)(session.output);
        }
        if !session.video_encoder.is_null() {
            (obs.encoder_release)(session.video_encoder);
        }
        if !session.audio_encoder.is_null() {
            (obs.encoder_release)(session.audio_encoder);
        }
    }
}

pub fn is_streaming() -> bool {
    let Some(obs) = obs_ffi::api() else {
        return false;
    };
    let guard = session_lock().lock();
    let Some(active) = guard.as_ref() else {
        return false;
    };
    if active.output.is_null() {
        return false;
    }
    // SAFETY: active.output is retained while stored inside SESSION.
    let streaming = unsafe { (obs.output_active)(active.output) };
    drop(guard);
    streaming
}

pub fn stop_stream() {
    let old = session_lock().lock().take();
    if let Some(session) = old {
        drop(session);
        obs_ffi::log_msg(LOG_INFO, "stopped VRCResolver stream");
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoEncoderConfig {
    pub strings: Vec<(&'static CStr, &'static CStr)>,
    pub ints: Vec<(&'static CStr, i64)>,
    pub bools: Vec<(&'static CStr, bool)>,
}

pub fn video_encoder_config(encoder_id: &str, bitrate_kbps: u32) -> VideoEncoderConfig {
    let mut strings = vec![(c"rate_control", c"CBR"), (c"profile", c"main")];
    let ints = vec![
        (c"bitrate", i64::from(bitrate_kbps)),
        (c"keyint_sec", 1),
        (c"bf", 0),
        (c"bframes", 0),
    ];
    let bools = vec![(c"repeat_headers", true), (c"lookahead", false)];
    if encoder_id == "obs_x264" {
        strings.push((c"preset", c"veryfast"));
        strings.push((c"tune", c"zerolatency"));
        strings.push((c"x264opts", c"bframes=0:repeat-headers=1:aud=1"));
    }
    VideoEncoderConfig {
        strings,
        ints,
        bools,
    }
}

fn prepare(raw_config: PluginConfig) -> Result<ActiveSession, String> {
    let config = raw_config.sanitized();
    save_config(&config);
    stop_stream();

    if config.mode == StreamModeChoice::LoopVideo && config.loop_id.trim().is_empty() {
        let message = "Upload a video or image before starting the stream.".to_owned();
        set_status_error(message.clone());
        return Err(message);
    }

    let Some(obs) = obs_ffi::api() else {
        return Err("libobs API unavailable".to_owned());
    };

    let output_id = match config.mode {
        StreamModeChoice::Video => VIDEO_OUTPUT_ID,
        StreamModeChoice::LoopVideo | StreamModeChoice::Audio => AUDIO_OUTPUT_ID,
    };
    let c_output_id = CString::new(output_id).map_err(|err| format!("invalid output id: {err}"))?;
    let c_server = CString::new(config.server_url.as_str())
        .map_err(|err| format!("invalid server URL: {err}"))?;
    let c_loop_id = if config.mode == StreamModeChoice::LoopVideo {
        Some(CString::new(config.loop_id.trim()).map_err(|err| format!("invalid loop id: {err}"))?)
    } else {
        None
    };

    let selected = if config.mode == StreamModeChoice::Video {
        Some(choose_video_encoder(&config.encoder_id)?)
    } else {
        None
    };
    // SAFETY: Every created obs_data_t / encoder / output handle is checked and released on error.
    unsafe {
        let out_settings: *mut ObsData = (obs.data_create)();
        if out_settings.is_null() {
            return Err("obs_data_create failed".to_owned());
        }
        (obs.data_set_string)(out_settings, c"server_url".as_ptr(), c_server.as_ptr());
        (obs.data_set_int)(
            out_settings,
            c"requested_kbps".as_ptr(),
            i64::from(config.requested_kbps),
        );
        (obs.data_set_int)(
            out_settings,
            c"min_kbps".as_ptr(),
            i64::from(config.min_kbps),
        );
        (obs.data_set_bool)(
            out_settings,
            c"auto_step_down".as_ptr(),
            config.auto_step_down,
        );
        (obs.data_set_bool)(
            out_settings,
            c"low_latency_url".as_ptr(),
            config.low_latency_url,
        );
        if let Some(loop_cstr) = &c_loop_id {
            (obs.data_set_string)(out_settings, c"loop_id".as_ptr(), loop_cstr.as_ptr());
        }

        let output = (obs.output_create)(
            c_output_id.as_ptr(),
            c"vrcresolver_live".as_ptr(),
            out_settings,
            std::ptr::null_mut(),
        );
        (obs.data_release)(out_settings);
        if output.is_null() {
            return Err("Failed to create VRCResolver OBS output.".to_owned());
        }

        let mut session = ActiveSession {
            output,
            video_encoder: std::ptr::null_mut(),
            audio_encoder: std::ptr::null_mut(),
        };
        if let Some(chosen_enc) = selected {
            let c_enc_id = CString::new(chosen_enc.as_str())
                .map_err(|err| format!("invalid encoder id: {err}"))?;
            let encoder_cfg = video_encoder_config(&chosen_enc, config.requested_kbps);
            let video_settings = (obs.data_create)();
            if video_settings.is_null() {
                return Err("Couldn’t create OBS video settings.".to_owned());
            }
            for (key, value) in encoder_cfg.strings {
                (obs.data_set_string)(video_settings, key.as_ptr(), value.as_ptr());
            }
            for (key, value) in encoder_cfg.ints {
                (obs.data_set_int)(video_settings, key.as_ptr(), value);
            }
            for (key, value) in encoder_cfg.bools {
                (obs.data_set_bool)(video_settings, key.as_ptr(), value);
            }
            session.video_encoder = (obs.video_encoder_create)(
                c_enc_id.as_ptr(),
                c"vrcresolver_h264".as_ptr(),
                video_settings,
                std::ptr::null_mut(),
            );
            (obs.data_release)(video_settings);
            let video_encoder = session.video_encoder;
            if video_encoder.is_null() {
                return Err(format!("Failed to create video encoder '{chosen_enc}'."));
            }
            let video_ctx = (obs.get_video)();
            if video_ctx.is_null() {
                return Err("OBS video context is not active.".to_owned());
            }
            (obs.encoder_set_video)(video_encoder, video_ctx);
            (obs.output_set_video_encoder)(output, video_encoder);
        }

        let audio_bitrate = match config.mode {
            StreamModeChoice::Video => config.audio_bitrate_kbps,
            StreamModeChoice::LoopVideo | StreamModeChoice::Audio => {
                config.requested_kbps.clamp(96, 320)
            }
        };
        let audio_settings = (obs.data_create)();
        if audio_settings.is_null() {
            return Err("Couldn’t create OBS audio settings.".to_owned());
        }
        (obs.data_set_int)(
            audio_settings,
            c"bitrate".as_ptr(),
            i64::from(audio_bitrate),
        );
        session.audio_encoder = (obs.audio_encoder_create)(
            c"ffmpeg_aac".as_ptr(),
            c"vrcresolver_aac".as_ptr(),
            audio_settings,
            0,
            std::ptr::null_mut(),
        );
        (obs.data_release)(audio_settings);
        let audio_encoder = session.audio_encoder;
        if audio_encoder.is_null() {
            return Err("Failed to create OBS AAC audio encoder (ffmpeg_aac).".to_owned());
        }
        let audio_ctx = (obs.get_audio)();
        if audio_ctx.is_null() {
            return Err("OBS audio context is not active.".to_owned());
        }
        (obs.encoder_set_audio)(audio_encoder, audio_ctx);
        (obs.output_set_audio_encoder)(output, audio_encoder, 0);

        Ok(session)
    }
}

impl ActiveSession {
    fn start(self) -> Result<Self, String> {
        let obs = obs_ffi::api().ok_or("libobs API unavailable")?;
        // SAFETY: This session exclusively owns the retained output until startup returns.
        if unsafe { (obs.output_start)(self.output) } {
            return Ok(self);
        }
        let existing = crate::output::current_status().last_error;
        let message = if existing.is_empty() {
            "Failed to start VRCResolver output.".to_owned()
        } else {
            existing
        };
        Err(message)
    }
}

impl Drop for ActiveSession {
    fn drop(&mut self) {
        release_session(self);
    }
}

pub fn start_stream(config: PluginConfig) -> Result<(), String> {
    let session = prepare(config)?.start().inspect_err(|error| {
        obs_ffi::log_msg(LOG_ERROR, error);
        set_status_error(error.clone());
    })?;
    *session_lock().lock() = Some(session);
    Ok(())
}

pub(crate) struct PendingStart {
    worker: Option<std::thread::JoinHandle<Result<ActiveSession, String>>>,
    cancel: Option<tokio::sync::oneshot::Sender<()>>,
}

impl PendingStart {
    pub(crate) fn begin(config: PluginConfig) -> Result<Self, String> {
        let session = prepare(config)?;
        let (abort, signal) = tokio::sync::oneshot::channel();
        let worker = std::thread::Builder::new()
            .name("vrcr-obs-start".to_owned())
            .spawn(move || {
                crate::protocol::START_CANCEL.set(Some(signal));
                session.start()
            })
            .map_err(|error| format!("Couldn’t start the OBS connection ({error})."))?;
        Ok(Self {
            worker: Some(worker),
            cancel: Some(abort),
        })
    }

    pub(crate) fn cancel(&mut self) {
        if let Some(signal) = self.cancel.take() {
            let _ = signal.send(());
        }
    }

    pub(crate) fn can_cancel(&self) -> bool {
        self.cancel
            .as_ref()
            .is_some_and(|signal| !signal.is_closed())
    }

    pub(crate) fn finish(&mut self) -> Option<Result<(), String>> {
        if !self.worker.as_ref()?.is_finished() {
            return None;
        }
        let result = self
            .worker
            .take()?
            .join()
            .unwrap_or_else(|_| Err("Connection interrupted.".to_owned()));
        if self.cancel.is_none() {
            drop(result);
            return Some(Ok(()));
        }
        Some(result.map(|session| *session_lock().lock() = Some(session)))
    }
}

impl Drop for PendingStart {
    fn drop(&mut self) {
        self.cancel();
        if let Some(worker) = self.worker.take() {
            drop(worker.join());
        }
    }
}

fn choose_video_encoder(preferred: &str) -> Result<String, String> {
    let available = obs_ffi::list_h264_encoders();
    if !preferred.is_empty() && available.iter().any(|(id, _)| id == preferred) {
        return Ok(preferred.to_owned());
    }
    available
        .into_iter()
        .next()
        .map(|(id, _)| id)
        .ok_or_else(|| "No H.264 encoder found in OBS Studio.".to_owned())
}
