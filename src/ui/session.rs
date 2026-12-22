use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

use futures_util::FutureExt;
use tokio::task::JoinHandle;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Graphics::Gdi::{RDW_ALLCHILDREN, RDW_UPDATENOW, RedrawWindow};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::status::{self, Summary};
use super::theme::{self, Fonts, Tone};
use super::{controls, frame, settings};
use crate::config::{self, LiveStatus, LoopPresetChoice, PluginConfig, StreamModeChoice};
use crate::controller::{PendingStart, is_streaming, stop_stream};
use crate::loop_upload::{LoopUploadResponse, upload_loop_file};
use crate::obs_ffi;
use crate::protocol::{QuoteResponse, fetch_quote, runtime};
use crate::ui_layout::*;

type Task<Response> = JoinHandle<Result<Response, String>>;

fn completed<Response>(pending: &mut Option<Task<Response>>) -> Option<Result<Response, String>> {
    let result = pending.as_mut()?.now_or_never()?;
    *pending = None;
    Some(result.unwrap_or_else(|_| Err("Operation interrupted".to_owned())))
}

fn cancel<Response>(pending: &mut Option<Task<Response>>) {
    if let Some(task) = pending.take() {
        task.abort();
    }
}

pub(super) struct Window {
    pub(super) hwnd: HWND,
    pub(super) dpi: u32,
    fonts: Fonts,
    page: Page,
    cfg: PluginConfig,
    encoders: Vec<(String, String)>,
    rates: settings::Bitrates,
    starting: Option<PendingStart>,
    quote: Option<Task<QuoteResponse>>,
    upload: Option<Task<LoopUploadResponse>>,
    availability: Summary,
    last_summary: Option<Summary>,
    copy_feedback: Option<Instant>,
    last_action: Option<Instant>,
}

impl Drop for Window {
    fn drop(&mut self) {
        cancel(&mut self.quote);
        cancel(&mut self.upload);
    }
}

impl Window {
    pub(super) fn new(hwnd: HWND) -> Self {
        let cfg = config::load_config();
        let encoders = obs_ffi::list_h264_encoders();
        // SAFETY: The calling thread has just created this window.
        let dpi = frame::fit_dpi(hwnd, unsafe { GetDpiForWindow(hwnd) });
        let fonts = Fonts::new(dpi);
        populate_controls(hwnd, null_mut(), fonts.for_id(ID_URL_EDIT), &cfg, &encoders);
        controls::install(hwnd, &fonts, dpi);
        let window = Self {
            hwnd,
            dpi,
            fonts,
            page: Page::Stream,
            rates: settings::Bitrates::alternate(cfg.mode),
            cfg,
            encoders,
            starting: None,
            quote: None,
            upload: None,
            availability: Summary::new("", ""),
            last_summary: None,
            copy_feedback: None,
            last_action: None,
        };
        window.sync_loop();
        window.layout(None);
        window
    }

    fn layout(&self, origin: Option<windows_sys::Win32::Foundation::RECT>) {
        let height = arrange(self.hwnd, self.dpi, self.page, self.cfg.mode);
        frame::place(self.hwnd, self.dpi, height, origin);
    }

    pub(super) fn rescale(&mut self, dpi: u32, origin: windows_sys::Win32::Foundation::RECT) {
        self.dpi = frame::fit_dpi(self.hwnd, dpi);
        let fonts = Fonts::new(self.dpi);
        controls::install(self.hwnd, &fonts, self.dpi);
        self.fonts = fonts;
        self.layout(Some(origin));
        self.refresh();
    }

    fn select_page(&mut self, page: Page) {
        self.page = page;
        if page == Page::Settings {
            settings::show(self.hwnd, &self.cfg, &self.encoders);
        }
        self.layout(Some(frame::bounds(self.hwnd)));
        self.refresh();
        let first = match page {
            Page::Settings
                if self.cfg.mode == StreamModeChoice::Video && !self.encoders.is_empty() =>
            {
                ID_ENCODER_COMBO
            }
            Page::Settings => ID_REQ_KBPS_EDIT,
            Page::Stream => ID_SETTINGS,
        };
        controls::focus(self.hwnd, first);
    }

