//! Xlib ends the whole program at the first X error nobody handles. One comes
//! when a capture is stopped as soon as it started (the server attaches its
//! shared memory after that is gone): a browser that connects and leaves at
//! once must not take the agent with it.

use x11::xlib;

unsafe extern "C" fn noted(_display: *mut xlib::Display, event: *mut xlib::XErrorEvent) -> libc::c_int {
    // (Nothing that could panic: this is called from C.)
    if let Some(e) = unsafe { event.as_ref() } {
        tracing::warn!("X error {} in request {}.{}", e.error_code, e.request_code, e.minor_code);
    }
    0
}

/// Before anything opens a display.
pub fn survive() {
    unsafe { xlib::XSetErrorHandler(Some(noted)) };
}
