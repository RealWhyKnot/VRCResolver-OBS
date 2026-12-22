use std::ffi::c_void;

use crate::config::{PluginConfig, StreamModeChoice};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Graphics::Gdi::HFONT;
use windows_sys::Win32::System::SystemServices::SS_NOPREFIX;
use windows_sys::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, IsWindowEnabled};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub(crate) const ID_SERVER_EDIT: i32 = 101;
pub(crate) const ID_MODE_VIDEO: i32 = 102;
pub(crate) const ID_ENCODER_COMBO: i32 = 103;
pub(crate) const ID_LOOP_PATH_EDIT: i32 = 114;
pub(crate) const ID_LOOP_BROWSE_BTN: i32 = 115;
pub(crate) const ID_LOOP_PRESET_COMBO: i32 = 116;
pub(crate) const ID_LOOP_UPLOAD_BTN: i32 = 117;
pub(crate) const ID_LOOP_STATUS_TEXT: i32 = 118;
pub(crate) const ID_REQ_KBPS_EDIT: i32 = 104;
pub(crate) const ID_MIN_KBPS_EDIT: i32 = 105;
pub(crate) const ID_AUTO_STEP_CHECK: i32 = 107;
pub(crate) const ID_CHECK_ROOM_BTN: i32 = 108;
pub(crate) const ID_QUOTE_TEXT: i32 = 109;
pub(crate) const ID_START_STOP_BTN: i32 = 110;
pub(crate) const ID_COPY_URL_BTN: i32 = 111;
pub(crate) const ID_URL_EDIT: i32 = 112;
pub(crate) const ID_STATUS_TEXT: i32 = 113;
pub(crate) const ID_PATREON_BTN: i32 = 119;
pub(crate) const ID_DISCLAIMER_TEXT: i32 = 120;
pub(crate) const ID_LOW_LATENCY_CHECK: i32 = 121;

pub(crate) const ID_MODE_LOOP: i32 = 122;
pub(crate) const ID_MODE_AUDIO: i32 = 123;
pub(crate) const ID_SETTINGS: i32 = 124;
pub(crate) const ID_SAVE: i32 = 125;
pub(crate) const ID_CANCEL: i32 = 126;
pub(crate) const ID_SETTINGS_ERROR: i32 = 127;
pub(crate) const ID_TITLE: i32 = 128;
pub(crate) const ID_FILE_LABEL: i32 = 129;
pub(crate) const ID_QUALITY_LABEL: i32 = 130;
pub(crate) const ID_URL_LABEL: i32 = 131;
pub(crate) const ID_POLICY_LABEL: i32 = 132;
pub(crate) const ID_ENCODER_LABEL: i32 = 133;
pub(crate) const ID_TARGET_LABEL: i32 = 134;
pub(crate) const ID_MIN_LABEL: i32 = 135;
pub(crate) const ID_SERVER_LABEL: i32 = 136;
pub(crate) const ID_SETTINGS_TITLE: i32 = 137;
pub(crate) const ID_LINK_HINT: i32 = 138;
pub(crate) const ID_RULE: i32 = 139;
pub(crate) const ID_RATE_HINT: i32 = 140;
pub(crate) const ID_DEFAULTS: i32 = 141;
pub(crate) const ID_CANCEL_PENDING: i32 = 142;
pub(crate) const ID_MODE_BUTTONS: [i32; 3] = [ID_MODE_VIDEO, ID_MODE_LOOP, ID_MODE_AUDIO];

pub(crate) const PATREON_URL: &str = "https://www.patreon.com/RealWhyKnot";
pub(crate) const USAGE_DISCLAIMER: &str = "VRCResolver is for VRChat. Email contact@whyknot.dev before streaming elsewhere. When bandwidth runs low, heavy or unapproved streams may lose access first, only on affected services. Patreon helps cover costs. I’m more likely to grant exceptions to supporters who ask.";

