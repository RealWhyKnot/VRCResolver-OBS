use std::ffi::c_void;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

use parking_lot::Mutex;
use windows_sys::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows_sys::Win32::Graphics::Gdi::{
    CreateFontW, CreateSolidBrush, DEFAULT_CHARSET, DEFAULT_PITCH, DeleteObject, FW_NORMAL, HBRUSH,
    HFONT, OUT_DEFAULT_PRECIS, SetBkColor, SetTextColor,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BM_GETCHECK, CB_GETCURSEL, CBN_SELCHANGE, CS_HREDRAW, CS_VREDRAW, CreateWindowExW,
    DefWindowProcW, DestroyWindow, GWLP_HINSTANCE, GetDlgItem, GetWindowLongPtrW,
    GetWindowTextLengthW, GetWindowTextW, IDC_ARROW, KillTimer, LoadCursorW, RegisterClassW,
    SW_HIDE, SW_SHOW, SendMessageW, SetForegroundWindow, SetTimer, SetWindowTextW, ShowWindow,
    WM_CLOSE, WM_COMMAND, WM_CTLCOLORBTN, WM_CTLCOLOREDIT, WM_CTLCOLORSTATIC, WM_DESTROY, WM_TIMER,
    WNDCLASSW, WS_CAPTION, WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU,
};

use crate::config::{
    LoopPresetChoice, PluginConfig, StreamModeChoice, copy_to_clipboard, load_config, save_config,
};
use crate::controller::{is_streaming, start_stream, stop_stream};
use crate::loop_upload::upload_loop_file;
use crate::obs_ffi;
use crate::output::current_status;
use crate::protocol::{fetch_quote, runtime};
use crate::ui_layout::{
    ID_AUTO_STEP_CHECK, ID_CHECK_ROOM_BTN, ID_COPY_URL_BTN, ID_ENCODER_COMBO, ID_LOOP_BROWSE_BTN,
    ID_LOOP_PATH_EDIT, ID_LOOP_PRESET_COMBO, ID_LOOP_STATUS_TEXT, ID_LOOP_UPLOAD_BTN,
    ID_LOW_LATENCY_CHECK, ID_MIN_KBPS_EDIT, ID_MODE_COMBO, ID_PATREON_BTN, ID_QUOTE_TEXT,
    ID_REQ_KBPS_EDIT, ID_SERVER_EDIT, ID_START_STOP_BTN, ID_STATUS_TEXT, ID_URL_EDIT, PATREON_URL,
    browse_loop_file, open_external_url, populate_controls, sync_mode_controls, wide,
};

const TIMER_REFRESH_ID: usize = 1;
const COLOR_BG: COLORREF = 0x0024_1F1E;
const COLOR_EDIT_BG: COLORREF = 0x0030_2A28;
const COLOR_TEXT: COLORREF = 0x00F0_ECEA;

struct LoopState {
    loop_id: String,
    summary: String,
}

struct UiGlobals {
    hwnd: AtomicIsize,
    font: AtomicIsize,
    bg_brush: AtomicIsize,
    edit_brush: AtomicIsize,
    action_busy: AtomicBool,
    upload_busy: AtomicBool,
    class_registered: Mutex<bool>,
    encoders: Mutex<Vec<(String, String)>>,
    pending_quote: Mutex<Option<String>>,
    pending_loop_msg: Mutex<Option<String>>,
    loop_state: Mutex<LoopState>,
    last_url_shown: Mutex<String>,
    last_status_shown: Mutex<String>,
}

static UI: OnceLock<UiGlobals> = OnceLock::new();

fn ui_globals() -> &'static UiGlobals {
    UI.get_or_init(|| UiGlobals {
        hwnd: AtomicIsize::new(0),
        font: AtomicIsize::new(0),
        bg_brush: AtomicIsize::new(0),
        edit_brush: AtomicIsize::new(0),
        action_busy: AtomicBool::new(false),
        upload_busy: AtomicBool::new(false),
        class_registered: Mutex::new(false),
        encoders: Mutex::new(Vec::new()),
        pending_quote: Mutex::new(None),
        pending_loop_msg: Mutex::new(None),
        loop_state: Mutex::new(LoopState {
            loop_id: String::new(),
            summary: String::new(),
        }),
        last_url_shown: Mutex::new(String::new()),
        last_status_shown: Mutex::new(String::new()),
    })
}

