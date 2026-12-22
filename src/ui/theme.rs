use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetFocus, IsWindowEnabled};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::ui_layout::*;

const fn rgb(hex: u32) -> COLORREF {
    hex.swap_bytes() >> 8
}

pub(super) const BACKGROUND: COLORREF = rgb(0x1e1f24);
const FIELD: COLORREF = rgb(0x292c33);
const CONTROL: COLORREF = rgb(0x373b45);
const HOVER: COLORREF = rgb(0x454b57);
const PRESSED: COLORREF = rgb(0x2d313a);
const EDGE: COLORREF = rgb(0x535965);
const TEXT: COLORREF = rgb(0xf2f4f8);
const MUTED: COLORREF = rgb(0xb9c0cc);
const DISABLED: COLORREF = rgb(0x9aa3b2);
const ACCENT: COLORREF = rgb(0x86ceff);
const INK: COLORREF = rgb(0x0b2231);
const SELECTED: COLORREF = rgb(0x243d50);
const ERROR: COLORREF = rgb(0xffaaa7);
const FOCUS: COLORREF = rgb(0xc9eaff);

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(isize)]
pub(super) enum Tone {
    Plain,
    Primary,
    Alert,
    Live,
}

fn tone(ctrl: HWND) -> Tone {
    // SAFETY: The plugin owns GWLP_USERDATA on the standard children it created.
    match unsafe { GetWindowLongPtrW(ctrl, GWLP_USERDATA) } {
        1 => Tone::Primary,
        2 => Tone::Alert,
        3 => Tone::Live,
        _ => Tone::Plain,
    }
}

pub(super) fn set_tone(hwnd: HWND, id: i32, value: Tone) {
    let ctrl = child(hwnd, id);
    if tone(ctrl) == value {
        return;
    }
    let code = match value {
        Tone::Plain => 0,
        Tone::Primary => 1,
        Tone::Alert => 2,
        Tone::Live => 3,
    };
    // SAFETY: These controls use the application data slot only for their current color treatment.
    unsafe {
        SetWindowLongPtrW(ctrl, GWLP_USERDATA, code);
        InvalidateRect(ctrl, std::ptr::null(), 1);
    }
}

pub(super) struct Fonts {
    body: HFONT,
    strong: HFONT,
    title: HFONT,
    small: HFONT,
}

impl Fonts {
    pub(super) fn new(dpi: u32) -> Self {
        let font = |size, weight: u32| {
            // SAFETY: GDI copies the terminated face name and returns an owned font.
            unsafe {
                CreateFontW(
                    -scale(size, dpi),
                    0,
                    0,
                    0,
                    weight.cast_signed(),
                    0,
                    0,
                    0,
                    u32::from(DEFAULT_CHARSET),
                    u32::from(OUT_DEFAULT_PRECIS),
                    0,
                    u32::from(CLEARTYPE_QUALITY),
                    u32::from(DEFAULT_PITCH),
                    wide("Segoe UI").as_ptr(),
                )
            }
        };
        Self {
            body: font(15, FW_NORMAL),
            strong: font(15, FW_SEMIBOLD),
            title: font(21, FW_SEMIBOLD),
            small: font(13, FW_NORMAL),
        }
    }

    pub(super) fn for_id(&self, id: i32) -> HFONT {
        match id {
            ID_TITLE | ID_SETTINGS_TITLE => self.title,
            ID_STATUS_TEXT | ID_START_STOP_BTN | ID_URL_LABEL | ID_POLICY_LABEL | ID_SAVE => {
                self.strong
            }
            ID_DISCLAIMER_TEXT | ID_LOOP_STATUS_TEXT | ID_RATE_HINT | ID_PATREON_BTN => self.small,
            _ => self.body,
        }
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        for font in [self.body, self.strong, self.title, self.small] {
            if !font.is_null() {
                // SAFETY: Fonts are owned by this set and no longer assigned to any control.
                unsafe { DeleteObject(font) };
            }
        }
    }
}

pub(super) fn client(hwnd: HWND) -> RECT {
    let mut rect = RECT::default();
    // SAFETY: The current window's client bounds are written into a local RECT.
    unsafe { GetClientRect(hwnd, &raw mut rect) };
    rect
}

