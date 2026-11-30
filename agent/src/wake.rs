//! Lights up a display that went dark: a press of the left Shift and the
//! pointer a pixel away and back, with an injector of its own, so that no
//! session is needed. It unlocks nothing and types nothing.

use std::sync::atomic::{AtomicBool, Ordering};

/// One at a time: an X server that does not answer holds one thread, not one
/// for each try.
static RUNNING: AtomicBool = AtomicBool::new(false);

/// In a thread of its own. `allowed` is asked before anything is pressed, and
/// again before what follows; `done` is told whether it was done.
pub(crate) fn start(allowed: impl Fn() -> bool + Send + 'static, done: impl FnOnce(bool) + Send + 'static) {
    if RUNNING.swap(true, Ordering::SeqCst) {
        return done(false);
    }
    let thread = std::thread::Builder::new().name("lunaris-wake".into()).spawn(move || {
        let ok = wake(&allowed);
        RUNNING.store(false, Ordering::SeqCst);
        done(ok);
    });
    if thread.is_err() {
        RUNNING.store(false, Ordering::SeqCst);
    }
}

const LEFT_SHIFT: u16 = 0xA0;

fn wake(allowed: &dyn Fn() -> bool) -> bool {
    // Tests set this: nothing they do reaches a screen. (What they are told
    // is whether it would have been done.)
    if std::env::var_os("LUNARIS_TEST_NO_LOCAL_INPUT").is_some() {
        return cfg!(test) && allowed();
    }
    if !allowed() {
        return false;
    }
    let Some(injector) = lunaris_media::input::InputInjector::new() else { return false };
    #[cfg(target_os = "linux")]
    if injector.types_unicode() {
        return x11_wake(&injector, allowed);
    }
    // A uinput device made just now: desktops take a moment to see it, and
    // what it does before that is lost.
    if cfg!(target_os = "linux") {
        std::thread::sleep(std::time::Duration::from_millis(400));
    }
    if !allowed() {
        return false;
    }
    shift(&injector);
    if allowed() {
        injector.move_mouse_relative(1, 0);
        std::thread::sleep(std::time::Duration::from_millis(20));
        injector.move_mouse_relative(-1, 0);
    }
    // (Nor is what it did before it goes away.)
    if cfg!(target_os = "linux") {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    true
}

fn shift(injector: &lunaris_media::input::InputInjector) {
    injector.keyboard_key(LEFT_SHIFT, true);
    std::thread::sleep(std::time::Duration::from_millis(20));
    injector.keyboard_key(LEFT_SHIFT, false);
    injector.flush();
}

/// The pointer goes over the whole screen here: the injector would hold it to
/// the primary monitor. And the server is asked to end its own blanking.
#[cfg(target_os = "linux")]
fn x11_wake(injector: &lunaris_media::input::InputInjector, allowed: &dyn Fn() -> bool) -> bool {
    use x11::{dpms, xlib, xtest};
    unsafe {
        // (The injector made Xlib safe for several threads.)
        let d = xlib::XOpenDisplay(std::ptr::null());
        if d.is_null() {
            return false;
        }
        let root = xlib::XDefaultRootWindow(d);
        let (mut r, mut c, mut x, mut y, mut wx, mut wy, mut mask) = (0, 0, 0, 0, 0, 0, 0);
        let here = xlib::XQueryPointer(d, root, &mut r, &mut c, &mut x, &mut y, &mut wx, &mut wy, &mut mask) != 0;
        let ok = allowed();
        if ok {
            // Held by somebody: letting it go is not ours to do.
            if mask & xlib::ShiftMask == 0 {
                shift(injector);
            }
            if here {
                let aside = if x > 0 { x - 1 } else { x + 1 };
                xtest::XTestFakeMotionEvent(d, -1, aside, y, 0);
                xlib::XSync(d, 0);
                // Not back over what somebody moved meanwhile.
                let (mut nx, mut ny) = (0, 0);
                let same = xlib::XQueryPointer(d, root, &mut r, &mut c, &mut nx, &mut ny, &mut wx, &mut wy, &mut mask) != 0;
                if same && (nx, ny) == (aside, y) {
                    xtest::XTestFakeMotionEvent(d, -1, x, y, 0);
                }
            }
            xlib::XResetScreenSaver(d);
            xlib::XForceScreenSaver(d, xlib::ScreenSaverReset);
            let (mut event, mut error, mut level, mut on) = (0, 0, 0, 0);
            if dpms::DPMSQueryExtension(d, &mut event, &mut error) != 0 && dpms::DPMSCapable(d) != 0 && dpms::DPMSInfo(d, &mut level, &mut on) != 0 && on != 0 {
                dpms::DPMSForceLevel(d, dpms::DPMSModeOn);
            }
            xlib::XSync(d, 0);
        }
        xlib::XCloseDisplay(d);
        ok
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use x11::xlib;

    /// On a screen made for it (bridge.rs, audit_x11): the pointer is where it
    /// was, no key stays down, and the screen saver's clock begins anew.
    #[test]
    #[ignore]
    fn audit_x11_wake() {
        assert!(std::env::var_os("LUNARIS_TEST_X11").is_some());
        unsafe {
            let d = xlib::XOpenDisplay(std::ptr::null());
            assert!(!d.is_null());
            let root = xlib::XDefaultRootWindow(d);
            let w = xlib::XCreateSimpleWindow(d, root, 0, 0, 3000, 3000, 0, 0, 0);
            xlib::XSelectInput(d, w, xlib::KeyPressMask | xlib::KeyReleaseMask | xlib::PointerMotionMask | xlib::StructureNotifyMask);
            xlib::XMapRaised(d, w);
            let mut e = std::mem::zeroed();
            xlib::XWindowEvent(d, w, xlib::StructureNotifyMask, &mut e);
            xlib::XSetInputFocus(d, w, xlib::RevertToNone, xlib::CurrentTime);
            for (px, py) in [(0, 0), (500, 300), (1279, 719)] {
                xlib::XWarpPointer(d, 0, root, 0, 0, 0, 0, px, py);
                xlib::XForceScreenSaver(d, xlib::ScreenSaverActive);
                xlib::XSync(d, 1);
                assert!(!wake(&|| false));
                xlib::XSync(d, 0);
                assert_eq!(xlib::XPending(d), 0, "not allowed: nothing is done");
                assert!(wake(&|| true));
                let (mut keys, mut moves, mut codes) = (Vec::new(), 0, Vec::new());
                xlib::XSync(d, 0);
                while xlib::XPending(d) > 0 {
                    xlib::XNextEvent(d, &mut e);
                    match e.get_type() {
                        xlib::KeyPress | xlib::KeyRelease => {
                            keys.push(e.get_type());
                            codes.push(e.key.keycode);
                        }
                        xlib::MotionNotify => moves += 1,
                        _ => {}
                    }
                }
                let shift = xlib::XKeysymToKeycode(d, x11::keysym::XK_Shift_L as _) as u32;
                assert_eq!((keys, codes, moves), (vec![xlib::KeyPress, xlib::KeyRelease], vec![shift, shift], 2));
                let (mut r, mut c, mut x, mut y, mut wx, mut wy, mut mask) = (0, 0, 0, 0, 0, 0, 0);
                xlib::XQueryPointer(d, root, &mut r, &mut c, &mut x, &mut y, &mut wx, &mut wy, &mut mask);
                assert_eq!((x, y, mask & xlib::ShiftMask), (px, py, 0));
            }
            // Shift held by somebody stays held.
            let injector = lunaris_media::input::InputInjector::new().unwrap();
            injector.keyboard_key(LEFT_SHIFT, true);
            assert!(wake(&|| true));
            let (mut r, mut c, mut x, mut y, mut wx, mut wy, mut mask) = (0, 0, 0, 0, 0, 0, 0);
            xlib::XSync(d, 0);
            xlib::XQueryPointer(d, root, &mut r, &mut c, &mut x, &mut y, &mut wx, &mut wy, &mut mask);
            assert_ne!(mask & xlib::ShiftMask, 0);
            injector.keyboard_key(LEFT_SHIFT, false);
            println!("AUDIT wake done");
        }
    }
}
