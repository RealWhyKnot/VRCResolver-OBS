use super::theme::Tone;
use crate::config::{LiveStatus, PluginConfig, StreamModeChoice};
use crate::protocol::QuoteResponse;
use std::fmt::Write;

pub(super) fn number(rate: u32) -> String {
    if rate < 1000 {
        rate.to_string()
    } else {
        format!("{},{:03}", number(rate / 1000), rate % 1000)
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Summary {
    pub(super) title: String,
    pub(super) detail: String,
    pub(super) tone: Tone,
}

impl Summary {
    pub(super) fn new(title: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            detail: detail.into(),
            tone: Tone::Plain,
        }
    }

    pub(super) fn problem(title: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            tone: Tone::Alert,
            ..Self::new(title, detail)
        }
    }

    pub(super) fn quote(result: Result<QuoteResponse, String>, cfg: &PluginConfig) -> Self {
        let quote = match result {
            Ok(quote) => quote,
            Err(error) => {
                let detail = if error.starts_with("server returned HTTP ") {
                    format!(
                        "Check the server URL in Settings ({}).",
                        error.trim_start_matches("server returned ")
                    )
                } else {
                    "Check your connection and the server URL in Settings.".to_owned()
                };
                return Self::problem("Couldn’t check availability", detail);
            }
        };
        if !quote.accepted {
            let title = match quote.reason.as_deref() {
                Some("node_full") => "All stream slots are in use",
                Some("bandwidth_tight") => "Not enough bandwidth",
                _ => "Server busy",
            };
            let detail = match quote.retry_after_seconds {
                Some(1) => "Try again in 1 second.".to_owned(),
                Some(seconds) if seconds > 0 => format!("Try again in {seconds} seconds."),
                _ if quote.reason.as_deref() == Some("bandwidth_tight")
                    && !cfg.mode.is_audio_capture() =>
                {
                    "Try audio only or lower the bitrate in Settings.".to_owned()
                }
                _ => "Try again in a moment.".to_owned(),
            };
            return Self::problem(title, detail);
        }
        let maximum = quote.max_kbps;
        if maximum < cfg.mode.min_allowed_kbps() {
            return Self::problem(
                "Not enough bandwidth",
                "Try again when bandwidth is available.",
            );
        }
        let recommended = quote.recommended_kbps;
        if cfg.min_kbps > maximum {
            return Self::problem(
                "Minimum bitrate too high",
                format!("Lower the minimum to {maximum} kbps or less in Settings."),
            );
        }
        let title = if needs_upload(cfg) {
            "Audio available".to_owned()
        } else if cfg.requested_kbps > maximum {
            format!("Limited to {maximum} kbps")
        } else {
            "Ready to stream".to_owned()
        };
        let mut detail = format!(
            "Recommended {} kbps  ·  Maximum {} kbps",
            number(recommended),
            number(maximum)
        );
        if quote.loop_video_kbps > 0 {
            let _ = write!(detail, "  ·  Loop {} kbps", number(quote.loop_video_kbps));
        }
        if cfg.requested_kbps != recommended && cfg.requested_kbps <= maximum {
            let _ = write!(
                detail,
                "\r\nYour target is {} kbps",
                number(cfg.requested_kbps)
            );
        }
        Self::new(title, detail)
    }

    pub(super) fn live(status: &LiveStatus) -> Self {
        let viewers = if status.viewers == 1 {
            "1 viewer".to_owned()
        } else {
            format!("{} viewers", status.viewers)
        };
        let note = if status.note.is_empty() {
            "Live"
        } else {
            &status.note
        };
        let title = format!("{note}  ·  {viewers}");
        let tenths = status.bytes_sent.saturating_mul(10) / 1_048_576;
        let limit = if status.clamped { "limit" } else { "allowed" };
        let detail = format!(
            "{} kbps sent  ·  {} kbps {limit}\r\n{} segments  ·  {} dropped  ·  {}.{} MiB sent",
            number(status.measured_kbps),
            number(status.granted_kbps),
            status.segments_sent,
            status.dropped_segments,
            tenths / 10,
            tenths % 10
        );
        Self {
            tone: Tone::Live,
            ..Self::new(title, detail)
        }
    }

    pub(super) fn failed(message: &str) -> Self {
        let detail = if message.contains("WebSocket")
            || message.contains("timed out")
            || message.contains("stream_ready")
        {
            "Check your connection and the server URL in Settings."
        } else if message.contains("H.264 encoder") {
            "Choose audio only or install an H.264 encoder in OBS."
        } else if message.len() > 116 {
            "Check the OBS log for details."
        } else {
            message
        };
        Self::problem("Stream error", detail)
    }
}

pub(super) fn loop_message(cfg: &PluginConfig) -> &str {
    if !cfg.loop_id.trim().is_empty() {
        if cfg.loop_summary.trim().is_empty() || cfg.loop_summary.chars().count() > 68 {
            "Loop ready"
        } else {
            &cfg.loop_summary
        }
    } else if cfg.loop_file_path.trim().is_empty() {
        "Choose a video or image up to 50 MiB."
    } else {
        "Upload this file before starting the stream."
    }
}

pub(super) fn upload_error(message: &str) -> &str {
    if message.contains("50 MiB") {
        "Choose a file of 50 MiB or less."
    } else if message.contains("empty") {
        "Choose a file that isn’t empty."
    } else if message.contains("could not") {
        "Can’t read the selected file."
    } else if message.contains("extension") {
        "Choose a video or image with a file extension."
    } else if message.contains("rejected") {
        "The server rejected this file."
    } else {
        "Check your connection and upload again."
    }
}

pub(super) fn link(status: &LiveStatus, low_latency: bool) -> &str {
    if status.active && !status.connecting && status.last_error.is_empty() {
        status.preferred_url(low_latency)
    } else {
        ""
    }
}

pub(super) fn needs_upload(cfg: &PluginConfig) -> bool {
    cfg.mode == StreamModeChoice::LoopVideo && cfg.loop_id.trim().is_empty()
}