    pub(super) fn dismiss(&mut self) {
        if self.page == Page::Settings {
            self.select_page(Page::Stream);
        } else {
            self.close();
        }
    }

    pub(super) fn close(&mut self) {
        // SAFETY: Hiding the modeless window keeps the live output and children intact.
        unsafe { ShowWindow(self.hwnd, SW_HIDE) };
        if self.page == Page::Settings {
            self.select_page(Page::Stream);
        }
        if self.cfg.mode == StreamModeChoice::LoopVideo {
            config::save_config(&self.cfg);
        }
    }

    pub(super) fn check(&mut self) {
        cancel(&mut self.quote);
        let server = self.cfg.server_url.clone();
        let mode = self.cfg.mode;
        let loop_id = (mode == StreamModeChoice::LoopVideo && !self.cfg.loop_id.is_empty())
            .then(|| self.cfg.loop_id.clone());
        self.availability = Summary::new("Checking availability…", "");
        self.quote = Some(
            runtime().spawn(async move { fetch_quote(&server, mode, loop_id.as_deref()).await }),
        );
    }

    fn change_mode(&mut self, mode: StreamModeChoice) {
        if mode == self.cfg.mode {
            return;
        }
        cancel(&mut self.upload);
        self.rates.switch(&mut self.cfg, mode);
        self.sync_loop();
        self.layout(Some(frame::bounds(self.hwnd)));
        self.save_and_check();
    }

    fn save_and_check(&mut self) {
        config::save_config(&self.cfg);
        config::status_lock().lock().last_error.clear();
        self.check();
    }

    fn sync_loop(&self) {
        set_text(
            self.hwnd,
            ID_LOOP_STATUS_TEXT,
            status::loop_message(&self.cfg),
        );
    }

    fn reset_loop(&mut self, persist: bool) {
        cancel(&mut self.upload);
        let was_ready = !self.cfg.loop_id.is_empty();
        self.cfg.loop_id.clear();
        self.cfg.loop_summary.clear();
        self.sync_loop();
        if was_ready {
            self.save_and_check();
        } else if persist {
            config::save_config(&self.cfg);
        }
    }

    fn upload(&mut self) {
        if self.upload.is_some()
            || self.cfg.mode != StreamModeChoice::LoopVideo
            || self.cfg.loop_file_path.trim().is_empty()
        {
            return;
        }
        let server = self.cfg.server_url.clone();
        let path = self.cfg.loop_file_path.clone();
        let preset = self.cfg.loop_preset;
        set_text(
            self.hwnd,
            ID_LOOP_STATUS_TEXT,
            "Uploading and preparing your file…",
        );
        self.upload =
            Some(runtime().spawn(async move { upload_loop_file(&server, &path, preset).await }));
    }

    fn receive(&mut self) {
        if let Some(result) = self.starting.as_mut().and_then(PendingStart::finish) {
            self.starting = None;
            self.last_action = Some(Instant::now());
            if let Err(error) = result {
                config::set_status_error(error);
            }
        }
        if let Some(result) = completed(&mut self.quote) {
            self.availability = Summary::quote(result, &self.cfg);
        }
        if let Some(upload) = completed(&mut self.upload) {
            match upload {
                Ok(file) if !file.loop_id.trim().is_empty() => {
                    self.cfg.loop_summary = file.summary_line();
                    self.cfg.loop_id = file.loop_id;
                    self.sync_loop();
                    self.save_and_check();
                }
                Ok(_) => set_text(
                    self.hwnd,
                    ID_LOOP_STATUS_TEXT,
                    "The server couldn’t prepare the loop.",
                ),
                Err(error) => {
                    set_text(self.hwnd, ID_LOOP_STATUS_TEXT, status::upload_error(&error))
                }
            }
        }
    }