fn set_ctrl_text(hwnd: HWND, id: i32, text: &str) {
    // SAFETY: Valid parent window and dialog item id; UTF-16 buffer is NUL-terminated.
    unsafe {
        let ctrl = GetDlgItem(hwnd, id);
        if !ctrl.is_null() {
            let text_wide = wide(text);
            SetWindowTextW(ctrl, text_wide.as_ptr());
        }
    }
}

fn get_ctrl_text(hwnd: HWND, id: i32) -> String {
    // SAFETY: Valid parent window and dialog item id.
    unsafe {
        let ctrl = GetDlgItem(hwnd, id);
        if ctrl.is_null() {
            return String::new();
        }
        let len = GetWindowTextLengthW(ctrl);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; usize::try_from(len).unwrap_or(0) + 1];
        let copied = GetWindowTextW(
            ctrl,
            buf.as_mut_ptr(),
            i32::try_from(buf.len()).unwrap_or(0),
        );
        let count = usize::try_from(copied.max(0)).unwrap_or(0);
        String::from_utf16_lossy(&buf[..count])
    }
}

fn selected_mode(hwnd: HWND) -> StreamModeChoice {
    let idx = {
        // SAFETY: Valid dialog item id.
        unsafe { SendMessageW(GetDlgItem(hwnd, ID_MODE_COMBO), CB_GETCURSEL, 0, 0) }
    };
    match idx {
        1 => StreamModeChoice::LoopVideo,
        2 => StreamModeChoice::Audio,
        _ => StreamModeChoice::Video,
    }
}

fn selected_preset(hwnd: HWND) -> LoopPresetChoice {
    let idx = {
        // SAFETY: Valid dialog item id.
        unsafe { SendMessageW(GetDlgItem(hwnd, ID_LOOP_PRESET_COMBO), CB_GETCURSEL, 0, 0) }
    };
    match idx {
        1 => LoopPresetChoice::Balanced,
        2 => LoopPresetChoice::Poster,
        _ => LoopPresetChoice::Compact,
    }
}

fn read_form_config(hwnd: HWND) -> PluginConfig {
    let mode = selected_mode(hwnd);
    let enc_idx = {
        // SAFETY: Valid dialog item id.
        unsafe { SendMessageW(GetDlgItem(hwnd, ID_ENCODER_COMBO), CB_GETCURSEL, 0, 0) }
    };
    let encoder_id = usize::try_from(enc_idx)
        .ok()
        .and_then(|idx| {
            ui_globals()
                .encoders
                .lock()
                .get(idx)
                .map(|(id, _)| id.clone())
        })
        .unwrap_or_default();

    let requested_kbps = get_ctrl_text(hwnd, ID_REQ_KBPS_EDIT)
        .trim()
        .parse::<u32>()
        .unwrap_or(if mode.is_audio_capture() { 256 } else { 8_000 });
    let min_kbps = get_ctrl_text(hwnd, ID_MIN_KBPS_EDIT)
        .trim()
        .parse::<u32>()
        .unwrap_or(if mode.is_audio_capture() { 96 } else { 2_000 });
    let auto_step_down = {
        // SAFETY: Valid dialog item id.
        unsafe { SendMessageW(GetDlgItem(hwnd, ID_AUTO_STEP_CHECK), BM_GETCHECK, 0, 0) != 0 }
    };
    let low_latency_url = {
        // SAFETY: Valid dialog item id.
        unsafe { SendMessageW(GetDlgItem(hwnd, ID_LOW_LATENCY_CHECK), BM_GETCHECK, 0, 0) != 0 }
    };
    let loop_snapshot = ui_globals().loop_state.lock();
    let loop_id = loop_snapshot.loop_id.clone();
    let loop_summary = loop_snapshot.summary.clone();
    drop(loop_snapshot);

    PluginConfig {
        server_url: get_ctrl_text(hwnd, ID_SERVER_EDIT),
        mode,
        encoder_id,
        requested_kbps,
        min_kbps,
        audio_bitrate_kbps: 160,
        auto_step_down,
        low_latency_url,
        loop_file_path: get_ctrl_text(hwnd, ID_LOOP_PATH_EDIT),
        loop_preset: selected_preset(hwnd),
        loop_id,
        loop_summary,
    }
    .sanitized()
}

