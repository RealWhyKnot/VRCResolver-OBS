use std::ffi::c_void;

use windows_sys::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows_sys::Win32::Graphics::Gdi::HFONT;
use windows_sys::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BM_SETCHECK, BS_AUTOCHECKBOX, BS_DEFPUSHBUTTON, BS_PUSHBUTTON, CB_ADDSTRING, CB_RESETCONTENT,
    CB_SETCURSEL, CBS_DROPDOWNLIST, CreateWindowExW, ES_AUTOHSCROLL, ES_MULTILINE, ES_NUMBER,
    ES_READONLY, GetDlgItem, HMENU, SW_SHOWNORMAL, SendMessageW, WM_SETFONT, WS_BORDER, WS_CHILD,
    WS_EX_CLIENTEDGE, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};

use crate::config::{LoopPresetChoice, PluginConfig, StreamModeChoice};

pub const ID_SERVER_EDIT: i32 = 101;
pub const ID_MODE_COMBO: i32 = 102;
pub const ID_ENCODER_COMBO: i32 = 103;
pub const ID_LOOP_PATH_EDIT: i32 = 114;
pub const ID_LOOP_BROWSE_BTN: i32 = 115;
pub const ID_LOOP_PRESET_COMBO: i32 = 116;
pub const ID_LOOP_UPLOAD_BTN: i32 = 117;
pub const ID_LOOP_STATUS_TEXT: i32 = 118;
pub const ID_REQ_KBPS_EDIT: i32 = 104;
pub const ID_MIN_KBPS_EDIT: i32 = 105;
pub const ID_VIEWERS_EDIT: i32 = 106;
pub const ID_AUTO_STEP_CHECK: i32 = 107;
pub const ID_CHECK_ROOM_BTN: i32 = 108;
pub const ID_QUOTE_TEXT: i32 = 109;
pub const ID_START_STOP_BTN: i32 = 110;
pub const ID_COPY_URL_BTN: i32 = 111;
pub const ID_URL_EDIT: i32 = 112;
pub const ID_STATUS_TEXT: i32 = 113;
pub const ID_PATREON_BTN: i32 = 119;
pub const ID_DISCLAIMER_TEXT: i32 = 120;

pub const PATREON_URL: &str = "https://www.patreon.com/RealWhyKnot";
pub const USAGE_DISCLAIMER: &str = "This plugin runs through VRCResolver, which is built for VRChat. Using it outside of VRChat is a gray area, so please reach out first (contact@whyknot.dev). When bandwidth spikes and cuts are needed, heavy usage or non-VRChat abuse is the first thing we revoke (only on affected services). If you support the project on Patreon and message me, I'm much more willing to grant exceptions for specific uses since you're helping pay the server bills.";

pub fn open_external_url(hwnd: HWND, url: &str) {
    let verb = wide("open");
    let target = wide(url);
    // SAFETY: Standard ShellExecuteW call with NUL-terminated UTF-16 verb and URL.
    unsafe {
        ShellExecuteW(
            hwnd,
            verb.as_ptr(),
            target.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        );
    }
}

pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn bits(raw: i32) -> u32 {
    u32::try_from(raw).unwrap_or(0)
}

fn apply_font(ctrl: HWND, font: HFONT) {
    if !ctrl.is_null() && !font.is_null() {
        // SAFETY: Valid child control and HFONT handle.
        unsafe {
            SendMessageW(ctrl, WM_SETFONT, font as WPARAM, 1);
        }
    }
}

struct UiBuilder {
    parent: HWND,
    hinst: *mut c_void,
    font: HFONT,
}

