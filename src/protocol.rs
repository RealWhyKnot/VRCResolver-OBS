use std::sync::{Arc, OnceLock};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::runtime::{Builder, Runtime};
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use url::Url;

use crate::config::StreamModeChoice;
use crate::segmenter::ReadySegment;

pub const VRS1_MAGIC: &[u8; 4] = b"VRS1";
pub const VRS1_HEADER_LEN: usize = 36;
const VRS1_ID_LEN: usize = 24;
const FLAG_DISCONTINUITY: u8 = 1;
const SUBPROTOCOL: &str = "vrcresolver-v5";

static RUNTIME: OnceLock<Runtime> = OnceLock::new();

pub fn runtime() -> &'static Runtime {
    RUNTIME.get_or_init(|| {
        Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .thread_name("vrcr-obs-io")
            .build()
            .expect("failed to start streaming runtime")
    })
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct QuoteResponse {
    pub accepted: bool,
    pub reason: Option<String>,
    pub mode: String,
    pub min_kbps: u32,
    pub max_kbps: u32,
    pub recommended_kbps: u32,
    #[serde(default)]
    pub loop_video_kbps: u32,
    pub expected_viewers: u32,
    pub active_streams: usize,
    pub max_streams: usize,
    pub budget_source: String,
    pub network_level: String,
    pub memory_level: String,
    pub monthly_used_pct: Option<u8>,
    pub monthly_projected_pct: Option<u8>,
    pub remaining_bytes: Option<u64>,
    pub safe_sustained_kbps: Option<u64>,
    pub live_transmit_kbps: u64,
    pub link_kbps: Option<u64>,
    pub retry_after_seconds: Option<u32>,
}

impl QuoteResponse {
    pub fn summary_text(&self) -> String {
        let used = self
            .monthly_used_pct
            .map_or_else(|| "n/a".to_owned(), |pct| format!("{pct}%"));
        let proj = self
            .monthly_projected_pct
            .map_or_else(|| "n/a".to_owned(), |pct| format!("{pct}%"));
        let transmit_mbps =
            f64::from(u32::try_from(self.live_transmit_kbps).unwrap_or(u32::MAX)) / 1000.0;
        let loop_note = if self.loop_video_kbps > 0 {
            format!(" | Loop video: {} kbps", self.loop_video_kbps)
        } else {
            String::new()
        };
        if self.accepted {
            format!(
                "ACCEPTED ({}) | Max: {} kbps | Rec: {} kbps{loop_note} | Active: {}/{}\r\n\
                 Monthly cap: {} used ({} proj) | Live TX: {:.1} Mbps | Net: {} | Mem: {}",
                self.mode,
                self.max_kbps,
                self.recommended_kbps,
                self.active_streams,
                self.max_streams,
                used,
                proj,
                transmit_mbps,
                self.network_level,
                self.memory_level,
            )
        } else {
            let reason = self.reason.as_deref().unwrap_or("unavailable");
            let retry = self
                .retry_after_seconds
                .map_or_else(String::new, |sec| format!(" (retry in {sec}s)"));
            format!(
                "DENIED: {reason}{retry} | Active streams: {}/{}\r\n\
                 Monthly cap: {} used ({} projected) | Live server TX: {:.1} Mbps | Net: {} | Mem: {}",
                self.active_streams,
                self.max_streams,
                used,
                proj,
                transmit_mbps,
                self.network_level,
                self.memory_level,
            )
        }
    }
}

#[derive(Debug, Clone)]
pub struct NegotiateParams {
    pub server_url: String,
    pub mode: StreamModeChoice,
    pub requested_kbps: u32,
    pub min_kbps: u32,
    pub expected_viewers: u32,
    pub loop_id: Option<String>,
}

#[derive(Debug, Clone)]
pub struct NegotiatedStream {
    pub stream_id: String,
    pub key: String,
    pub public_url: String,
    pub granted_kbps: u32,
    pub min_kbps: u32,
    pub max_kbps: u32,
    pub clamped: bool,
}

#[derive(Debug, Clone)]
pub enum PublisherEvent {
    Ack {
        sequence: u64,
        viewers: u32,
        granted_kbps: u32,
        measured_kbps: u32,
    },
    CapUpdate {
        max_kbps: u32,
        viewers: u32,
        reason: String,
    },
    Error {
        message: String,
    },
    Reconnected,
    Closed,
}