fn trigger_quote_fetch(hwnd: HWND) {
    let cfg = read_form_config(hwnd);
    save_config(&cfg);
    set_ctrl_text(hwnd, ID_QUOTE_TEXT, "Checking availability…");
    let loop_id = (cfg.mode == StreamModeChoice::LoopVideo && !cfg.loop_id.is_empty())
        .then(|| cfg.loop_id.clone());
    runtime().spawn(async move {
        let text = match fetch_quote(&cfg.server_url, cfg.mode, loop_id.as_deref()).await {
            Ok(quote) => quote.summary_text(),
            Err(err) => format!("Couldn’t check availability: {err}"),
        };
        *ui_globals().pending_quote.lock() = Some(text);
    });
}

fn trigger_loop_upload(hwnd: HWND) {
    let globals = ui_globals();
    if globals.upload_busy.swap(true, Ordering::AcqRel) {
        return;
    }
    let cfg = read_form_config(hwnd);
    save_config(&cfg);
    set_ctrl_text(
        hwnd,
        ID_LOOP_STATUS_TEXT,
        "Uploading and preparing loop visual",
    );
    runtime().spawn(async move {
        let result = upload_loop_file(&cfg.server_url, &cfg.loop_file_path, cfg.loop_preset).await;
        match result {
            Ok(uploaded) => {
                let summary = uploaded.summary_line();
                {
                    let mut state = ui_globals().loop_state.lock();
                    state.loop_id = uploaded.loop_id.clone();
                    state.summary = summary.clone();
                }
                let mut updated = cfg.clone();
                updated.loop_id = uploaded.loop_id.clone();
                updated.loop_summary = summary.clone();
                save_config(&updated);
                *ui_globals().pending_loop_msg.lock() = Some(summary);
                if let Ok(quote) = fetch_quote(
                    &cfg.server_url,
                    StreamModeChoice::LoopVideo,
                    Some(&uploaded.loop_id),
                )
                .await
                {
                    *ui_globals().pending_quote.lock() = Some(quote.summary_text());
                }
            }
            Err(err) => {
                *ui_globals().pending_loop_msg.lock() = Some(format!("Upload failed: {err}"));
            }
        }
        ui_globals().upload_busy.store(false, Ordering::Release);
    });
}

fn sync_mode_defaults(hwnd: HWND) {
    let mode = selected_mode(hwnd);
    sync_mode_controls(hwnd, mode);
    let cur_req = get_ctrl_text(hwnd, ID_REQ_KBPS_EDIT)
        .trim()
        .parse::<u32>()
        .unwrap_or(0);
    if mode.is_audio_capture() && cur_req > 320 {
        set_ctrl_text(hwnd, ID_REQ_KBPS_EDIT, "256");
        set_ctrl_text(hwnd, ID_MIN_KBPS_EDIT, "96");
    } else if !mode.is_audio_capture() && cur_req < 1_000 {
        set_ctrl_text(hwnd, ID_REQ_KBPS_EDIT, "8000");
        set_ctrl_text(hwnd, ID_MIN_KBPS_EDIT, "2000");
    }
}

fn refresh_status(hwnd: HWND) {
    if let Some(quote) = ui_globals().pending_quote.lock().take() {
        set_ctrl_text(hwnd, ID_QUOTE_TEXT, &quote);
    }
    if let Some(loop_msg) = ui_globals().pending_loop_msg.lock().take() {
        set_ctrl_text(hwnd, ID_LOOP_STATUS_TEXT, &loop_msg);
    }

    let status = current_status();
    let streaming = status.active || is_streaming();
    set_ctrl_text(
        hwnd,
        ID_START_STOP_BTN,
        if streaming {
            "Stop Stream"
        } else if status.connecting {
            "Connecting"
        } else {
            "Start VRCResolver Stream"
        },
    );

    let low_latency_checked = {
        // SAFETY: Valid dialog item id.
        unsafe { SendMessageW(GetDlgItem(hwnd, ID_LOW_LATENCY_CHECK), BM_GETCHECK, 0, 0) != 0 }
    };
    let display_url = status.preferred_url(low_latency_checked);
    if !display_url.is_empty() {
        let mut shown = ui_globals().last_url_shown.lock();
        if *shown != display_url {
            *shown = display_url.to_owned();
            drop(shown);
            set_ctrl_text(hwnd, ID_URL_EDIT, display_url);
        }
    }

    let mb = f64::from(u32::try_from(status.bytes_sent / 1_024).unwrap_or(u32::MAX)) / 1024.0;
    let summary = if !status.last_error.is_empty() {
        format!("Error: {}", status.last_error)
    } else if streaming {
        format!(
            "{}\r\nGranted: {} kbps | Measured: {} kbps | Viewers: {} | Segments: {} | Sent: {:.1} MB | Dropped: {}",
            status.note,
            status.granted_kbps,
            status.measured_kbps,
            status.viewers,
            status.segments_sent,
            mb,
            status.dropped_segments,
        )
    } else if !status.note.is_empty() {
        status.note
    } else {
        "Ready.".to_owned()
    };

    let mut last_summary = ui_globals().last_status_shown.lock();
    if *last_summary != summary {
        *last_summary = summary.clone();
        drop(last_summary);
        set_ctrl_text(hwnd, ID_STATUS_TEXT, &summary);
    }
}