pub(super) fn fill(dc: HDC, rect: &RECT, color: COLORREF) {
    // SAFETY: The caller owns the drawing context for this paint operation.
    unsafe {
        SetDCBrushColor(dc, color);
        FillRect(dc, rect, GetStockObject(DC_BRUSH));
    }
}

pub(super) fn control_colors(msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let dc = std::ptr::with_exposed_provenance_mut(wparam);
    let ctrl = std::ptr::with_exposed_provenance_mut(lparam.cast_unsigned());
    // SAFETY: WM_CTLCOLOR messages supply the live control and its drawing context.
    unsafe {
        let id = GetDlgCtrlID(ctrl);
        let bg = match id {
            ID_RULE => CONTROL,
            ID_SERVER_EDIT | ID_MIN_KBPS_EDIT | ID_REQ_KBPS_EDIT | ID_LOOP_PATH_EDIT
            | ID_URL_EDIT => FIELD,
            _ if msg == WM_CTLCOLORLISTBOX => CONTROL,
            _ => BACKGROUND,
        };
        let fg = match id {
            ID_LOOP_STATUS_TEXT | ID_DISCLAIMER_TEXT | ID_RATE_HINT | ID_QUOTE_TEXT => MUTED,
            ID_SETTINGS_ERROR => ERROR,
            ID_STATUS_TEXT if tone(ctrl) == Tone::Alert => ERROR,
            ID_STATUS_TEXT if tone(ctrl) == Tone::Live => rgb(0x87e2bc),
            _ => TEXT,
        };
        SetTextColor(dc, fg);
        SetBkColor(dc, bg);
        SetDCBrushColor(dc, bg);
        GetStockObject(DC_BRUSH).expose_provenance().cast_signed()
    }
}

fn inset(rect: RECT, gap: i32) -> RECT {
    RECT {
        left: rect.left + gap,
        top: rect.top + gap,
        right: rect.right - gap,
        bottom: rect.bottom - gap,
    }
}

fn rounded(dc: HDC, rect: RECT, radius: i32, color: COLORREF) {
    // SAFETY: Stock objects belong to GDI and are restored before returning the DC.
    unsafe {
        let pen = SelectObject(dc, GetStockObject(NULL_PEN));
        let brush = SelectObject(dc, GetStockObject(DC_BRUSH));
        SetDCBrushColor(dc, color);
        RoundRect(
            dc,
            rect.left,
            rect.top,
            rect.right + 1,
            rect.bottom + 1,
            radius * 2,
            radius * 2,
        );
        SelectObject(dc, brush);
        SelectObject(dc, pen);
    }
}

pub(super) fn field_frame(hwnd: HWND, dc: HDC, rect: RECT, dpi: u32) {
    // SAFETY: Focus is queried on the thread that owns the field.
    let focused = unsafe { GetFocus() == hwnd };
    fill(dc, &rect, BACKGROUND);
    // SAFETY: The current child belongs to this paint call.
    if unsafe { GetDlgCtrlID(hwnd) } == ID_DISCLAIMER_TEXT {
        if focused {
            fill(dc, &rect, FOCUS);
            fill(dc, &inset(rect, scale(2, dpi)), BACKGROUND);
        }
        return;
    }
    rounded(dc, rect, scale(6, dpi), if focused { FOCUS } else { EDGE });
    let inner = inset(rect, scale(if focused { 2 } else { 1 }, dpi));
    rounded(dc, inner, scale(5, dpi), FIELD);
}

fn stroke(dc: HDC, points: &[(i32, i32)], color: COLORREF, width: i32) {
    // SAFETY: The owned pen is deselected before deletion and the point list stays live.
    unsafe {
        let pen = CreatePen(PS_SOLID, width, color);
        if pen.is_null() {
            return;
        }
        let old = SelectObject(dc, pen);
        MoveToEx(dc, points[0].0, points[0].1, null_mut());
        for (left, top) in &points[1..] {
            LineTo(dc, *left, *top);
        }
        SelectObject(dc, old);
        DeleteObject(pen);
    }
}

