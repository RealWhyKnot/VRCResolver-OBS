pub mod config;
pub mod controller;
mod h264;
pub mod loop_upload;
pub mod obs_ffi;
pub mod output;
pub mod protocol;
pub mod segmenter;
pub mod ts_mux;
pub mod ui;
mod ui_layout;

use std::ffi::{c_char, c_int, c_void};

use crate::obs_ffi::{LOG_INFO, OBS_FRONTEND_EVENT_EXIT, OBS_MODULE_API_VER, ObsModule};

unsafe extern "C" fn on_tools_menu_clicked(_private_data: *mut c_void) {
    ui::show_control_window();
}

unsafe extern "C" fn on_frontend_event(event: c_int, _private_data: *mut c_void) {
    if event == OBS_FRONTEND_EVENT_EXIT {
        controller::stop_stream();
        ui::destroy_control_window();
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn obs_module_set_pointer(_module: *mut ObsModule) {}

#[unsafe(no_mangle)]
pub extern "C" fn obs_module_ver() -> u32 {
    OBS_MODULE_API_VER
}

#[unsafe(no_mangle)]
pub extern "C" fn obs_module_name() -> *const c_char {
    c"VRCResolver Live".as_ptr()
}

#[unsafe(no_mangle)]
pub extern "C" fn obs_module_description() -> *const c_char {
    c"Stream from OBS Studio to VRChat through VRCResolver.".as_ptr()
}

#[unsafe(no_mangle)]
pub extern "C" fn obs_module_load() -> bool {
    let Some(obs) = obs_ffi::api() else {
        return false;
    };
    output::register_outputs();
    if let Some(add_menu) = obs.frontend_add_tools_menu_item {
        // SAFETY: Valid NUL-terminated menu label and static callback pointer.
        unsafe {
            add_menu(
                c"VRCResolver Live...".as_ptr(),
                on_tools_menu_clicked,
                std::ptr::null_mut(),
            );
        }
    }
    if let Some(add_event) = obs.frontend_add_event_callback {
        // SAFETY: Static frontend event callback pointer registered for module lifetime.
        unsafe {
            add_event(on_frontend_event, std::ptr::null_mut());
        }
    }
    obs_ffi::log_msg(LOG_INFO, "loaded VRCResolver Live plugin");
    true
}

#[unsafe(no_mangle)]
pub extern "C" fn obs_module_unload() {
    if let Some(obs) = obs_ffi::api()
        && let Some(remove_event) = obs.frontend_remove_event_callback
    {
        // SAFETY: Removes the exact callback registered during obs_module_load.
        unsafe {
            remove_event(on_frontend_event, std::ptr::null_mut());
        }
    }
    controller::stop_stream();
    ui::destroy_control_window();
}