pub fn encode_vrs1_frame(
    stream_id: &str,
    duration_ms: u32,
    has_discontinuity: bool,
    ts_payload: &[u8],
) -> Option<Vec<u8>> {
    if stream_id.len() != VRS1_ID_LEN {
        return None;
    }
    let mut frame = Vec::with_capacity(VRS1_HEADER_LEN + ts_payload.len());
    frame.extend_from_slice(VRS1_MAGIC);
    frame.extend_from_slice(stream_id.as_bytes());
    frame.extend_from_slice(&duration_ms.to_be_bytes());
    frame.push(if has_discontinuity {
        FLAG_DISCONTINUITY
    } else {
        0
    });
    frame.extend_from_slice(&[0u8; 3]);
    frame.extend_from_slice(ts_payload);
    Some(frame)
}

pub fn ws_url_from_base(server_url: &str) -> Result<String, String> {
    let mut parsed =
        Url::parse(server_url.trim()).map_err(|err| format!("invalid server URL: {err}"))?;
    let ws_scheme = match parsed.scheme() {
        "https" | "wss" => "wss",
        "http" | "ws" => "ws",
        other => return Err(format!("unsupported scheme: {other}")),
    };
    parsed
        .set_scheme(ws_scheme)
        .map_err(|()| "failed to switch URL to WebSocket scheme".to_owned())?;
    parsed.set_path("/mesh");
    parsed.set_query(None);
    parsed.set_fragment(None);
    Ok(parsed.to_string())
}

pub fn resolve_public_url(server_url: &str, relative_or_abs: &str) -> String {
    if relative_or_abs.starts_with("http://") || relative_or_abs.starts_with("https://") {
        return relative_or_abs.to_owned();
    }
    let base = server_url.trim().trim_end_matches('/');
    let path = if relative_or_abs.starts_with('/') {
        relative_or_abs.to_owned()
    } else {
        format!("/{relative_or_abs}")
    };
    format!("{base}{path}")
}

pub async fn fetch_quote(
    server_url: &str,
    mode: StreamModeChoice,
    expected_viewers: u32,
    loop_id: Option<&str>,
) -> Result<QuoteResponse, String> {
    let base = server_url.trim().trim_end_matches('/');
    let mut endpoint = format!(
        "{base}/api/stream/quote?mode={}&viewers={}",
        mode.as_str(),
        expected_viewers.clamp(1, 500)
    );
    if let Some(id) = loop_id.filter(|raw| !raw.trim().is_empty()) {
        endpoint.push_str("&loop_id=");
        endpoint.push_str(id.trim());
    }
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        .user_agent("VRCResolver-OBS/0.1")
        .build()
        .map_err(|err| format!("HTTP client error: {err}"))?;
    let response = client
        .get(&endpoint)
        .send()
        .await
        .map_err(|err| format!("quote request failed: {err}"))?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("server returned HTTP {}", status.as_u16()));
    }
    let text = response
        .text()
        .await
        .map_err(|err| format!("failed reading quote response: {err}"))?;
    serde_json::from_str::<QuoteResponse>(&text).map_err(|err| format!("invalid quote JSON: {err}"))
}

pub struct PublisherHandle {
    pub negotiated: NegotiatedStream,
    tx: mpsc::Sender<ReadySegment>,
    stop: Option<oneshot::Sender<()>>,
}

impl PublisherHandle {
    pub fn try_send_segment(&self, segment: ReadySegment) -> bool {
        self.tx.try_send(segment).is_ok()
    }

    pub fn stop(mut self) {
        if let Some(signal) = self.stop.take() {
            let _ = signal.send(());
        }
    }
}

async fn open_mesh_socket(
    ws_url: &str,
) -> Result<
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
    String,
> {
    let mut request = ws_url
        .into_client_request()
        .map_err(|err| format!("invalid WS request: {err}"))?;
    request.headers_mut().insert(
        "Sec-WebSocket-Protocol",
        HeaderValue::from_static(SUBPROTOCOL),
    );
    request.headers_mut().insert(
        "User-Agent",
        HeaderValue::from_static("VRCResolver-OBS/0.1"),
    );
    let connected = tokio::time::timeout(
        Duration::from_secs(5),
        tokio_tungstenite::connect_async(request),
    )
    .await
    .map_err(|_| "timed out connecting to server".to_owned())?
    .map_err(|err| format!("WebSocket connect failed: {err}"))?;
    Ok(connected.0)
}

