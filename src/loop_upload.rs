use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::LoopPresetChoice;

const MAX_UPLOAD_BYTES: usize = 50 * 1024 * 1024;
const VRL1_MAGIC: &[u8; 4] = b"VRL1";

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct LoopUploadResponse {
    pub loop_id: String,
    pub preset: String,
    pub width: u32,
    pub height: u32,
    pub segment_count: usize,
    pub duration_ms: u64,
    pub total_bytes: usize,
    pub bitrate_kbps: u32,
    pub cached: bool,
}

impl LoopUploadResponse {
    pub fn summary_line(&self) -> String {
        let secs = f64::from(u32::try_from(self.duration_ms).unwrap_or(u32::MAX)) / 1000.0;
        let mb = f64::from(u32::try_from(self.total_bytes / 1_024).unwrap_or(u32::MAX)) / 1024.0;
        let saved_pct = 100u32.saturating_sub(
            self.bitrate_kbps
                .saturating_mul(100)
                .checked_div(8_000)
                .unwrap_or(100),
        );
        let tag = if self.cached { " (cached)" } else { "" };
        format!(
            "Ready{tag}: {}x{}, {:.1}s loop, {} kbps ({:.2} MB) - saves ~{}% vs 8 Mbps live video",
            self.width, self.height, secs, self.bitrate_kbps, mb, saved_pct
        )
    }
}

pub fn encode_vrl1_bundle(
    width: u16,
    height: u16,
    preset: LoopPresetChoice,
    segments: &[(u32, &[u8])],
) -> Vec<u8> {
    let payload_len: usize = segments.iter().map(|(_, data)| 8 + data.len()).sum();
    let mut out = Vec::with_capacity(12 + payload_len);
    out.extend_from_slice(VRL1_MAGIC);
    out.extend_from_slice(&width.to_be_bytes());
    out.extend_from_slice(&height.to_be_bytes());
    let count = u16::try_from(segments.len()).unwrap_or(u16::MAX);
    out.extend_from_slice(&count.to_be_bytes());
    out.push(preset.as_byte());
    out.push(0);
    for &(duration_ms, bytes) in segments {
        out.extend_from_slice(&duration_ms.to_be_bytes());
        let len = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(bytes);
    }
    out
}

pub async fn upload_loop_bytes(
    server_url: &str,
    body: Vec<u8>,
    ext: Option<&str>,
    preset: LoopPresetChoice,
) -> Result<LoopUploadResponse, String> {
    if body.is_empty() {
        return Err("selected file is empty".to_owned());
    }
    if body.len() > MAX_UPLOAD_BYTES {
        return Err("loop file exceeds 50 MiB limit".to_owned());
    }
    let is_vrl1 = body.len() >= 12 && &body[..4] == VRL1_MAGIC;
    let base = server_url.trim().trim_end_matches('/');
    let endpoint = if is_vrl1 {
        format!("{base}/api/stream/loop")
    } else {
        let ext_val = ext.unwrap_or("mp4");
        format!(
            "{base}/api/stream/loop?preset={}&ext={ext_val}",
            preset.as_str()
        )
    };
    let content_type = if is_vrl1 {
        "application/vnd.vrcresolver.loop"
    } else {
        "application/octet-stream"
    };
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(120))
        .user_agent("VRCResolver-OBS/0.1")
        .build()
        .map_err(|err| format!("HTTP client error: {err}"))?;
    let response = client
        .post(&endpoint)
        .header("Content-Type", content_type)
        .body(body)
        .send()
        .await
        .map_err(|err| format!("loop upload failed: {err}"))?;
    let status = response.status();
    let text = response
        .text()
        .await
        .map_err(|err| format!("failed reading upload response: {err}"))?;
    if !status.is_success() {
        let detail = serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|val| {
                val.get("detail")
                    .or_else(|| val.get("reason"))
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| format!("HTTP {}", status.as_u16()));
        return Err(format!("upload rejected: {detail}"));
    }
    serde_json::from_str::<LoopUploadResponse>(&text)
        .map_err(|err| format!("invalid loop response JSON: {err}"))
}

pub async fn upload_loop_file(
    server_url: &str,
    file_path: &str,
    preset: LoopPresetChoice,
) -> Result<LoopUploadResponse, String> {
    let trimmed = file_path.trim();
    if trimmed.is_empty() {
        return Err("choose a looping video or image file first".to_owned());
    }
    let path_owned = Path::new(trimmed).to_path_buf();
    let ext = path_owned
        .extension()
        .and_then(|raw| raw.to_str())
        .map(str::to_ascii_lowercase)
        .ok_or_else(|| "file must have an extension (.mp4, .webm, .gif, .png, .jpg)".to_owned())?;
    let bytes = tokio::task::spawn_blocking(move || {
        let meta = std::fs::metadata(&path_owned).map_err(|err| {
            format!(
                "could not check the size of '{}': {err}",
                path_owned.display()
            )
        })?;
        let max_u64 = u64::try_from(MAX_UPLOAD_BYTES).unwrap_or(u64::MAX);
        if meta.len() > max_u64 {
            return Err("loop file exceeds 50 MiB limit".to_owned());
        }
        std::fs::read(&path_owned)
            .map_err(|err| format!("could not read '{}': {err}", path_owned.display()))
    })
    .await
    .map_err(|err| format!("file read task failed: {err}"))??;
    upload_loop_bytes(server_url, bytes, Some(&ext), preset).await
}