fn label(dc: HDC, value: &str, mut rect: RECT, color: COLORREF, align: u32) {
    // SAFETY: The string is NUL terminated, DT_MODIFYSTRING is absent, and rect is writable.
    unsafe {
        SetTextColor(dc, color);
        SetBkMode(dc, TRANSPARENT.cast_signed());
        DrawTextW(
            dc,
            wide(value).as_ptr(),
            -1,
            &raw mut rect,
            DT_SINGLELINE | DT_NOPREFIX | DT_VCENTER | DT_END_ELLIPSIS | align,
        );
    }
}

fn radio(dc: HDC, bounds: RECT, dpi: u32, value: &str, selected: bool, color: COLORREF) {
    let px = |amount| scale(amount, dpi);
    let mut size = windows_sys::Win32::Foundation::SIZE::default();
    let string = wide(value);
    // SAFETY: The measurement uses the selected label font and the exact UTF-16 length.
    unsafe {
        GetTextExtentPoint32W(
            dc,
            string.as_ptr(),
            i32::try_from(string.len() - 1).unwrap_or(0),
            &raw mut size,
        );
    }
    let left = ((bounds.right - size.cx - px(22)) / 2).max(px(6));
    let top = (bounds.bottom - px(14)) / 2;
    let circle = RECT {
        left,
        top,
        right: left + px(14),
        bottom: top + px(14),
    };
    rounded(dc, circle, px(7), if selected { ACCENT } else { color });
    rounded(
        dc,
        inset(circle, px(2)),
        px(5),
        if selected { SELECTED } else { CONTROL },
    );
    if selected {
        rounded(dc, inset(circle, px(4)), px(3), ACCENT);
    }
    label(
        dc,
        value,
        RECT {
            left: left + px(22),
            ..bounds
        },
        color,
        DT_LEFT,
    );
}

fn checkbox(dc: HDC, bounds: RECT, dpi: u32, value: &str, selected: bool, color: COLORREF) {
    let px = |amount| scale(amount, dpi);
    let left = px(4);
    let top = (bounds.bottom - px(16)) / 2;
    let square = RECT {
        left,
        top,
        right: left + px(16),
        bottom: top + px(16),
    };
    rounded(dc, square, px(3), if selected { ACCENT } else { MUTED });
    if selected {
        stroke(
            dc,
            &[
                (left + px(3), top + px(8)),
                (left + px(7), top + px(12)),
                (left + px(13), top + px(4)),
            ],
            INK,
            px(2),
        );
    } else {
        rounded(dc, inset(square, px(1)), px(2), BACKGROUND);
    }
    label(
        dc,
        value,
        RECT {
            left: px(28),
            ..bounds
        },
        color,
        DT_LEFT,
    );
}

pub(super) fn preview(ctrl: HWND, dc: HDC, mut area: RECT) {
    let value = text(ctrl);
    // SAFETY: The control owns its font and the caller owns this paint DC.
    unsafe {
        let saved = SaveDC(dc);
        let font = send(ctrl, WM_GETFONT, 0);
        SelectObject(
            dc,
            std::ptr::with_exposed_provenance_mut(font.cast_unsigned()),
        );
        fill(dc, &area, FIELD);
        let color = if IsWindowEnabled(ctrl) != 0 {
            TEXT
        } else {
            DISABLED
        };
        let content = wide(&value);
        let length = i32::try_from(content.len() - 1).unwrap_or(0);
        let mut size = windows_sys::Win32::Foundation::SIZE::default();
        let width = area.right - area.left;
        GetTextExtentPoint32W(dc, content.as_ptr(), length, &raw mut size);
        if size.cx <= width {
            label(dc, &value, area, color, DT_LEFT);
        } else if GetDlgCtrlID(ctrl) == ID_LOOP_PATH_EDIT {
            let file = std::path::Path::new(&value)
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or(&value);
            label(dc, file, area, color, DT_LEFT);
        } else {
            let cut = value
                .char_indices()
                .rev()
                .nth(13)
                .map_or(0, |(index, _)| index);
            let tail = &value[cut..];
            let units = wide(tail);
            GetTextExtentPoint32W(
                dc,
                units.as_ptr(),
                i32::try_from(units.len() - 1).unwrap_or(0),
                &raw mut size,
            );
            let suffix = RECT {
                left: area.right - size.cx,
                ..area
            };
            area.right = suffix.left;
            label(dc, &value, area, color, DT_LEFT);
            label(dc, tail, suffix, color, DT_RIGHT);
        }
        RestoreDC(dc, saved);
    }
}

