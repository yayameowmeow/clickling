// SPDX-License-Identifier: GPL-3.0-or-later
//! Small OS services the pets need: the global cursor position, monitor work
//! areas, per-pixel click-through, window state hints and user idle time.
//! Every function degrades gracefully (returns `None`/does nothing).

/// A rectangle in physical screen pixels: x, y, w, h.
pub type Rect = [f64; 4];

/// Pets can cross taskbars and panel edges. Keep menus and bubbles in the work area.
#[derive(Clone, Copy, Debug)]
pub struct Monitor {
    pub bounds: Rect,
    pub work: Rect,
}

#[cfg(target_os = "linux")]
mod imp {
    use super::{Monitor, Rect};
    use std::collections::HashMap;
    use std::sync::Mutex;
    use x11rb::connection::Connection;
    use x11rb::protocol::randr::ConnectionExt as _;
    use x11rb::protocol::screensaver::ConnectionExt as _;
    use x11rb::protocol::shape::{self, ConnectionExt as _};
    use x11rb::protocol::xproto::{self, AtomEnum, ConnectionExt as _, Window};
    use x11rb::rust_connection::RustConnection;

    struct X {
        conn: RustConnection,
        root: Window,
        windows: HashMap<String, Window>,
        atoms: HashMap<&'static str, u32>,
    }

    /// The connection, and when connecting last failed (to retry later).
    static X11: Mutex<(Option<X>, Option<std::time::Instant>)> = Mutex::new((None, None));

    fn with<T>(f: impl FnOnce(&mut X) -> Option<T>) -> Option<T> {
        let mut g = X11.lock().ok()?;
        if g.0.is_none() && g.1.is_none_or(|t| t.elapsed().as_secs_f32() > 5.0) {
            g.0 = connect();
            g.1 = g.0.is_none().then(std::time::Instant::now);
        }
        g.0.as_mut().and_then(f)
    }

    /// A new connection to the X display (abstract socket first).
    pub fn x11_connect() -> Result<(RustConnection, usize), String> {
        let name = std::env::var("DISPLAY").map_err(|_| "no X display (DISPLAY is not set)".to_string())?;
        match connect_abstract(&name) {
            Some(c) => Ok(c),
            None => x11rb::connect(Some(&name)).map_err(|e| format!("X11 display {name}: {e}")),
        }
    }

    fn connect() -> Option<X> {
        let (conn, n) = match x11_connect() {
            Ok(c) => c,
            Err(e) => {
                log::warn!("{e}; no cursor, screen or click-through info");
                return None;
            }
        };
        let root = conn.setup().roots.get(n)?.root;
        Some(X { conn, root, windows: HashMap::new(), atoms: HashMap::new() })
    }

    /// Local X servers on Linux also listen on an abstract socket. Xlib and
    /// xcb try it first, and it keeps working when the
    /// /tmp/.X11-unix/X<n> file has been cleaned away; x11rb only knows the file.
    fn connect_abstract(name: &str) -> Option<(RustConnection, usize)> {
        use std::os::linux::net::SocketAddrExt;
        use std::os::unix::net::{SocketAddr, UnixStream};
        use x11rb::rust_connection::DefaultStream;
        use x11rb::reexports::x11rb_protocol::{parse_display::parse_display, xauth::get_auth};
        let d = parse_display(Some(name)).ok()?;
        let local = d.host.is_empty() || d.host == "unix";
        if !local || d.protocol.as_deref().is_some_and(|p| p != "unix") {
            return None;
        }
        let addr = SocketAddr::from_abstract_name(format!("/tmp/.X11-unix/X{}", d.display)).ok()?;
        let (stream, (family, address)) = DefaultStream::from_unix_stream(UnixStream::connect_addr(&addr).ok()?).ok()?;
        let (auth_name, auth_data) = get_auth(family, &address, d.display).ok().flatten().unwrap_or_default();
        let screen = usize::from(d.screen);
        let conn = RustConnection::connect_to_stream_with_auth_info(stream, screen, auth_name, auth_data).ok()?;
        Some((conn, screen))
    }

    impl X {
        fn atom(&mut self, name: &'static str) -> Option<u32> {
            if let Some(a) = self.atoms.get(name) {
                return Some(*a);
            }
            let a = self.conn.intern_atom(false, name.as_bytes()).ok()?.reply().ok()?.atom;
            self.atoms.insert(name, a);
            Some(a)
        }