pub(crate) fn open_external_url(hwnd: HWND, url: &str) {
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

pub(crate) fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

pub(crate) fn browse_loop_file(owner: HWND) -> Option<String> {
    let mut filter: Vec<u16> =
        "Videos & Posters (*.mp4;*.webm;*.mov;*.mkv;*.gif;*.png;*.jpg;*.webp)\0*.mp4;*.webm;*.mov;*.mkv;*.gif;*.png;*.jpg;*.jpeg;*.webp\0All Files (*.*)\0*.*\0\0"
            .encode_utf16()
            .collect();
    let mut file_buf = vec![0u16; 32768];
    let title = wide("Choose a video or image");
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

pub(crate) const WIDTH: i32 = 552;
const LEFT: i32 = 24;
const CONTENT: i32 = WIDTH - 2 * LEFT;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Page {
    Stream,
    Settings,
}

pub(crate) fn mode_button(mode: StreamModeChoice) -> i32 {
    match mode {
        StreamModeChoice::Video => ID_MODE_VIDEO,
        StreamModeChoice::LoopVideo => ID_MODE_LOOP,
        StreamModeChoice::Audio => ID_MODE_AUDIO,
    }
}

pub(crate) fn child(hwnd: HWND, id: i32) -> HWND {
    // SAFETY: The window and its children live on the calling UI thread.
    unsafe { GetDlgItem(hwnd, id) }
}

pub(crate) fn set_ctrl_enabled(hwnd: HWND, id: i32, enabled: bool) {
    let ctrl = child(hwnd, id);
    // SAFETY: Only change the state of a child of the current window.
    unsafe {
        if !ctrl.is_null() && (IsWindowEnabled(ctrl) != 0) != enabled {
            EnableWindow(ctrl, i32::from(enabled));
        }
    }
}

pub(crate) fn send(ctrl: HWND, message: u32, value: usize) -> isize {
    // SAFETY: This helper sends only synchronous, integer-only control messages.
    unsafe { SendMessageW(ctrl, message, value, 0) }
}

pub(crate) fn text(ctrl: HWND) -> String {
    // SAFETY: The live control is queried on its owner thread and the length includes room for NUL.
    unsafe {
        let capacity = GetWindowTextLengthW(ctrl).saturating_add(1);
        let mut buf = vec![0; usize::try_from(capacity).unwrap_or(1)];
        let copied = GetWindowTextW(ctrl, buf.as_mut_ptr(), capacity);
        String::from_utf16_lossy(&buf[..usize::try_from(copied).unwrap_or(0)])
    }
}

pub(crate) fn set_text(hwnd: HWND, id: i32, value: &str) {
    let ctrl = child(hwnd, id);
    if text(ctrl) != value {
        // SAFETY: The control synchronously copies a terminated UTF-16 string.
        unsafe { SetWindowTextW(ctrl, wide(value).as_ptr()) };
    }
}

pub(crate) fn set_checked(hwnd: HWND, id: i32, value: bool) {
    send(child(hwnd, id), BM_SETCHECK, usize::from(value));
}

pub(crate) fn scale(value: i32, dpi: u32) -> i32 {
    (value * i32::try_from(dpi).unwrap_or(96) + 48) / 96
}

struct Controls {
    parent: HWND,
    instance: *mut c_void,
    font: HFONT,
}

impl Controls {
    fn create(&self, id: i32, class: &str, label: &str, style: u32) -> HWND {
        let menu = std::ptr::without_provenance_mut(usize::try_from(id).unwrap_or(0));
        // SAFETY: The parent owns every child, and the font outlives the created controls.
        unsafe {
            let ctrl = CreateWindowExW(
                0,
                wide(class).as_ptr(),
                wide(label).as_ptr(),
                WS_CHILD | style,
                0,
                0,
                0,
                0,
                self.parent,
                menu,
                self.instance,
                std::ptr::null(),
            );
            SendMessageW(ctrl, WM_SETFONT, self.font.expose_provenance(), 0);
            ctrl
        }
    }

    fn label(&self, id: i32, label: &str) {
        let group = if matches!(
            id,
            ID_TITLE
                | ID_FILE_LABEL
                | ID_STATUS_TEXT
                | ID_URL_LABEL
                | ID_POLICY_LABEL
                | ID_SETTINGS_TITLE
        ) {
            WS_GROUP
        } else {
            0
        };
        self.create(id, "STATIC", label, SS_NOPREFIX | group);
    }

    fn button(&self, id: i32, label: &str) {
        self.create(id, "BUTTON", label, WS_TABSTOP);
    }

    fn checkbox(&self, id: i32, label: &str, checked: bool) {
        self.create(
            id,
            "BUTTON",
            label,
            WS_TABSTOP | BS_AUTOCHECKBOX.cast_unsigned(),
        );
        set_checked(self.parent, id, checked);
    }

    fn field(&self, id: i32, value: &str, style: i32) {
        self.create(
            id,
            "EDIT",
            value,
            WS_TABSTOP | (ES_AUTOHSCROLL | style).cast_unsigned(),
        );
    }

    fn combo(&self, id: i32, items: impl Iterator<Item = impl AsRef<str>>, selected: usize) {
        let ctrl = self.create(
            id,
            "COMBOBOX",
            "",
            WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST.cast_unsigned(),
        );
        for item in items {
            let utf16 = wide(item.as_ref());
            // SAFETY: This standard string combo copies the item before CB_ADDSTRING returns.
            unsafe {
                SendMessageW(
                    ctrl,
                    CB_ADDSTRING,
                    0,
                    utf16.as_ptr().expose_provenance().cast_signed(),
                )
            };
        }
        send(ctrl, CB_SETCURSEL, selected);
    }

    fn stream(&self, cfg: &PluginConfig) {
        self.label(ID_TITLE, "Stream to VRChat");
        self.button(ID_SETTINGS, "Settings");
        for (id, label) in [
            (ID_MODE_VIDEO, "Video + audio"),
            (ID_MODE_LOOP, "Loop + live audio"),
            (ID_MODE_AUDIO, "Audio only"),
        ] {
            let group = if id == ID_MODE_VIDEO { WS_GROUP } else { 0 };
            self.create(
                id,
                "BUTTON",
                label,
                group | BS_AUTORADIOBUTTON.cast_unsigned(),
            );
        }
        set_checked(self.parent, mode_button(cfg.mode), true);
        self.label(ID_FILE_LABEL, "Video or image");
        self.field(ID_LOOP_PATH_EDIT, &cfg.loop_file_path, 0);
        self.button(ID_LOOP_BROWSE_BTN, "Browse…");
        self.label(ID_QUALITY_LABEL, "Loop quality");
        let preset = [
            "Compact · 720p (~900 kbps)",
            "Balanced · 1080p (~1.8 Mbps)",
            "Still image (~150 kbps)",
        ];
        self.combo(
            ID_LOOP_PRESET_COMBO,
            preset.into_iter(),
            usize::from(cfg.loop_preset.as_byte()),
        );
        self.button(ID_LOOP_UPLOAD_BTN, "Upload");
        self.label(ID_LOOP_STATUS_TEXT, "");
        self.label(ID_STATUS_TEXT, "Checking availability…");
        self.label(ID_QUOTE_TEXT, "");
        self.button(ID_START_STOP_BTN, "Start stream");
        self.button(ID_CHECK_ROOM_BTN, "Check availability");
        self.button(ID_COPY_URL_BTN, "Copy link");
        self.button(ID_CANCEL_PENDING, "Cancel upload");
        self.label(ID_URL_LABEL, "VRChat link");
        self.checkbox(
            ID_LOW_LATENCY_CHECK,
            "Low latency (.ts)",
            cfg.low_latency_url,
        );
        self.field(ID_URL_EDIT, "", ES_READONLY);
        self.label(ID_LINK_HINT, "OBS copies this link when you go live.");
        self.label(ID_RULE, "");
        self.label(ID_POLICY_LABEL, "VRChat fair use");
        self.button(ID_PATREON_BTN, "Support on Patreon ↗");
        self.create(
            ID_DISCLAIMER_TEXT,
            "EDIT",
            USAGE_DISCLAIMER,
            WS_TABSTOP | (ES_MULTILINE | ES_READONLY).cast_unsigned(),
        );
        set_ctrl_enabled(self.parent, ID_COPY_URL_BTN, false);
    }

    fn settings(&self, cfg: &PluginConfig, encoders: &[(String, String)]) {
        self.label(ID_SETTINGS_TITLE, "Stream settings");
        self.button(ID_DEFAULTS, "Use defaults");
        self.label(ID_ENCODER_LABEL, "Video encoder");
        let selected = encoders
            .iter()
            .position(|(id, _)| id == &cfg.encoder_id)
            .unwrap_or_default();
        self.combo(
            ID_ENCODER_COMBO,
            encoders
                .iter()
                .map(|(_, label)| label.as_str())
                .chain(encoders.is_empty().then_some("No H.264 encoder found")),
            selected,
        );
        self.label(ID_TARGET_LABEL, "Target (kbps)");
        self.field(ID_REQ_KBPS_EDIT, "", ES_NUMBER);
        self.label(ID_MIN_LABEL, "Minimum (kbps)");
        self.field(ID_MIN_KBPS_EDIT, "", ES_NUMBER);
        self.checkbox(
            ID_AUTO_STEP_CHECK,
            "Adjust bitrate automatically",
            cfg.auto_step_down,
        );
        self.label(ID_RATE_HINT, "");
        self.label(ID_SERVER_LABEL, "Server URL");
        self.field(ID_SERVER_EDIT, &cfg.server_url, 0);
        self.label(ID_SETTINGS_ERROR, "");
        self.button(ID_CANCEL, "Cancel");
        self.button(ID_SAVE, "Save settings");
    }
}

pub(crate) fn populate_controls(
    hwnd: HWND,
    instance: *mut c_void,
    font: HFONT,
    cfg: &PluginConfig,
    encoders: &[(String, String)],
) {
    let controls = Controls {
        parent: hwnd,
        instance,
        font,
    };
    controls.stream(cfg);
    controls.settings(cfg, encoders);
    arrange(hwnd, 96, Page::Stream, cfg.mode);
}

pub(crate) fn arrange(hwnd: HWND, dpi: u32, page: Page, mode: StreamModeChoice) -> i32 {
    let main = page == Page::Stream;
    let looping = mode == StreamModeChoice::LoopVideo;
    let position = |id, show, [left, top, width, height]: [i32; 4]| {
        let ctrl = child(hwnd, id);
        // SAFETY: Each control is a child of hwnd, and placement never changes focus or tab order.
        unsafe {
            let extra = if matches!(id, ID_LOOP_PRESET_COMBO | ID_ENCODER_COMBO) {
                160
            } else {
                0
            };
            SetWindowPos(
                ctrl,
                std::ptr::null_mut(),
                scale(left, dpi),
                scale(top, dpi),
                scale(left + width, dpi) - scale(left, dpi),
                scale(top + height + extra, dpi) - scale(top, dpi),
                (if show { SWP_SHOWWINDOW } else { SWP_HIDEWINDOW })
                    | SWP_NOZORDER
                    | SWP_NOACTIVATE,
            );
            if extra > 0 {
                SendMessageW(
                    ctrl,
                    CB_SETITEMHEIGHT,
                    usize::MAX,
                    isize::try_from(scale(height, dpi) - 6).unwrap_or(30),
                );
            }
        }
    };
    position(ID_TITLE, main, [LEFT, 14, 360, 32]);
    position(ID_SETTINGS, main, [424, 12, 104, 36]);
    for (id, left) in ID_MODE_BUTTONS.into_iter().zip([LEFT, 196, 368]) {
        position(id, main, [left, 64, 160, 40]);
    }
    let show_loop = main && looping;
    position(ID_FILE_LABEL, show_loop, [LEFT, 128, 112, 24]);
    position(ID_LOOP_PATH_EDIT, show_loop, [144, 120, 276, 36]);
    position(ID_LOOP_BROWSE_BTN, show_loop, [428, 120, 100, 36]);
    position(ID_QUALITY_LABEL, show_loop, [LEFT, 172, 112, 24]);
    position(ID_LOOP_PRESET_COMBO, show_loop, [144, 164, 276, 36]);
    position(ID_LOOP_UPLOAD_BTN, show_loop, [428, 164, 100, 36]);
    position(ID_LOOP_STATUS_TEXT, show_loop, [LEFT, 208, CONTENT, 24]);

    let row = if looping { 240 } else { 120 };
    position(ID_STATUS_TEXT, main, [LEFT, row, CONTENT, 24]);
    position(ID_QUOTE_TEXT, main, [LEFT, row + 24, CONTENT, 44]);
    position(ID_START_STOP_BTN, main, [LEFT, row + 76, 280, 40]);
    for id in [ID_CHECK_ROOM_BTN, ID_COPY_URL_BTN, ID_CANCEL_PENDING] {
        position(
            id,
            main && id == ID_CHECK_ROOM_BTN,
            [316, row + 76, 212, 40],
        );
    }
    position(ID_URL_LABEL, main, [LEFT, row + 140, 240, 24]);
    position(
        ID_LOW_LATENCY_CHECK,
        main && !looping,
        [380, row + 132, 148, 36],
    );
    position(ID_URL_EDIT, false, [LEFT, row + 172, CONTENT, 36]);
    position(ID_LINK_HINT, main, [LEFT, row + 172, CONTENT, 36]);
    position(ID_RULE, main, [LEFT, row + 223, CONTENT, 1]);
    position(ID_POLICY_LABEL, main, [LEFT, row + 248, 264, 24]);
    position(ID_PATREON_BTN, main, [360, row + 240, 168, 36]);
    position(
        ID_DISCLAIMER_TEXT,
        main,
        [LEFT - 4, row + 276, CONTENT + 8, 88],
    );

    let video = mode == StreamModeChoice::Video;
    let top = if video { 112 } else { 64 };
    position(ID_SETTINGS_TITLE, !main, [LEFT, 18, 330, 32]);
    position(ID_DEFAULTS, !main, [392, 16, 136, 36]);
    for (show, label, field, row_top) in [
        (video, ID_ENCODER_LABEL, ID_ENCODER_COMBO, 64),
        (true, ID_TARGET_LABEL, ID_REQ_KBPS_EDIT, top),
        (true, ID_MIN_LABEL, ID_MIN_KBPS_EDIT, top + 48),
        (true, ID_SERVER_LABEL, ID_SERVER_EDIT, top + 176),
    ] {
        position(label, !main && show, [LEFT, row_top + 8, 144, 24]);
        position(field, !main && show, [184, row_top, 344, 36]);
    }
    position(ID_RATE_HINT, !main, [184, top + 92, 344, 24]);
    position(ID_AUTO_STEP_CHECK, !main, [184, top + 120, 344, 36]);
    position(ID_SETTINGS_ERROR, !main, [LEFT, top + 222, CONTENT, 44]);
    position(ID_CANCEL, !main, [272, top + 272, 104, 36]);
    position(ID_SAVE, !main, [388, top + 272, 140, 36]);
    if main { row + 376 } else { top + 332 }
}