impl UiBuilder {
    fn child(
        &self,
        ex_style: u32,
        class: &str,
        text: &str,
        style: u32,
        rect: [i32; 4],
        id: Option<i32>,
    ) -> HWND {
        let cls = wide(class);
        let txt = wide(text);
        let menu = id.map_or(std::ptr::null_mut(), |val| val as isize as HMENU);
        // SAFETY: Standard Win32 child control creation under live parent HWND.
        unsafe {
            let ctrl = CreateWindowExW(
                ex_style,
                cls.as_ptr(),
                txt.as_ptr(),
                WS_CHILD | WS_VISIBLE | style,
                rect[0],
                rect[1],
                rect[2],
                rect[3],
                self.parent,
                menu,
                self.hinst,
                std::ptr::null(),
            );
            apply_font(ctrl, self.font);
            ctrl
        }
    }

    fn label(&self, text: &str, rect: [i32; 4]) {
        let _ = self.child(0, "STATIC", text, 0, rect, None);
    }

    fn edit(&self, id: i32, text: &str, style: u32, rect: [i32; 4]) {
        let _ = self.child(
            WS_EX_CLIENTEDGE,
            "EDIT",
            text,
            WS_TABSTOP | style,
            rect,
            Some(id),
        );
    }

    fn button(&self, id: i32, text: &str, style: i32, rect: [i32; 4]) {
        let _ = self.child(0, "BUTTON", text, WS_TABSTOP | bits(style), rect, Some(id));
    }

    fn combo(&self, id: i32, extra_style: u32, rect: [i32; 4], items: &[&str], selected: usize) {
        let ctrl = self.child(
            0,
            "COMBOBOX",
            "",
            WS_TABSTOP | bits(CBS_DROPDOWNLIST) | extra_style,
            rect,
            Some(id),
        );
        // SAFETY: Newly created COMBOBOX control accepts CB_ADDSTRING and CB_SETCURSEL.
        unsafe {
            SendMessageW(ctrl, CB_RESETCONTENT, 0, 0);
            for item in items {
                let text = wide(item);
                SendMessageW(ctrl, CB_ADDSTRING, 0, text.as_ptr() as LPARAM);
            }
            if !items.is_empty() {
                SendMessageW(ctrl, CB_SETCURSEL, selected, 0);
            }
        }
    }
}

pub fn set_ctrl_enabled(hwnd: HWND, id: i32, enabled: bool) {
    // SAFETY: Valid parent window and dialog item id.
    unsafe {
        let ctrl = GetDlgItem(hwnd, id);
        if !ctrl.is_null() {
            EnableWindow(ctrl, i32::from(enabled));
        }
    }
}

pub fn sync_mode_controls(hwnd: HWND, mode: StreamModeChoice) {
    set_ctrl_enabled(hwnd, ID_ENCODER_COMBO, mode == StreamModeChoice::Video);
    let loop_on = mode == StreamModeChoice::LoopVideo;
    set_ctrl_enabled(hwnd, ID_LOOP_PATH_EDIT, loop_on);
    set_ctrl_enabled(hwnd, ID_LOOP_BROWSE_BTN, loop_on);
    set_ctrl_enabled(hwnd, ID_LOOP_PRESET_COMBO, loop_on);
    set_ctrl_enabled(hwnd, ID_LOOP_UPLOAD_BTN, loop_on);
}

