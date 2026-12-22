use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::{BM_GETCHECK, CB_GETCURSEL, CB_SETCURSEL};

use crate::config::{PluginConfig, StreamModeChoice};
use crate::ui_layout::*;

pub(super) struct Bitrates {
    target: u32,
    minimum: u32,
}

impl Bitrates {
    pub(super) fn alternate(mode: StreamModeChoice) -> Self {
        if mode.is_audio_capture() {
            let video = PluginConfig::default();
            Self {
                target: video.requested_kbps,
                minimum: video.min_kbps,
            }
        } else {
            Self {
                target: 256,
                minimum: 96,
            }
        }
    }

    pub(super) fn switch(&mut self, config: &mut PluginConfig, mode: StreamModeChoice) {
        if config.mode.is_audio_capture() != mode.is_audio_capture() {
            std::mem::swap(&mut self.target, &mut config.requested_kbps);
            std::mem::swap(&mut self.minimum, &mut config.min_kbps);
        }
        config.mode = mode;
    }
}

pub(super) fn defaults(hwnd: HWND, mode: StreamModeChoice, encoders: &[(String, String)]) {
    let mut cfg = PluginConfig::default();
    Bitrates::alternate(cfg.mode).switch(&mut cfg, mode);
    show(hwnd, &cfg, encoders);
}

pub(super) fn show(hwnd: HWND, cfg: &PluginConfig, encoders: &[(String, String)]) {
    let video = cfg.mode == StreamModeChoice::Video;
    set_text(
        hwnd,
        ID_SETTINGS_TITLE,
        match cfg.mode {
            StreamModeChoice::Video => "Video settings",
            StreamModeChoice::LoopVideo => "Loop audio settings",
            StreamModeChoice::Audio => "Audio settings",
        },
    );
    set_text(hwnd, ID_REQ_KBPS_EDIT, &cfg.requested_kbps.to_string());
    set_text(hwnd, ID_MIN_KBPS_EDIT, &cfg.min_kbps.to_string());
    set_text(hwnd, ID_SERVER_EDIT, &cfg.server_url);
    set_checked(hwnd, ID_AUTO_STEP_CHECK, cfg.auto_step_down);
    let selected = encoders
        .iter()
        .position(|(id, _)| id == &cfg.encoder_id)
        .unwrap_or_default();
    send(child(hwnd, ID_ENCODER_COMBO), CB_SETCURSEL, selected);
    set_ctrl_enabled(hwnd, ID_ENCODER_COMBO, !encoders.is_empty());
    set_text(
        hwnd,
        ID_RATE_HINT,
        &format!(
            "{} bitrate range  ·  {} to {} kbps",
            if video { "Video" } else { "Audio" },
            super::status::number(cfg.mode.min_allowed_kbps()),
            super::status::number(cfg.mode.max_allowed_kbps())
        ),
    );
    set_text(hwnd, ID_SETTINGS_ERROR, "");
}

pub(super) struct InvalidField {
    pub(super) id: i32,
    pub(super) message: String,
}

pub(super) fn read(
    hwnd: HWND,
    cfg: &mut PluginConfig,
    encoders: &[(String, String)],
) -> Result<(), InvalidField> {
    let floor = cfg.mode.min_allowed_kbps();
    let bitrate = |id, name: &str, max| {
        text(child(hwnd, id))
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|rate| (floor..=max).contains(rate))
            .ok_or_else(|| InvalidField {
                id,
                message: format!(
                    "Set the {name} between {} and {} kbps.",
                    super::status::number(floor),
                    super::status::number(max)
                ),
            })
    };
    let target = bitrate(ID_REQ_KBPS_EDIT, "target", cfg.mode.max_allowed_kbps())?;
    let minimum = bitrate(ID_MIN_KBPS_EDIT, "minimum", target)?;
    let raw = text(child(hwnd, ID_SERVER_EDIT));
    let Some(server) = crate::config::server_address(&raw) else {
        return Err(InvalidField {
            id: ID_SERVER_EDIT,
            message: "Enter a server address like https://vrcresolver.com".to_owned(),
        });
    };
    if server != cfg.server_url {
        cfg.loop_id.clear();
        cfg.loop_summary.clear();
        cfg.server_url = server;
    }
    if cfg.mode == StreamModeChoice::Video
        && let Ok(index) = usize::try_from(send(child(hwnd, ID_ENCODER_COMBO), CB_GETCURSEL, 0))
        && let Some((id, _)) = encoders.get(index)
    {
        cfg.encoder_id.clone_from(id);
    }
    cfg.requested_kbps = target;
    cfg.min_kbps = minimum;
    cfg.auto_step_down = send(child(hwnd, ID_AUTO_STEP_CHECK), BM_GETCHECK, 0) != 0;
    Ok(())
}
