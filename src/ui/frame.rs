use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::Controls::SetScrollInfo;
use windows_sys::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetSystemMetricsForDpi};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::ui_layout::{WIDTH, scale};

pub(super) const STYLE: u32 =
    WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;

pub(super) fn bounds(hwnd: HWND) -> RECT {
    let mut rect = RECT::default();
    // SAFETY: Win32 writes only to the caller's rectangle.
    unsafe { GetWindowRect(hwnd, &raw mut rect) };
    rect
}

fn work_area(hwnd: HWND) -> RECT {
    let mut info = MONITORINFO {
        cbSize: u32::try_from(size_of::<MONITORINFO>()).unwrap_or_default(),
        ..MONITORINFO::default()
    };
    // SAFETY: The nearest monitor is valid and info has the required size.
    unsafe {
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        GetMonitorInfoW(monitor, &raw mut info);
    }
    info.rcWork
}

pub(super) fn fit_dpi(hwnd: HWND, dpi: u32) -> u32 {
    let work = work_area(hwnd);
    let available = (work.right - work.left - 64).max(1);
    dpi.min(u32::try_from(available * 96 / WIDTH).unwrap_or(96))
        .max(72)
}

pub(super) fn place(hwnd: HWND, dpi: u32, height: i32, origin: Option<RECT>) {
    let work = work_area(hwnd);
    let content = scale(height, dpi);
    let mut frame = RECT {
        right: scale(WIDTH, dpi),
        bottom: content,
        ..RECT::default()
    };
    // SAFETY: Frame and scrolling changes apply to the calling thread's non-modal window.
    unsafe {
        AdjustWindowRectExForDpi(&raw mut frame, STYLE, 0, 0, dpi);
        let full = frame.bottom - frame.top;
        let height = full.min(work.bottom - work.top);
        let mut width = frame.right - frame.left;
        if height < full {
            width += GetSystemMetricsForDpi(SM_CXVSCROLL, dpi);
        }
        let anchor = origin.unwrap_or(work);
        let left = if origin.is_some() {
            anchor.left
        } else {
            (anchor.left + anchor.right - width) / 2
        };
        let top = if origin.is_some() {
            anchor.top
        } else {
            (anchor.top + anchor.bottom - height) / 2
        };
        SetWindowPos(
            hwnd,
            null_mut(),
            left.clamp(work.left, (work.right - width).max(work.left)),
            top.clamp(work.top, (work.bottom - height).max(work.top)),
            width,
            height,
            SWP_NOACTIVATE | SWP_NOZORDER,
        );
        let info = SCROLLINFO {
            cbSize: u32::try_from(size_of::<SCROLLINFO>()).unwrap_or_default(),
            fMask: SIF_PAGE | SIF_RANGE | SIF_POS,
            nMax: content - 1,
            nPage: u32::try_from(content - (full - height)).unwrap_or_default(),
            ..SCROLLINFO::default()
        };
        SetScrollInfo(hwnd, SB_VERT, &info, 1);
        RedrawWindow(
            hwnd,
            null(),
            null_mut(),
            RDW_ALLCHILDREN | RDW_ERASE | RDW_FRAME | RDW_INVALIDATE,
        );
    }
}

#[derive(Clone, Copy)]
pub(super) enum Scroll {
    Wheel(i32),
    Bar(i32),
    Focus,
}

pub(super) fn scroll(hwnd: HWND, movement: Scroll, dpi: u32) {
    let mut info = SCROLLINFO {
        cbSize: u32::try_from(size_of::<SCROLLINFO>()).unwrap_or_default(),
        fMask: SIF_ALL,
        ..SCROLLINFO::default()
    };
    // SAFETY: Focus and scroll operations only address the plugin's window and its descendants.
    unsafe {
        if GetScrollInfo(hwnd, SB_VERT, &raw mut info) == 0 {
            return;
        }
        let page = i32::try_from(info.nPage).unwrap_or_default();
        if page == 0 || page > info.nMax {
            return;
        }
        let old = info.nPos;
        let line = scale(32, dpi);
        let pos = match movement {
            Scroll::Wheel(delta) => old - delta * line * 3 / 120,
            Scroll::Bar(action) => match action {
                SB_LINEDOWN => old + line,
                SB_LINEUP => old - line,
                SB_PAGEDOWN => old + page,
                SB_PAGEUP => old - page,
                SB_THUMBTRACK | SB_THUMBPOSITION => info.nTrackPos,
                SB_TOP => 0,
                SB_BOTTOM => info.nMax,
                _ => return,
            },
            Scroll::Focus => {
                let focus = GetFocus();
                if IsChild(hwnd, focus) == 0 {
                    return;
                }
                let mut rect = bounds(focus);
                MapWindowPoints(null_mut(), hwnd, (&raw mut rect).cast(), 2);
                let pad = scale(8, dpi);
                old + (rect.bottom + pad - page).max(0) + (rect.top - pad).min(0)
            }
        };
        info.fMask = SIF_POS;
        info.nPos = pos;
        let new = SetScrollInfo(hwnd, SB_VERT, &info, 1);
        if new != old {
            ScrollWindowEx(
                hwnd,
                0,
                old - new,
                null(),
                null(),
                null_mut(),
                null_mut(),
                SW_SCROLLCHILDREN | SW_ERASE | SW_INVALIDATE,
            );
        }
    }
}