        fn title_of(&mut self, w: Window) -> Option<String> {
            let utf8 = self.atom("UTF8_STRING")?;
            let net = self.atom("_NET_WM_NAME")?;
            let r = self.conn.get_property(false, w, net, utf8, 0, 256).ok()?.reply().ok()?;
            if !r.value.is_empty() {
                return String::from_utf8(r.value).ok();
            }
            let r = self.conn.get_property(false, w, AtomEnum::WM_NAME, AtomEnum::STRING, 0, 256).ok()?.reply().ok()?;
            String::from_utf8(r.value).ok()
        }

        fn find(&mut self, title: &str) -> Option<Window> {
            if let Some(w) = self.windows.get(title) {
                // Still alive?
                if self.conn.get_window_attributes(*w).ok().and_then(|c| c.reply().ok()).is_some() {
                    return Some(*w);
                }
                self.windows.remove(title);
            }
            let mut stack = vec![self.root];
            let mut seen = 0;
            while let Some(w) = stack.pop() {
                seen += 1;
                if seen > 20000 {
                    break;
                }
                if self.title_of(w).as_deref() == Some(title) {
                    self.windows.insert(title.to_string(), w);
                    return Some(w);
                }
                if let Some(t) = self.conn.query_tree(w).ok().and_then(|c| c.reply().ok()) {
                    stack.extend(t.children);
                }
            }
            None
        }
    }

    pub fn cursor() -> Option<[f64; 2]> {
        with(|x| {
            let r = x.conn.query_pointer(x.root).ok()?.reply().ok()?;
            Some([r.root_x as f64, r.root_y as f64])
        })
    }

    pub fn monitors() -> Vec<Monitor> {
        with(|x| {
            let wa = (|| {
                let a = x.atom("_NET_WORKAREA")?;
                let r = x.conn.get_property(false, x.root, a, AtomEnum::CARDINAL, 0, 4).ok()?.reply().ok()?;
                let v: Vec<u32> = r.value32()?.collect();
                (v.len() == 4).then(|| [v[0] as f64, v[1] as f64, v[2] as f64, v[3] as f64])
            })();
            let mons = x.conn.randr_get_monitors(x.root, true).ok()?.reply().ok()?;
            let mut out = Vec::new();
            for m in mons.monitors {
                let r = [m.x as f64, m.y as f64, m.width as f64, m.height as f64];
                let work = wa.and_then(|w| intersect(r, w)).unwrap_or(r);
                out.push(Monitor { bounds: r, work });
            }
            if out.is_empty() {
                out.extend(wa.map(|work| Monitor { bounds: work, work }));
            }
            Some(out)
        })
        .unwrap_or_default()
    }

    fn intersect(a: Rect, b: Rect) -> Option<Rect> {
        let x0 = a[0].max(b[0]);
        let y0 = a[1].max(b[1]);
        let x1 = (a[0] + a[2]).min(b[0] + b[2]);
        let y1 = (a[1] + a[3]).min(b[1] + b[3]);
        (x1 > x0 && y1 > y0).then_some([x0, y0, x1 - x0, y1 - y0])
    }

    /// Restrict the window's input region (window-relative physical px).
    /// `None` restores the full window.
    pub fn set_input_region(title: &str, rects: Option<&[[i32; 4]]>) -> bool {
        with(|x| {
            let w = x.find(title)?;
            match rects {
                Some(rs) => {
                    let rs: Vec<xproto::Rectangle> = rs
                        .iter()
                        .map(|r| xproto::Rectangle { x: r[0] as i16, y: r[1] as i16, width: r[2].max(0) as u16, height: r[3].max(0) as u16 })
                        .collect();
                    x.conn.shape_rectangles(shape::SO::SET, shape::SK::INPUT, xproto::ClipOrdering::UNSORTED, w, 0, 0, &rs).ok()?;
                }
                None => {
                    x.conn.shape_mask(shape::SO::SET, shape::SK::INPUT, w, 0, 0, x11rb::NONE).ok()?;
                }
            }
            x.conn.flush().ok()?;
            Some(true)
        })
        .unwrap_or(false)
    }

