use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::Controls::{EM_SETMARGINS, EM_SETSEL, WM_MOUSELEAVE};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::theme::{self, Fonts};
use crate::ui_layout::*;

pub(super) const REVEAL_FOCUS: u32 = WM_APP + 1;
pub(super) const DISMISS: u32 = WM_APP + 2;
const HOT: usize = 1;

pub(super) fn install(hwnd: HWND, fonts: &Fonts, dpi: u32) {
    // SAFETY: Children belong to this window, and the newly installed fonts outlive their use.
    unsafe {
        let mut ctrl = GetWindow(hwnd, GW_CHILD);
        while !ctrl.is_null() {
            let id = GetDlgCtrlID(ctrl);
            let font = fonts.for_id(id);
            SendMessageW(ctrl, WM_SETFONT, font.expose_provenance(), 0);
            if id == ID_DISCLAIMER_TEXT {
                send(
                    ctrl,
                    EM_SETMARGINS,
                    usize::try_from(EC_LEFTMARGIN | EC_RIGHTMARGIN).unwrap_or(3),
                );
            }
            if GetWindowLongW(ctrl, GWL_STYLE).cast_unsigned() & WS_TABSTOP != 0
                || ID_MODE_BUTTONS.contains(&id)
                || id == ID_LINK_HINT
            {
                SetWindowSubclass(
                    ctrl,
                    Some(control_proc),
                    0,
                    usize::try_from(dpi).unwrap_or(96) << 1,
                );
                if is_field(id) || id == ID_DISCLAIMER_TEXT {
                    SetWindowPos(
                        ctrl,
                        null_mut(),
                        0,
                        0,
                        0,
                        0,
                        SWP_FRAMECHANGED | SWP_NOZORDER | SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
            }
            ctrl = GetWindow(ctrl, GW_HWNDNEXT);
        }
    }
}

fn is_field(id: i32) -> bool {
    matches!(
        id,
        ID_SERVER_EDIT | ID_REQ_KBPS_EDIT | ID_MIN_KBPS_EDIT | ID_URL_EDIT | ID_LOOP_PATH_EDIT
    )
}

fn is_combo(id: i32) -> bool {
    matches!(id, ID_ENCODER_COMBO | ID_LOOP_PRESET_COMBO)
}

pub(super) fn available(ctrl: HWND) -> bool {
    // SAFETY: Only a visible, enabled control on the window thread can receive an action.
    !ctrl.is_null() && unsafe { IsWindowVisible(ctrl) != 0 && IsWindowEnabled(ctrl) != 0 }
}

pub(super) fn restore_focus(hwnd: HWND, next: i32) {
    // SAFETY: A pending action can hide or disable its focused button. Never activate a background window.
    unsafe {
        let current = GetFocus();
        if GetActiveWindow() != hwnd || !available(hwnd) || (current != hwnd && available(current))
        {
            return;
        }
    }
    if available(child(hwnd, ID_CANCEL_PENDING)) {
        focus(hwnd, ID_CANCEL_PENDING);
    } else {
        focus(hwnd, next);
    }
}

pub(super) fn focus(hwnd: HWND, id: i32) {
    let ctrl = child(hwnd, id);
    // SAFETY: Only a visible, enabled child on this thread receives focus.
    unsafe {
        if available(ctrl) {
            SetFocus(ctrl);
            if is_field(id) {
                SendMessageW(ctrl, EM_SETSEL, 0, -1);
            }
        }
    }
}

fn keyboard(ctrl: HWND, id: i32, key: u16) -> bool {
    // SAFETY: These are synchronous messages between controls on the same thread.
    unsafe {
        let parent = GetParent(ctrl);
        let dropped = is_combo(id) && send(ctrl, CB_GETDROPPEDSTATE, 0) != 0;
        match key {
            VK_TAB => {
                if dropped {
                    send(ctrl, CB_SHOWDROPDOWN, 0);
                }
                let backwards = GetKeyState(i32::from(VK_SHIFT)) < 0;
                let next = GetNextDlgTabItem(parent, ctrl, i32::from(backwards));
                if !next.is_null() {
                    focus(parent, GetDlgCtrlID(next));
                }
            }
            VK_ESCAPE if !dropped => {
                send(parent, DISMISS, 0);
            }
            VK_RETURN if !dropped => {
                if is_field(id) || is_combo(id) {
                    if IsWindowVisible(child(parent, ID_SAVE)) != 0 {
                        send(child(parent, ID_SAVE), BM_CLICK, 0);
                    }
                } else if id != ID_DISCLAIMER_TEXT {
                    send(ctrl, BM_CLICK, 0);
                }
            }
            VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_HOME | VK_END
                if ID_MODE_BUTTONS.contains(&id) =>
            {
                let current = ID_MODE_BUTTONS
                    .iter()
                    .position(|&button| button == id)
                    .unwrap_or(0);
                let count = ID_MODE_BUTTONS.len();
                let index = match key {
                    VK_HOME => 0,
                    VK_END => count - 1,
                    VK_LEFT | VK_UP => (current + count - 1) % count,
                    _ => (current + 1) % count,
                };
                let target = ID_MODE_BUTTONS[index];
                focus(parent, target);
                send(child(parent, target), BM_CLICK, 0);
            }
            _ => return false,
        }
    }
    true
}

fn padding(id: i32, height: i32, dpi: u32) -> (i32, i32) {
    if id == ID_DISCLAIMER_TEXT {
        return (scale(4, dpi), scale(4, dpi));
    }
    (scale(12, dpi), ((height - scale(20, dpi)) / 2).max(0))
}

fn paint_field(ctrl: HWND, dpi: u32, print_dc: HDC) {
    // SAFETY: A window DC is acquired and released here unless the synchronous caller supplied one.
    unsafe {
        let mut bounds = RECT::default();
        GetWindowRect(ctrl, &raw mut bounds);
        let rect = RECT {
            right: bounds.right - bounds.left,
            bottom: bounds.bottom - bounds.top,
            ..RECT::default()
        };
        let dc = if print_dc.is_null() {
            GetWindowDC(ctrl)
        } else {
            print_dc
        };
        let state = SaveDC(dc);
        let (side, top) = padding(GetDlgCtrlID(ctrl), rect.bottom, dpi);
        ExcludeClipRect(dc, side, top, rect.right - side, rect.bottom - top);
        theme::field_frame(ctrl, dc, rect, dpi);
        RestoreDC(dc, state);
        if print_dc.is_null() {
            ReleaseDC(ctrl, dc);
        }
    }
}

fn track(ctrl: HWND, data: usize, hot: bool) {
    if (data & HOT != 0) == hot {
        return;
    }
    // SAFETY: Only the ref data for this control's live subclass is changed.
    unsafe {
        if hot {
            let mut event = TRACKMOUSEEVENT {
                cbSize: u32::try_from(size_of::<TRACKMOUSEEVENT>()).unwrap_or_default(),
                dwFlags: TME_LEAVE,
                hwndTrack: ctrl,
                dwHoverTime: 0,
            };
            TrackMouseEvent(&raw mut event);
        }
        SetWindowSubclass(
            ctrl,
            Some(control_proc),
            0,
            (data & !HOT) | usize::from(hot),
        );
        InvalidateRect(ctrl, null(), 0);
    }
}

unsafe extern "system" fn control_proc(
    ctrl: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _subclass: usize,
    data: usize,
) -> LRESULT {
    let dpi = u32::try_from(data >> 1).unwrap_or(96);
    let hot = data & HOT != 0;
    // SAFETY: The subclass is installed on a live child, and is removed on its final message.
    unsafe {
        let id = GetDlgCtrlID(ctrl);
        let field = is_field(id) || id == ID_DISCLAIMER_TEXT;
        let custom = !field;
        let preview = matches!(id, ID_LOOP_PATH_EDIT | ID_URL_EDIT) && GetFocus() != ctrl;
        match msg {
            WM_KEYDOWN if wparam == usize::from(VK_RETURN) && lparam & (1 << 30) != 0 => return 0,
            WM_KEYDOWN if keyboard(ctrl, id, u16::try_from(wparam).unwrap_or(0)) => return 0,
            WM_CHAR if matches!(wparam, 9 | 13 | 27) => return 0,
            WM_MOUSEMOVE if custom => track(ctrl, data, true),
            WM_MOUSELEAVE if custom => track(ctrl, data, false),
            WM_NCCALCSIZE if field && lparam != 0 => {
                let rect =
                    &mut *std::ptr::with_exposed_provenance_mut::<RECT>(lparam.cast_unsigned());
                let (side, top) = padding(id, rect.bottom - rect.top, dpi);
                rect.left += side;
                rect.right -= side;
                rect.top += top;
                rect.bottom -= top;
                return 0;
            }
            WM_NCHITTEST if field => return isize::try_from(HTCLIENT).unwrap_or(1),
            WM_NCPAINT if field => {
                paint_field(ctrl, dpi, null_mut());
                return 0;
            }
            WM_PRINT if field => {
                let dc = std::ptr::with_exposed_provenance_mut(wparam);
                paint_field(ctrl, dpi, dc);
                if preview {
                    let mut area = theme::client(ctrl);
                    MapWindowPoints(ctrl, null_mut(), (&raw mut area).cast(), 2);
                    let full = super::frame::bounds(ctrl);
                    OffsetRect(&raw mut area, -full.left, -full.top);
                    theme::preview(ctrl, dc, area);
                    return 0;
                }
            }
            WM_ERASEBKGND if custom || preview => return 1,
            WM_PAINT | WM_PRINTCLIENT if preview => {
                let mut state = PAINTSTRUCT::default();
                let dc = if msg == WM_PAINT {
                    BeginPaint(ctrl, &raw mut state)
                } else {
                    std::ptr::with_exposed_provenance_mut(wparam)
                };
                theme::preview(ctrl, dc, theme::client(ctrl));
                if msg == WM_PAINT {
                    EndPaint(ctrl, &state);
                }
                return 0;
            }
            WM_PAINT if custom => {
                let mut state = PAINTSTRUCT::default();
                let dc = BeginPaint(ctrl, &raw mut state);
                theme::paint(ctrl, dc, dpi, hot);
                EndPaint(ctrl, &state);
                return 0;
            }
            WM_PRINT | WM_PRINTCLIENT if custom => {
                theme::paint(
                    ctrl,
                    std::ptr::with_exposed_provenance_mut(wparam),
                    dpi,
                    hot,
                );
                return 0;
            }
            WM_NCDESTROY => {
                RemoveWindowSubclass(ctrl, Some(control_proc), 0);
            }
            _ => {}
        }
        let result = DefSubclassProc(ctrl, msg, wparam, lparam);
        if matches!(
            msg,
            WM_SETFOCUS
                | WM_KILLFOCUS
                | WM_ENABLE
                | BM_SETCHECK
                | BM_SETSTATE
                | WM_LBUTTONDOWN
                | WM_LBUTTONUP
                | WM_SETTEXT
                | CB_SETCURSEL
                | WM_KEYUP
        ) {
            if field && matches!(msg, WM_SETFOCUS | WM_KILLFOCUS) {
                RedrawWindow(ctrl, null(), null_mut(), RDW_FRAME | RDW_INVALIDATE);
            } else if custom {
                InvalidateRect(ctrl, null(), 0);
            }
            if msg == WM_SETFOCUS {
                PostMessageW(GetParent(ctrl), REVEAL_FOCUS, 0, 0);
            }
        }
        result
    }
}
