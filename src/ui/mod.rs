mod controls;
mod frame;
mod session;
mod settings;
mod status;
mod theme;

use std::cell::RefCell;
use std::ffi::c_void;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::obs_ffi;
use crate::ui_layout::{
    ID_LOOP_BROWSE_BTN, ID_MODE_BUTTONS, ID_PATREON_BTN, PATREON_URL, browse_loop_file, child,
    open_external_url, send, wide,
};
use frame::Scroll;
use session::Window;

const REFRESH: usize = 1;
const CLASS: &str = "VRCResolverObsLiveWindow";

thread_local! {
    static WINDOW: RefCell<Option<Window>> = const { RefCell::new(None) };
}

fn dispatch(hwnd: HWND, action: impl FnOnce(&mut Window)) {
    WINDOW.with(|slot| {
        if let Ok(mut guard) = slot.try_borrow_mut()
            && let Some(window) = guard.as_mut()
            && window.hwnd == hwnd
        {
            action(window);
        }
    });
}

fn command(hwnd: HWND, id: i32, code: u32) {
    if !controls::available(hwnd) || !controls::available(child(hwnd, id)) {
        return;
    }
    match (id, code) {
        (ID_LOOP_BROWSE_BTN, BN_CLICKED) => {
            if let Some(path) = browse_loop_file(hwnd)
                && controls::available(child(hwnd, id))
            {
                dispatch(hwnd, |window| window.choose_file(path));
            }
        }
        (ID_PATREON_BTN, BN_CLICKED) => open_external_url(hwnd, PATREON_URL),
        _ => dispatch(hwnd, |window| window.command(id, code)),
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let low = u16::try_from(wparam & 0xffff).unwrap_or_default();
    let high = u16::try_from((wparam >> 16) & 0xffff).unwrap_or_default();
    match msg {
        WM_COMMAND => command(hwnd, i32::from(low), u32::from(high)),
        WM_TIMER if wparam == REFRESH => dispatch(hwnd, Window::refresh),
        WM_CLOSE => dispatch(hwnd, Window::close),
        controls::DISMISS => dispatch(hwnd, Window::dismiss),
        WM_DPICHANGED if lparam != 0 => {
            // SAFETY: WM_DPICHANGED provides a pointer to a suggested RECT valid during this call.
            let rect =
                unsafe { *std::ptr::with_exposed_provenance::<RECT>(lparam.cast_unsigned()) };
            dispatch(hwnd, |window| window.rescale(u32::from(low), rect));
        }
        WM_VSCROLL | WM_MOUSEWHEEL | controls::REVEAL_FOCUS => {
            let event = match msg {
                WM_VSCROLL => Scroll::Bar(i32::from(low)),
                WM_MOUSEWHEEL => Scroll::Wheel(i32::from(high.cast_signed())),
                _ => Scroll::Focus,
            };
            dispatch(hwnd, |window| frame::scroll(hwnd, event, window.dpi));
        }
        WM_ERASEBKGND => {
            theme::fill(
                std::ptr::with_exposed_provenance_mut(wparam),
                &theme::client(hwnd),
                theme::BACKGROUND,
            );
            return 1;
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
            return theme::control_colors(msg, wparam, lparam);
        }
        WM_DESTROY => {
            // SAFETY: The timer belongs to this window and is removed before teardown.
            unsafe { KillTimer(hwnd, REFRESH) };
        }
        WM_NCDESTROY => {
            WINDOW.with(|slot| {
                if let Ok(mut guard) = slot.try_borrow_mut()
                    && guard.as_ref().is_some_and(|window| window.hwnd == hwnd)
                {
                    guard.take();
                }
            });
            // SAFETY: All children have been destroyed and Win32 owns the remaining cleanup.
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        }
        _ => {
            // SAFETY: Unhandled messages are forwarded with their original arguments.
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        }
    }
    0
}

fn new_window() -> HWND {
    let owner = obs_ffi::api()
        .and_then(|obs| obs.frontend_get_main_window_handle)
        .map_or(null_mut(), |get_window| {
            // SAFETY: OBS returns its main window handle from this UI thread callback.
            unsafe { get_window() }
        });
    let class = wide(CLASS);
    // SAFETY: Registration and creation run on the OBS UI thread with terminated class and title strings.
    unsafe {
        let instance = GetModuleHandleW(null());
        let descriptor = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            hInstance: instance,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: class.as_ptr(),
            ..WNDCLASSW::default()
        };
        RegisterClassW(&descriptor);
        let anchor = frame::bounds(owner);
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            wide("VRCResolver Live").as_ptr(),
            frame::STYLE,
            (anchor.right + anchor.left) / 2,
            (anchor.bottom + anchor.top) / 2,
            1,
            1,
            owner,
            null_mut(),
            instance,
            null(),
        );
        if !hwnd.is_null() {
            let dark = 1_i32;
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE.cast_unsigned(),
                (&raw const dark).cast::<c_void>(),
                u32::try_from(size_of::<i32>()).unwrap_or(4),
            );
        }
        hwnd
    }
}

pub fn show_control_window() {
    let Ok(existing) = WINDOW.with(|slot| {
        slot.try_borrow()
            .map(|guard| guard.as_ref().map(|window| window.hwnd))
    }) else {
        return;
    };
    let hwnd = if let Some(hwnd) = existing {
        hwnd
    } else {
        let hwnd = new_window();
        if hwnd.is_null() {
            return;
        }
        let window = Window::new(hwnd);
        WINDOW.with(|slot| slot.replace(Some(window)));
        // SAFETY: The timer's WM_TIMER messages run on the owner thread until WM_DESTROY.
        unsafe { SetTimer(hwnd, REFRESH, 400, None) };
        hwnd
    };
    dispatch(hwnd, |window| {
        window.check();
        window.refresh();
    });
    // SAFETY: This live window belongs to the current OBS Tools menu invocation.
    unsafe {
        ShowWindow(
            hwnd,
            if IsIconic(hwnd) != 0 {
                SW_RESTORE
            } else {
                SW_SHOW
            },
        );
        SetForegroundWindow(hwnd);
    }
    if let Some(id) = ID_MODE_BUTTONS
        .into_iter()
        .find(|id| send(child(hwnd, *id), BM_GETCHECK, 0) != 0)
    {
        controls::focus(hwnd, id);
    }
}

pub fn destroy_control_window() {
    let window = WINDOW.with(RefCell::take);
    // SAFETY: OBS calls shutdown on the owner thread; the fonts outlive all child controls.
    unsafe {
        if let Some(window) = window {
            DestroyWindow(window.hwnd);
        }
        UnregisterClassW(wide(CLASS).as_ptr(), GetModuleHandleW(null()));
    }
}