    fn show_summary(&mut self, summary: Summary) {
        if self.last_summary.as_ref() != Some(&summary) {
            theme::set_tone(self.hwnd, ID_STATUS_TEXT, summary.tone);
            set_text(self.hwnd, ID_STATUS_TEXT, &summary.title);
            set_text(self.hwnd, ID_QUOTE_TEXT, &summary.detail);
            self.last_summary = Some(summary);
        }
    }

    fn update_link(&mut self, status: &LiveStatus) {
        let link = status::link(status, self.cfg.low_latency_url);
        let ready = !link.is_empty();
        let hwnd = self.hwnd;
        let previous = text(child(hwnd, ID_URL_EDIT));
        if previous != link {
            set_text(hwnd, ID_URL_EDIT, link);
            let first = previous.is_empty() && ready;
            self.copy_feedback = (first && status.link_copied).then(Instant::now);
            set_text(
                hwnd,
                ID_COPY_URL_BTN,
                if self.copy_feedback.is_some() {
                    "Copied"
                } else {
                    "Copy link"
                },
            );
            set_text(
                hwnd,
                ID_URL_LABEL,
                if first && !status.link_copied {
                    "VRChat link (copy manually)"
                } else {
                    "VRChat link"
                },
            );
        }
        let main = self.page == Page::Stream;
        let can_cancel =
            self.upload.is_some() || self.starting.as_ref().is_some_and(PendingStart::can_cancel);
        set_text(
            hwnd,
            ID_CANCEL_PENDING,
            if self.upload.is_some() {
                "Cancel upload"
            } else {
                "Cancel connection"
            },
        );
        for (id, visible) in [
            (ID_URL_EDIT, main && ready),
            (ID_LINK_HINT, main && !ready),
            (ID_CHECK_ROOM_BTN, main && !ready && !can_cancel),
            (ID_CANCEL_PENDING, main && !ready && can_cancel),
            (ID_COPY_URL_BTN, main && ready),
        ] {
            let ctrl = child(hwnd, id);
            // SAFETY: Each pair of child controls shares a slot on the stream page.
            unsafe {
                if (GetWindowLongW(ctrl, GWL_STYLE).cast_unsigned() & WS_VISIBLE != 0) != visible {
                    ShowWindow(ctrl, if visible { SW_SHOWNA } else { SW_HIDE });
                }
            }
        }
        set_ctrl_enabled(hwnd, ID_COPY_URL_BTN, ready);
        if self
            .copy_feedback
            .is_some_and(|when| when.elapsed() >= Duration::from_millis(1600))
        {
            self.copy_feedback = None;
            set_text(hwnd, ID_COPY_URL_BTN, "Copy link");
            set_text(hwnd, ID_URL_LABEL, "VRChat link");
        }
    }