pub fn browse_loop_file(owner: HWND) -> Option<String> {
    let mut filter: Vec<u16> =
        "Videos & Posters (*.mp4;*.webm;*.mov;*.mkv;*.gif;*.png;*.jpg;*.webp)\0*.mp4;*.webm;*.mov;*.mkv;*.gif;*.png;*.jpg;*.jpeg;*.webp\0All Files (*.*)\0*.*\0\0"
            .encode_utf16()
            .collect();
    let mut file_buf = vec![0u16; 1024];
    let title = wide("Select Looping Video or Poster Image");
    let mut ofn: OPENFILENAMEW = OPENFILENAMEW {
        lStructSize: u32::try_from(std::mem::size_of::<OPENFILENAMEW>()).unwrap_or(0),
        hwndOwner: owner,
        hInstance: std::ptr::null_mut(),
        lpstrFilter: filter.as_mut_ptr(),
        lpstrCustomFilter: std::ptr::null_mut(),
        nMaxCustFilter: 0,
        nFilterIndex: 1,
        lpstrFile: file_buf.as_mut_ptr(),
        nMaxFile: u32::try_from(file_buf.len()).unwrap_or(0),
        lpstrFileTitle: std::ptr::null_mut(),
        nMaxFileTitle: 0,
        lpstrInitialDir: std::ptr::null(),
        lpstrTitle: title.as_ptr(),
        Flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        nFileOffset: 0,
        nFileExtension: 0,
        lpstrDefExt: std::ptr::null(),
        lCustData: 0,
        lpfnHook: None,
        lpTemplateName: std::ptr::null(),
        pvReserved: std::ptr::null_mut(),
        dwReserved: 0,
        FlagsEx: 0,
    };
    // SAFETY: OPENFILENAMEW fields and buffers remain valid for the synchronous dialog call.
    let ok = unsafe { GetOpenFileNameW(&mut ofn) };
    if ok == 0 {
        return None;
    }
    let nul = file_buf
        .iter()
        .position(|&ch| ch == 0)
        .unwrap_or(file_buf.len());
    let selected = String::from_utf16_lossy(&file_buf[..nul]);
    (!selected.is_empty()).then_some(selected)
}