fn format_start_error(value: &Value) -> String {
    let reason = value
        .get("reason")
        .and_then(Value::as_str)
        .unwrap_or("stream_rejected");
    match reason {
        "bitrate_unavailable" => {
            let suggested = value
                .get("suggested_kbps")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            format!("Bitrate request denied: server currently allows up to {suggested} kbps.")
        }
        "bandwidth_tight" => {
            "Server bandwidth is tight right now. Try Audio Only or a lower bitrate.".to_owned()
        }
        "memory_tight" => "Server memory is tight right now. Try again shortly.".to_owned(),
        "node_full" => "All stream slots are in use. Try again later.".to_owned(),
        "loop_not_found" => {
            "Uploaded loop visual expired or not found. Click 'Upload Visual' again.".to_owned()
        }
        other => format!("Server rejected stream: {other}"),
    }
}

pub async fn start_publisher(
    params: NegotiateParams,
    on_event: Arc<dyn Fn(PublisherEvent) + Send + Sync>,
) -> Result<PublisherHandle, String> {
    let ws_url = ws_url_from_base(&params.server_url)?;
    let mut socket = open_mesh_socket(&ws_url).await?;

    let mut start_msg = json!({
        "action": "stream_start",
        "id": "obs-start",
        "mode": params.mode.as_str(),
        "requested_kbps": params.requested_kbps,
        "min_kbps": params.min_kbps,
        "expected_viewers": params.expected_viewers,
    });
    if let Some(loop_id) = params.loop_id.as_deref().filter(|id| !id.is_empty())
        && let Some(map) = start_msg.as_object_mut()
    {
        map.insert("loop_id".to_owned(), json!(loop_id));
    }
    socket
        .send(Message::Text(start_msg.to_string().into()))
        .await
        .map_err(|err| format!("failed to send stream_start: {err}"))?;

    let ready = tokio::time::timeout(Duration::from_secs(5), async {
        while let Some(frame) = socket.next().await {
            let msg = frame.map_err(|err| format!("socket error during handshake: {err}"))?;
            let Message::Text(text) = msg else {
                continue;
            };
            let Ok(value) = serde_json::from_str::<Value>(&text) else {
                continue;
            };
            match value.get("action").and_then(Value::as_str) {
                Some("stream_ready") => return Ok(value),
                Some("stream_error") => return Err(format_start_error(&value)),
                _ => continue,
            }
        }
        Err("connection closed before stream_ready".to_owned())
    })
    .await
    .map_err(|_| "timed out waiting for stream_ready".to_owned())??;

    let stream_id = ready
        .get("stream_id")
        .and_then(Value::as_str)
        .ok_or_else(|| "missing stream_id in stream_ready".to_owned())?
        .to_owned();
    let key = ready
        .get("key")
        .and_then(Value::as_str)
        .ok_or_else(|| "missing key in stream_ready".to_owned())?
        .to_owned();
    let raw_url = ready
        .get("public_url")
        .and_then(Value::as_str)
        .ok_or_else(|| "missing public_url in stream_ready".to_owned())?;
    let granted_kbps = json_u32(&ready, "granted_kbps", params.requested_kbps);
    let min_kbps = json_u32(&ready, "min_kbps", params.min_kbps);
    let max_kbps = json_u32(&ready, "max_kbps", granted_kbps);
    let clamped = ready
        .get("clamped")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let negotiated = NegotiatedStream {
        stream_id: stream_id.clone(),
        key: key.clone(),
        public_url: resolve_public_url(&params.server_url, raw_url),
        granted_kbps,
        min_kbps,
        max_kbps,
        clamped,
    };

    let (tx, mut rx) = mpsc::channel::<ReadySegment>(6);
    let (stop_tx, mut stop_rx) = oneshot::channel::<()>();

    tokio::spawn(async move {
        let mut active_socket = Some(socket);
        let mut needs_discontinuity = false;

        loop {
            let Some(mut ws) = active_socket.take() else {
                match reconnect_stream(&ws_url, &stream_id, &key).await {
                    Ok(reopened) => {
                        needs_discontinuity = true;
                        on_event(PublisherEvent::Reconnected);
                        active_socket = Some(reopened);
                        continue;
                    }
                    Err(err) => {
                        on_event(PublisherEvent::Error { message: err });
                        break;
                    }
                }
            };

            loop {
                tokio::select! {
                    _ = &mut stop_rx => {
                        let stop_msg = json!({
                            "action": "stream_stop",
                            "id": "obs-stop",
                            "stream_id": stream_id,
                        });
                        let _ = ws.send(Message::Text(stop_msg.to_string().into())).await;
                        let _ = ws.close(None).await;
                        on_event(PublisherEvent::Closed);
                        return;
                    }
                    maybe_seg = rx.recv() => {
                        let Some(seg) = maybe_seg else {
                            let stop_msg = json!({
                                "action": "stream_stop",
                                "id": "obs-stop",
                                "stream_id": stream_id,
                            });
                            let _ = ws.send(Message::Text(stop_msg.to_string().into())).await;
                            let _ = ws.close(None).await;
                            on_event(PublisherEvent::Closed);
                            return;
                        };
                        if let Some(frame) = encode_vrs1_frame(
                            &stream_id,
                            seg.duration_ms,
                            needs_discontinuity,
                            &seg.ts_bytes,
                        ) {
                            needs_discontinuity = false;
                            if ws.send(Message::Binary(frame.into())).await.is_err() {
                                break;
                            }
                        }
                    }
                    incoming = ws.next() => {
                        match incoming {
                            Some(Ok(Message::Text(text))) => {
                                handle_server_text(&text, &on_event);
                            }
                            Some(Ok(Message::Ping(payload))) => {
                                if ws.send(Message::Pong(payload)).await.is_err() {
                                    break;
                                }
                            }
                            Some(Ok(Message::Close(_))) | None => {
                                break;
                            }
                            Some(Err(_)) => {
                                break;
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
        on_event(PublisherEvent::Closed);
    });

    Ok(PublisherHandle {
        negotiated,
        tx,
        stop: Some(stop_tx),
    })
}

async fn reconnect_stream(
    ws_url: &str,
    stream_id: &str,
    key: &str,
) -> Result<
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
    String,
> {
    for attempt in 0..4u64 {
        tokio::time::sleep(Duration::from_secs(1 + attempt * 2)).await;
        let Ok(mut ws) = open_mesh_socket(ws_url).await else {
            continue;
        };
        let resume = json!({
            "action": "stream_resume",
            "id": "obs-resume",
            "stream_id": stream_id,
            "key": key,
        });
        if ws
            .send(Message::Text(resume.to_string().into()))
            .await
            .is_err()
        {
            continue;
        }
        let ok = tokio::time::timeout(Duration::from_secs(6), async {
            while let Some(Ok(Message::Text(text))) = ws.next().await {
                if let Ok(value) = serde_json::from_str::<Value>(&text) {
                    match value.get("action").and_then(Value::as_str) {
                        Some("stream_ready") => return Ok(()),
                        Some("stream_error") => {
                            return Err("stream resume rejected by server".to_owned());
                        }
                        _ => {}
                    }
                }
            }
            Err("socket closed during resume".to_owned())
        })
        .await;
        if let Ok(Ok(())) = ok {
            return Ok(ws);
        }
    }
    Err("lost connection to server and resume failed".to_owned())
}

fn json_u32(value: &Value, key: &str, fallback: u32) -> u32 {
    value
        .get(key)
        .and_then(Value::as_u64)
        .and_then(|val| u32::try_from(val).ok())
        .unwrap_or(fallback)
}

fn handle_server_text(text: &str, on_event: &Arc<dyn Fn(PublisherEvent) + Send + Sync>) {
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return;
    };
    match value.get("action").and_then(Value::as_str) {
        Some("stream_ack") => {
            on_event(PublisherEvent::Ack {
                sequence: value.get("seq").and_then(Value::as_u64).unwrap_or(0),
                viewers: json_u32(&value, "viewers", 0),
                granted_kbps: json_u32(&value, "granted_kbps", 0),
                measured_kbps: json_u32(&value, "measured_kbps", 0),
            });
        }
        Some("stream_cap") => {
            let max_kbps = json_u32(&value, "max_kbps", 0);
            let viewers = json_u32(&value, "viewers", 0);
            let reason = value
                .get("reason")
                .and_then(Value::as_str)
                .unwrap_or("load")
                .to_owned();
            if max_kbps > 0 {
                on_event(PublisherEvent::CapUpdate {
                    max_kbps,
                    viewers,
                    reason,
                });
            }
        }
        Some("stream_error") => {
            on_event(PublisherEvent::Error {
                message: format_start_error(&value),
            });
        }
        _ => {}
    }
}