    pub(super) fn refresh(&mut self) {
        self.receive();
        let status = config::current_status();
        let streaming = status.active || is_streaming();
        let connecting = self.starting.is_some() || status.connecting;
        let locked = streaming || connecting;
        let uploading = self.upload.is_some();
        let pending_loop = status::needs_upload(&self.cfg);
        let missing_encoder = self.cfg.mode == StreamModeChoice::Video && self.encoders.is_empty();
        let hwnd = self.hwnd;
        let summary = if !status.last_error.is_empty() {
            Summary::failed(&status.last_error)
        } else if connecting {
            Summary::new("Connecting…", "")
        } else if status.active {
            Summary::live(&status)
        } else if streaming {
            Summary::new("Stopping…", "")
        } else if missing_encoder {
            Summary::problem(
                "No H.264 encoder found",
                "Choose Audio only or install an H.264 encoder in OBS.",
            )
        } else {
            self.availability.clone()
        };
        self.show_summary(summary);
        let have_file = !self.cfg.loop_file_path.trim().is_empty();
        let next = if pending_loop {
            if have_file {
                ID_LOOP_UPLOAD_BTN
            } else {
                ID_LOOP_BROWSE_BTN
            }
        } else {
            ID_START_STOP_BTN
        };
        for id in [ID_LOOP_UPLOAD_BTN, ID_LOOP_BROWSE_BTN, ID_START_STOP_BTN] {
            let tone = if streaming && id == ID_START_STOP_BTN {
                Tone::Alert
            } else if id == next {
                Tone::Primary
            } else {
                Tone::Plain
            };
            theme::set_tone(hwnd, id, tone);
        }
        self.update_link(&status);
        set_ctrl_enabled(hwnd, ID_LOW_LATENCY_CHECK, !connecting);
        for id in ID_MODE_BUTTONS {
            set_ctrl_enabled(hwnd, id, !locked);
        }
        for id in [
            ID_LOOP_PATH_EDIT,
            ID_LOOP_PRESET_COMBO,
            ID_LOOP_BROWSE_BTN,
            ID_SETTINGS,
        ] {
            set_ctrl_enabled(hwnd, id, !locked && !uploading);
        }
        set_ctrl_enabled(hwnd, ID_LOOP_UPLOAD_BTN, !locked && !uploading && have_file);
        set_text(
            hwnd,
            ID_LOOP_UPLOAD_BTN,
            if uploading { "Uploading…" } else { "Upload" },
        );
        set_ctrl_enabled(
            hwnd,
            ID_CHECK_ROOM_BTN,
            !locked && self.quote.is_none() && !uploading,
        );
        set_ctrl_enabled(
            hwnd,
            ID_START_STOP_BTN,
            !connecting && (streaming || (!missing_encoder && !pending_loop && !uploading)),
        );
        set_text(
            hwnd,
            ID_START_STOP_BTN,
            if streaming {
                "Stop stream"
            } else {
                "Start stream"
            },
        );
        if self.page == Page::Stream {
            controls::restore_focus(hwnd, next);
        }
    }

    fn toggle_stream(&mut self) {
        if self
            .last_action
            .is_some_and(|when| when.elapsed() < Duration::from_millis(450))
        {
            return;
        }
        let status = config::current_status();
        let streaming = status.active || is_streaming();
        if self.starting.is_some()
            || status.connecting
            || (!streaming && (status::needs_upload(&self.cfg) || self.upload.is_some()))
        {
            return;
        }
        set_ctrl_enabled(self.hwnd, ID_START_STOP_BTN, false);
        self.show_summary(Summary::new(
            if streaming {
                "Stopping…"
            } else {
                "Connecting…"
            },
            "",
        ));
        // SAFETY: Immediate repaint targets the window and its children before entering libobs.
        unsafe {
            RedrawWindow(
                self.hwnd,
                null(),
                null_mut(),
                RDW_UPDATENOW | RDW_ALLCHILDREN,
            )
        };
        if streaming {
            stop_stream();
        } else {
            config::status_lock().lock().last_error.clear();
            match PendingStart::begin(self.cfg.clone()) {
                Ok(pending) => self.starting = Some(pending),
                Err(error) => config::set_status_error(error),
            }
        }
        self.last_action = Some(Instant::now());
    }

    fn copy(&mut self) {
        let status = config::current_status();
        let link = status::link(&status, self.cfg.low_latency_url);
        if link.is_empty() {
            return;
        }
        let copied = config::copy_to_clipboard(link);
        set_text(
            self.hwnd,
            ID_COPY_URL_BTN,
            if copied { "Copied" } else { "Copy failed" },
        );
        set_text(
            self.hwnd,
            ID_URL_LABEL,
            if copied {
                "VRChat link"
            } else {
                "VRChat link (press Ctrl+C)"
            },
        );
        if !copied {
            controls::focus(self.hwnd, ID_URL_EDIT);
        }
        self.copy_feedback = Some(Instant::now());
    }

    pub(super) fn choose_file(&mut self, path: String) {
        set_text(self.hwnd, ID_LOOP_PATH_EDIT, &path);
        self.cfg.loop_file_path = path;
        self.reset_loop(true);
        self.refresh();
        controls::focus(self.hwnd, ID_LOOP_UPLOAD_BTN);
    }