pub(super) fn paint(ctrl: HWND, dc: HDC, dpi: u32, hot: bool) {
    let bounds = client(ctrl);
    // SAFETY: This subclass receives painting messages only on its live control's UI thread.
    let (id, enabled, focused) = unsafe {
        (
            GetDlgCtrlID(ctrl),
            IsWindowEnabled(ctrl) != 0,
            GetFocus() == ctrl,
        )
    };
    let px = |amount| scale(amount, dpi);
    let is_radio = ID_MODE_BUTTONS.contains(&id);
    let is_checkbox = matches!(id, ID_AUTO_STEP_CHECK | ID_LOW_LATENCY_CHECK);
    let combo = matches!(id, ID_ENCODER_COMBO | ID_LOOP_PRESET_COMBO);
    let selected = (is_radio || is_checkbox) && send(ctrl, BM_GETCHECK, 0) != 0;
    let pressed = !combo && send(ctrl, BM_GETSTATE, 0) & 4 != 0;
    let style = tone(ctrl);
    let primary = id == ID_SAVE || style == Tone::Primary;
    let value = text(ctrl);
    let stop = style == Tone::Alert;
    let (base, hover, down, foreground) = if id == ID_LINK_HINT {
        (FIELD, FIELD, FIELD, MUTED)
    } else if !enabled {
        (FIELD, FIELD, FIELD, DISABLED)
    } else if is_checkbox || id == ID_PATREON_BTN {
        (
            BACKGROUND,
            FIELD,
            CONTROL,
            if is_checkbox { TEXT } else { ACCENT },
        )
    } else if stop {
        (ERROR, rgb(0xffc5c2), rgb(0xf49190), rgb(0x3c1114))
    } else if primary {
        (ACCENT, rgb(0xa7dcff), rgb(0x61b7f2), INK)
    } else if is_radio && selected {
        (SELECTED, rgb(0x2c485d), SELECTED, TEXT)
    } else if combo {
        (FIELD, CONTROL, PRESSED, TEXT)
    } else {
        (CONTROL, HOVER, PRESSED, TEXT)
    };
    let color = if pressed {
        down
    } else if hot {
        hover
    } else {
        base
    };
    // SAFETY: The font handle is valid for this window until all children are destroyed.
    unsafe {
        let state = SaveDC(dc);
        let font = send(ctrl, WM_GETFONT, 0);
        SelectObject(
            dc,
            std::ptr::with_exposed_provenance_mut(font.cast_unsigned()),
        );
        fill(dc, &bounds, BACKGROUND);
        let edge = if focused {
            FOCUS
        } else if is_radio && selected {
            ACCENT
        } else if combo {
            EDGE
        } else {
            color
        };
        rounded(dc, bounds, px(6), edge);
        let border = if focused {
            2
        } else if edge != color {
            1
        } else {
            0
        };
        if border > 0 {
            rounded(dc, inset(bounds, px(border)), px(6 - border), color);
        }
        if is_radio {
            radio(dc, bounds, dpi, &value, selected, foreground);
        } else if is_checkbox {
            checkbox(dc, bounds, dpi, &value, selected, foreground);
        } else if combo || id == ID_LINK_HINT {
            label(
                dc,
                &value,
                RECT {
                    left: px(12),
                    right: bounds.right - px(if combo { 32 } else { 8 }),
                    ..bounds
                },
                foreground,
                DT_LEFT,
            );
            if combo {
                let right = bounds.right - px(16);
                let middle = bounds.bottom / 2;
                stroke(
                    dc,
                    &[
                        (right - px(5), middle - px(2)),
                        (right, middle + px(3)),
                        (right + px(5), middle - px(2)),
                    ],
                    foreground,
                    px(2),
                );
            }
        } else {
            label(dc, &value, bounds, foreground, DT_CENTER);
        }
        RestoreDC(dc, state);
    }
}