fn reset_loop_state(hwnd: HWND, message: &str) {
    {
        let mut state = ui_globals().loop_state.lock();
        state.loop_id.clear();
        state.summary = message.to_owned();
    }
    set_ctrl_text(hwnd, ID_LOOP_STATUS_TEXT, message);
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_COMMAND => {
            let id = i32::from(u16::try_from(wparam & 0xffff).unwrap_or(0));
            let code = u32::try_from((wparam >> 16) & 0xffff).unwrap_or(0);
            match id {
                ID_MODE_COMBO if code == CBN_SELCHANGE => {
                    sync_mode_defaults(hwnd);
                    trigger_quote_fetch(hwnd);
                }
                ID_LOOP_BROWSE_BTN => {
                    if let Some(path) = browse_loop_file(hwnd) {
                        set_ctrl_text(hwnd, ID_LOOP_PATH_EDIT, &path);
                        reset_loop_state(hwnd, "Click Upload Visual to use this file.");
                    }
                }
                ID_LOOP_PRESET_COMBO if code == CBN_SELCHANGE => {
                    if !ui_globals().loop_state.lock().loop_id.is_empty() {
                        reset_loop_state(hwnd, "Click Upload Visual to apply the new quality.");
                    }
                }
                ID_LOOP_UPLOAD_BTN => trigger_loop_upload(hwnd),
                ID_CHECK_ROOM_BTN => trigger_quote_fetch(hwnd),
                ID_START_STOP_BTN => {
                    let globals = ui_globals();
                    if !globals.action_busy.swap(true, Ordering::AcqRel) {
                        if is_streaming() || current_status().active {
                            stop_stream();
                        } else {
                            let cfg = read_form_config(hwnd);
                            let _ = start_stream(cfg);
                        }
                        globals.action_busy.store(false, Ordering::Release);
                        refresh_status(hwnd);
                    }
                }
                ID_LOW_LATENCY_CHECK => {
                    let cfg = read_form_config(hwnd);
                    save_config(&cfg);
                    refresh_status(hwnd);
                }
                ID_COPY_URL_BTN => {
                    let url = get_ctrl_text(hwnd, ID_URL_EDIT);
                    if !url.is_empty() && copy_to_clipboard(&url) {
                        set_ctrl_text(hwnd, ID_STATUS_TEXT, "Copied stream URL to clipboard.");
                    }
                }
                ID_PATREON_BTN => open_external_url(hwnd, PATREON_URL),
                _ => {}
            }
            0
        }
        WM_TIMER => {
            refresh_status(hwnd);
            0
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
            let hdc = wparam as *mut c_void;
            // SAFETY: Win32 sends a valid HDC in wparam for WM_CTLCOLOR*.
            unsafe {
                SetTextColor(hdc, COLOR_TEXT);
                SetBkColor(hdc, COLOR_BG);
            }
            ui_globals().bg_brush.load(Ordering::Acquire) as LRESULT
        }
        WM_CTLCOLOREDIT => {
            let hdc = wparam as *mut c_void;
            // SAFETY: Win32 sends a valid HDC in wparam for WM_CTLCOLOREDIT.
            unsafe {
                SetTextColor(hdc, COLOR_TEXT);
                SetBkColor(hdc, COLOR_EDIT_BG);
            }
            ui_globals().edit_brush.load(Ordering::Acquire) as LRESULT
        }
        WM_CLOSE => {
            // SAFETY: Hide the tool window on close so background streaming continues undisturbed.
            unsafe {
                ShowWindow(hwnd, SW_HIDE);
            }
            0
        }
        WM_DESTROY => {
            // SAFETY: Clean up refresh timer on destroy.
            unsafe {
                KillTimer(hwnd, TIMER_REFRESH_ID);
            }
            ui_globals().hwnd.store(0, Ordering::Release);
            0
        }
        _ => {
            // SAFETY: Delegate unhandled messages to default Win32 window proc.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
    }
}