    pub(super) fn command(&mut self, id: i32, code: u32) {
        let hwnd = self.hwnd;
        let ctrl = child(hwnd, id);
        match (id, code) {
            (ID_LOOP_PRESET_COMBO, CBN_SELCHANGE) => {
                self.cfg.loop_preset = match send(ctrl, CB_GETCURSEL, 0) {
                    1 => LoopPresetChoice::Balanced,
                    2 => LoopPresetChoice::Poster,
                    _ => LoopPresetChoice::Compact,
                };
                self.reset_loop(true);
            }
            (ID_LOOP_PATH_EDIT, EN_CHANGE) => {
                self.cfg.loop_file_path = text(ctrl);
                self.reset_loop(false);
            }
            (ID_LOOP_PATH_EDIT, EN_KILLFOCUS) => config::save_config(&self.cfg),
            (ID_MODE_VIDEO, BN_CLICKED) => self.change_mode(StreamModeChoice::Video),
            (ID_MODE_LOOP, BN_CLICKED) => self.change_mode(StreamModeChoice::LoopVideo),
            (ID_MODE_AUDIO, BN_CLICKED) => self.change_mode(StreamModeChoice::Audio),
            (ID_SETTINGS, BN_CLICKED) => self.select_page(Page::Settings),
            (ID_DEFAULTS, BN_CLICKED) => settings::defaults(hwnd, self.cfg.mode, &self.encoders),
            (ID_CANCEL, BN_CLICKED) => self.select_page(Page::Stream),
            (ID_SAVE, BN_CLICKED) => {
                let mut draft = self.cfg.clone();
                if let Err(invalid) = settings::read(hwnd, &mut draft, &self.encoders) {
                    set_text(hwnd, ID_SETTINGS_ERROR, &invalid.message);
                    controls::focus(hwnd, invalid.id);
                    return;
                }
                if config::try_save_config(&draft).is_err() {
                    set_text(
                        hwnd,
                        ID_SETTINGS_ERROR,
                        "Couldn’t save settings to the VRCResolver folder.",
                    );
                    return;
                }
                self.cfg = draft;
                self.sync_loop();
                config::status_lock().lock().last_error.clear();
                self.check();
                self.select_page(Page::Stream);
            }
            (ID_LOOP_UPLOAD_BTN, BN_CLICKED) => self.upload(),
            (ID_CANCEL_PENDING, BN_CLICKED) if self.starting.is_some() => {
                if let Some(pending) = &mut self.starting {
                    pending.cancel();
                }
            }
            (ID_CANCEL_PENDING, BN_CLICKED) => {
                cancel(&mut self.upload);
                set_text(hwnd, ID_LOOP_STATUS_TEXT, "Upload canceled.");
                self.refresh();
                controls::focus(hwnd, ID_LOOP_UPLOAD_BTN);
                return;
            }
            (ID_CHECK_ROOM_BTN, BN_CLICKED) => self.save_and_check(),
            (ID_START_STOP_BTN, BN_CLICKED) => self.toggle_stream(),
            (ID_REQ_KBPS_EDIT | ID_MIN_KBPS_EDIT | ID_SERVER_EDIT, EN_CHANGE) => {
                set_text(hwnd, ID_SETTINGS_ERROR, "");
                return;
            }
            (ID_LOW_LATENCY_CHECK, BN_CLICKED) => {
                self.cfg.low_latency_url = send(ctrl, BM_GETCHECK, 0) != 0;
                config::save_config(&self.cfg);
                let status = config::current_status();
                let link = status::link(&status, self.cfg.low_latency_url);
                if !link.is_empty() {
                    config::save_live_url(link);
                }
            }
            (ID_COPY_URL_BTN, BN_CLICKED) => self.copy(),
            _ => return,
        }
        self.refresh();
    }
}