pub fn populate_controls(
    hwnd: HWND,
    hinst: *mut c_void,
    font: HFONT,
    cfg: &PluginConfig,
    encoders: &[(String, String)],
) {
    let ui = UiBuilder {
        parent: hwnd,
        hinst,
        font,
    };

    ui.label("Server URL:", [16, 16, 120, 20]);
    ui.edit(
        ID_SERVER_EDIT,
        &cfg.server_url,
        bits(ES_AUTOHSCROLL),
        [140, 14, 374, 24],
    );

    ui.label("Stream Mode:", [16, 50, 120, 20]);
    let mode_sel = match cfg.mode {
        StreamModeChoice::Video => 0,
        StreamModeChoice::LoopVideo => 1,
        StreamModeChoice::Audio => 2,
    };
    ui.combo(
        ID_MODE_COMBO,
        0,
        [140, 46, 374, 150],
        &[
            "Video + Audio (H.264 + AAC, 1,000 - 20,000 kbps)",
            "Looping Video + Live Audio (Upload visual once, audio only)",
            "Audio Only (AAC + tiny black frame, 96 - 320 kbps)",
        ],
        mode_sel,
    );

    ui.label("Video Encoder:", [16, 84, 120, 20]);
    let enc_labels: Vec<String> = encoders
        .iter()
        .map(|(id, display)| format!("{display} ({id})"))
        .collect();
    let enc_refs: Vec<&str> = enc_labels.iter().map(String::as_str).collect();
    let enc_sel = encoders
        .iter()
        .position(|(id, _)| id == &cfg.encoder_id)
        .unwrap_or(0);
    ui.combo(
        ID_ENCODER_COMBO,
        WS_VSCROLL,
        [140, 80, 374, 180],
        &enc_refs,
        enc_sel,
    );

    ui.label("Loop Visual:", [16, 118, 120, 20]);
    ui.edit(
        ID_LOOP_PATH_EDIT,
        &cfg.loop_file_path,
        bits(ES_AUTOHSCROLL),
        [140, 114, 290, 24],
    );
    ui.button(
        ID_LOOP_BROWSE_BTN,
        "Browse...",
        BS_PUSHBUTTON,
        [436, 114, 78, 24],
    );

    ui.label("Loop Quality:", [16, 150, 120, 20]);
    let preset_sel = match cfg.loop_preset {
        LoopPresetChoice::Compact => 0,
        LoopPresetChoice::Balanced => 1,
        LoopPresetChoice::Poster => 2,
    };
    ui.combo(
        ID_LOOP_PRESET_COMBO,
        0,
        [140, 146, 246, 120],
        &[
            "Compact 720p ~900 kbps (Best Savings)",
            "Balanced 1080p ~1.8 Mbps",
            "Static Poster ~150 kbps (Still Frame)",
        ],
        preset_sel,
    );
    ui.button(
        ID_LOOP_UPLOAD_BTN,
        "Upload Visual",
        BS_PUSHBUTTON,
        [394, 146, 120, 24],
    );

    let loop_hint = if !cfg.loop_summary.is_empty() {
        cfg.loop_summary.as_str()
    } else {
        "Pick an MP4/WebM/GIF loop or PNG/JPG flyer, then click Upload Visual."
    };
    ui.edit(
        ID_LOOP_STATUS_TEXT,
        loop_hint,
        bits(ES_AUTOHSCROLL) | bits(ES_READONLY),
        [16, 176, 498, 22],
    );

    ui.label("Requested (kbps):", [16, 212, 120, 20]);
    ui.edit(
        ID_REQ_KBPS_EDIT,
        &cfg.requested_kbps.to_string(),
        bits(ES_NUMBER),
        [140, 208, 95, 24],
    );
    ui.label("Min (kbps):", [250, 212, 75, 20]);
    ui.edit(
        ID_MIN_KBPS_EDIT,
        &cfg.min_kbps.to_string(),
        bits(ES_NUMBER),
        [328, 208, 80, 24],
    );
    ui.label("Viewers:", [420, 212, 52, 20]);
    ui.edit(
        ID_VIEWERS_EDIT,
        &cfg.expected_viewers.to_string(),
        bits(ES_NUMBER),
        [474, 208, 40, 24],
    );

    let chk = ui.child(
        0,
        "BUTTON",
        "Auto-adjust bitrate live when server load or viewers change",
        WS_TABSTOP | bits(BS_AUTOCHECKBOX),
        [16, 244, 345, 24],
        Some(ID_AUTO_STEP_CHECK),
    );
    // SAFETY: Checkbox control accepts BM_SETCHECK.
    unsafe {
        SendMessageW(chk, BM_SETCHECK, usize::from(cfg.auto_step_down), 0);
    }
    ui.button(
        ID_CHECK_ROOM_BTN,
        "Check Server Room",
        BS_PUSHBUTTON,
        [374, 242, 140, 26],
    );

    ui.label("Server Headroom:", [16, 276, 200, 20]);
    ui.edit(
        ID_QUOTE_TEXT,
        "Click 'Check Server Room' to query live bandwidth and load headroom.",
        bits(ES_MULTILINE) | bits(ES_READONLY) | WS_BORDER,
        [16, 296, 498, 56],
    );

    ui.button(
        ID_START_STOP_BTN,
        "Start VRCResolver Stream",
        BS_DEFPUSHBUTTON,
        [16, 366, 340, 34],
    );
    ui.button(
        ID_COPY_URL_BTN,
        "Copy Stream URL",
        BS_PUSHBUTTON,
        [368, 366, 146, 34],
    );

    ui.label("VRChat Stream URL (.m3u8):", [16, 412, 260, 20]);
    ui.edit(
        ID_URL_EDIT,
        "",
        bits(ES_AUTOHSCROLL) | bits(ES_READONLY),
        [16, 432, 498, 24],
    );

    ui.label("Live Status:", [16, 468, 120, 20]);
    ui.edit(
        ID_STATUS_TEXT,
        "Ready.",
        bits(ES_MULTILINE) | bits(ES_READONLY) | WS_BORDER,
        [16, 488, 498, 66],
    );

    ui.label("VRChat Fair Use & Support:", [16, 566, 200, 20]);
    ui.button(
        ID_PATREON_BTN,
        "Support on Patreon",
        BS_PUSHBUTTON,
        [368, 562, 146, 24],
    );
    ui.edit(
        ID_DISCLAIMER_TEXT,
        USAGE_DISCLAIMER,
        bits(ES_MULTILINE) | bits(ES_READONLY) | WS_BORDER,
        [16, 590, 498, 92],
    );

    sync_mode_controls(hwnd, cfg.mode);
}