    /// Hide from the taskbar/pager and show on every workspace.
    pub fn pet_hints(title: &str) -> bool {
        with(|x| {
            let w = x.find(title)?;
            let state = x.atom("_NET_WM_STATE")?;
            let props = [x.atom("_NET_WM_STATE_SKIP_TASKBAR")?, x.atom("_NET_WM_STATE_SKIP_PAGER")?, x.atom("_NET_WM_STATE_STICKY")?];
            for p in props {
                let ev = xproto::ClientMessageEvent::new(32, w, state, [1u32, p, 0, 1, 0]);
                x.conn
                    .send_event(false, x.root, xproto::EventMask::SUBSTRUCTURE_REDIRECT | xproto::EventMask::SUBSTRUCTURE_NOTIFY, ev)
                    .ok()?;
            }
            let desk = x.atom("_NET_WM_DESKTOP")?;
            let ev = xproto::ClientMessageEvent::new(32, w, desk, [0xFFFF_FFFFu32, 1, 0, 0, 0]);
            x.conn.send_event(false, x.root, xproto::EventMask::SUBSTRUCTURE_REDIRECT | xproto::EventMask::SUBSTRUCTURE_NOTIFY, ev).ok()?;
            x.conn.flush().ok()?;
            Some(true)
        })
        .unwrap_or(false)
    }

    pub fn idle_seconds() -> Option<f64> {
        with(|x| {
            let r = x.conn.screensaver_query_info(x.root).ok()?.reply().ok()?;
            Some(r.ms_since_user_input as f64 / 1000.0)
        })
    }

    pub fn has_shape() -> bool {
        with(|_| Some(())).is_some()
    }
}

#[cfg(windows)]
mod imp {
    use super::Monitor;
    use windows_sys::Win32::Foundation::{LPARAM, POINT, RECT, TRUE};
    use windows_sys::core::BOOL;
    use windows_sys::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO};
    use windows_sys::Win32::System::SystemInformation::GetTickCount;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;

    pub fn cursor() -> Option<[f64; 2]> {
        let mut p = POINT { x: 0, y: 0 };
        (unsafe { GetCursorPos(&mut p) } != 0).then(|| [p.x as f64, p.y as f64])
    }

    unsafe extern "system" fn cb(m: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
        let out = unsafe { &mut *(data as *mut Vec<Monitor>) };
        let mut mi: MONITORINFO = unsafe { std::mem::zeroed() };
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if unsafe { GetMonitorInfoW(m, &mut mi) } != 0 {
            let rect = |r: RECT| [r.left as f64, r.top as f64, (r.right - r.left) as f64, (r.bottom - r.top) as f64];
            out.push(Monitor { bounds: rect(mi.rcMonitor), work: rect(mi.rcWork) });
        }
        TRUE
    }

    pub fn monitors() -> Vec<Monitor> {
        let mut out: Vec<Monitor> = Vec::new();
        unsafe { EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(cb), &mut out as *mut _ as LPARAM) };
        out
    }

    pub fn set_input_region(_title: &str, _rects: Option<&[[i32; 4]]>) -> bool {
        false
    }
    pub fn pet_hints(_title: &str) -> bool {
        true
    }
    pub fn idle_seconds() -> Option<f64> {
        let mut li = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
        if unsafe { GetLastInputInfo(&mut li) } == 0 {
            return None;
        }
        Some(unsafe { GetTickCount() }.wrapping_sub(li.dwTime) as f64 / 1000.0)
    }
    pub fn has_shape() -> bool {
        false
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use super::Monitor;
    use core_graphics::display::CGDisplay;
    use core_graphics::event::CGEvent;
    use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};

    pub fn cursor() -> Option<[f64; 2]> {
        let src = CGEventSource::new(CGEventSourceStateID::CombinedSessionState).ok()?;
        let e = CGEvent::new(src).ok()?;
        let p = e.location();
        Some([p.x, p.y])
    }
    pub fn monitors() -> Vec<Monitor> {
        CGDisplay::active_displays()
            .unwrap_or_default()
            .into_iter()
            .map(|d| {
                let b = CGDisplay::new(d).bounds();
                // Leave room for the menu bar and the Dock.
                Monitor {
                    bounds: [b.origin.x, b.origin.y, b.size.width, b.size.height],
                    work: [b.origin.x, b.origin.y + 25.0, b.size.width, b.size.height - 25.0 - 70.0],
                }
            })
            .collect()
    }
    pub fn set_input_region(_title: &str, _rects: Option<&[[i32; 4]]>) -> bool {
        false
    }
    pub fn pet_hints(_title: &str) -> bool {
        true
    }
    pub fn idle_seconds() -> Option<f64> {
        None
    }
    pub fn has_shape() -> bool {
        false
    }
}