pub fn show_control_window() {
    let globals = ui_globals();
    let existing = globals.hwnd.load(Ordering::Acquire);
    if existing != 0 {
        let hwnd = existing as HWND;
        // SAFETY: Stored HWND is cleared in WM_DESTROY before becoming invalid.
        unsafe {
            ShowWindow(hwnd, SW_SHOW);
            SetForegroundWindow(hwnd);
        }
        trigger_quote_fetch(hwnd);
        return;
    }

    let owner = obs_ffi::api()
        .and_then(|obs| obs.frontend_get_main_window_handle)
        .map_or(std::ptr::null_mut(), |func| {
            // SAFETY: obs_frontend_get_main_window_handle returns the main OBS HWND on UI thread.
            unsafe { func() }
        });

    // SAFETY: Called on OBS main UI thread from Tools menu callback.
    unsafe {
        let hinst = if !owner.is_null() {
            GetWindowLongPtrW(owner, GWLP_HINSTANCE) as *mut c_void
        } else {
            GetModuleHandleW(std::ptr::null())
        };
        let bg_brush: HBRUSH = CreateSolidBrush(COLOR_BG);
        let edit_brush: HBRUSH = CreateSolidBrush(COLOR_EDIT_BG);
        let font: HFONT = CreateFontW(
            -15,
            0,
            0,
            0,
            FW_NORMAL as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            0,
            0,
            DEFAULT_PITCH as u32,
            wide("Segoe UI").as_ptr(),
        );
        globals.bg_brush.store(bg_brush as isize, Ordering::Release);
        globals
            .edit_brush
            .store(edit_brush as isize, Ordering::Release);
        globals.font.store(font as isize, Ordering::Release);

        let class_name = wide("VRCResolverObsLiveWindow");
        {
            let mut reg = globals.class_registered.lock();
            if !*reg {
                let wc = WNDCLASSW {
                    style: CS_HREDRAW | CS_VREDRAW,
                    lpfnWndProc: Some(wnd_proc),
                    cbClsExtra: 0,
                    cbWndExtra: 0,
                    hInstance: hinst,
                    hIcon: std::ptr::null_mut(),
                    hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
                    hbrBackground: bg_brush,
                    lpszMenuName: std::ptr::null(),
                    lpszClassName: class_name.as_ptr(),
                };
                RegisterClassW(&wc);
                *reg = true;
            }
        }

        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            wide("VRCResolver Live").as_ptr(),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX,
            120,
            100,
            546,
            730,
            owner,
            std::ptr::null_mut(),
            hinst,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            return;
        }
        let dark: i32 = 1;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            (&raw const dark).cast::<c_void>(),
            u32::try_from(std::mem::size_of::<i32>()).unwrap_or(4),
        );
        let cfg = load_config();
        {
            let mut state = globals.loop_state.lock();
            state.loop_id = cfg.loop_id.clone();
            state.summary = cfg.loop_summary.clone();
        }
        let encoders = obs_ffi::list_h264_encoders();
        *globals.encoders.lock() = encoders.clone();
        populate_controls(hwnd, hinst, font, &cfg, &encoders);
        globals.hwnd.store(hwnd as isize, Ordering::Release);
        SetTimer(hwnd, TIMER_REFRESH_ID, 400, None);
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        trigger_quote_fetch(hwnd);
        refresh_status(hwnd);
    }
}

pub fn destroy_control_window() {
    let globals = ui_globals();
    let raw = globals.hwnd.swap(0, Ordering::AcqRel);
    if raw != 0 {
        // SAFETY: Called during OBS shutdown on main UI thread.
        unsafe {
            DestroyWindow(raw as HWND);
        }
    }
    let font = globals.font.swap(0, Ordering::AcqRel);
    if font != 0 {
        // SAFETY: GDI font created in show_control_window is deleted once on shutdown.
        unsafe {
            DeleteObject(font as *mut c_void);
        }
    }
    let bg = globals.bg_brush.swap(0, Ordering::AcqRel);
    if bg != 0 {
        // SAFETY: GDI brush created in show_control_window is deleted once on shutdown.
        unsafe {
            DeleteObject(bg as *mut c_void);
        }
    }
    let edit = globals.edit_brush.swap(0, Ordering::AcqRel);
    if edit != 0 {
        // SAFETY: GDI brush created in show_control_window is deleted once on shutdown.
        unsafe {
            DeleteObject(edit as *mut c_void);
        }
    }
}