#[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
mod imp {
    use super::Monitor;
    pub fn cursor() -> Option<[f64; 2]> {
        None
    }
    pub fn monitors() -> Vec<Monitor> {
        Vec::new()
    }
    pub fn set_input_region(_title: &str, _rects: Option<&[[i32; 4]]>) -> bool {
        false
    }
    pub fn pet_hints(_title: &str) -> bool {
        true
    }
    pub fn idle_seconds() -> Option<f64> {
        None
    }
    pub fn has_shape() -> bool {
        false
    }
}

pub use imp::*;

/// Whether the desktop session is Wayland (the app itself may still run
/// through XWayland). Call [`note_session`] before touching the environment.
pub fn wayland_session() -> bool {
    WAYLAND.load(std::sync::atomic::Ordering::Relaxed)
}

static WAYLAND: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Remember the session type from the environment the app started with.
pub fn note_session() {
    let wl = std::env::var_os("WAYLAND_DISPLAY").is_some() || std::env::var("XDG_SESSION_TYPE").is_ok_and(|t| t == "wayland");
    WAYLAND.store(cfg!(target_os = "linux") && wl, std::sync::atomic::Ordering::Relaxed);
}

/// What the app can hear of typing on this desktop.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum TypingReach {
    /// Every key in every app.
    All,
    /// On Wayland: only keys typed into X11 apps; `kde` says whether KDE's
    /// "Legacy X11 App Support" setting can widen it.
    X11AppsOnly { kde: bool },
    /// On KDE Wayland with "Only the Meta, Control, Alt, and Shift keys"
    /// (or with Ctrl/Alt/Meta combinations) allowed.
    KdeModifiers,
}

pub fn typing_reach() -> TypingReach {
    // The settings page asks every frame: look at kwinrc every few seconds.
    static CACHE: std::sync::Mutex<Option<(std::time::Instant, TypingReach)>> = std::sync::Mutex::new(None);
    let mut c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    match *c {
        Some((at, r)) if at.elapsed().as_secs_f32() < 3.0 => r,
        _ => {
            let r = typing_reach_now();
            *c = Some((std::time::Instant::now(), r));
            r
        }
    }
}

pub fn kde_session() -> bool {
    std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.split(':').any(|p| p.eq_ignore_ascii_case("KDE")))
}

fn typing_reach_now() -> TypingReach {
    if !wayland_session() {
        return TypingReach::All;
    }
    let kde = kde_session();
    if !kde {
        return TypingReach::X11AppsOnly { kde: false };
    }
    let cfg = std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::Path::new(&h).join(".config")))
        .map(|d| d.join("kwinrc"));
    let mut in_section = false;
    let mut value = None;
    for line in cfg.and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default().lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_section = line == "[Xwayland]";
        } else if in_section && let Some(v) = line.strip_prefix("XwaylandEavesdrops=") {
            value = Some(v.trim().to_string());
        }
    }
    match value.as_deref() {
        Some("All") => TypingReach::All,
        Some("Modifiers") | Some("Combinations") => TypingReach::KdeModifiers,
        _ => TypingReach::X11AppsOnly { kde: true },
    }
}

/// A short note on what typing reactions can see here, for the settings;
/// `None` when everything is seen.
pub fn typing_note() -> Option<&'static str> {
    match typing_reach() {
        TypingReach::All => None,
        TypingReach::KdeModifiers => Some(
            "On Wayland, KDE only lets Clickling hear the Meta, Control, Alt and Shift keys. To react to all typing, open System Settings → Legacy X11 App Support and under \"Listening for keystrokes\" choose \"Always allowed\". That lets every X11 app see what you type.",
        ),
        TypingReach::X11AppsOnly { kde: true } => Some(
            "On Wayland, Clickling only hears typing in X11 apps. To react to all typing, open System Settings → Legacy X11 App Support and under \"Listening for keystrokes\" choose \"Always allowed\". That lets every X11 app see what you type.",
        ),
        TypingReach::X11AppsOnly { kde: false } => Some(
            "On Wayland, Clickling only hears typing in apps that run through X11 (XWayland); this desktop doesn't let it hear typing elsewhere. A desktop session on X11 lifts this.",
        ),
    }
}
