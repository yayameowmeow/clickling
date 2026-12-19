// SPDX-License-Identifier: GPL-3.0-or-later
// No console window next to the app in Windows release builds.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
//! Clickling: a clicky desktop companion.

mod anim;
mod app;
mod assets;
mod audio;
mod bubble;
mod capture;
mod defaults;
mod dolls;
mod eyes;
mod fx;
mod gfx;
mod img;
mod layered;
mod lines;
mod migrate;
mod pet;
mod platform;
mod radial;
mod react;
mod remind;
mod rotate;
mod rigview;
mod settings;
mod studio;

use std::path::PathBuf;

fn main() -> eframe::Result {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let mut data_dir = clickling_core::store::default_data_dir();
    let mut show_settings = false;
    let mut open = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--data-dir" => {
                if let Some(d) = args.next() {
                    data_dir = PathBuf::from(d);
                }
            }
            "--settings" => show_settings = true,
            "--version" => {
                println!("clickling {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            "--help" | "-h" => {
                println!("clickling [--settings] [--data-dir DIR] [CHARACTER.cvclk]");
                return Ok(());
            }
            f if !f.starts_with("--") => open.push(PathBuf::from(f)),
            _ => {}
        }
    }
    platform::note_session();
    // Wayland can't place windows or shape their input: use X11 (XWayland)
    // when it is available, as the transparent pet windows need both.
    #[cfg(target_os = "linux")]
    if std::env::var_os("CLICKLING_WAYLAND").is_none() && std::env::var_os("DISPLAY").is_some() {
        // SAFETY: single-threaded at this point.
        unsafe { std::env::remove_var("WAYLAND_DISPLAY") };
    }
    let _ = std::fs::create_dir_all(&data_dir);
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Clickling")
        .with_app_id("clickling")
        .with_inner_size([860.0, 620.0])
        .with_min_inner_size([620.0, 420.0])
        // The GL config is chosen for this first window and shared by the
        // pet windows, which need an alpha channel to be see-through.
        .with_transparent(true);
    if let Some(icon) = icon() {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport,
        glow_options: egui_glow::GlowConfiguration { vsync: false, ..Default::default() },
        ..Default::default()
    };
    let event_loop = EventLoop::<eframe::UserEvent>::with_user_event().build()?;
    let app = eframe::create_native("Clickling", options, Box::new(move |cc| Ok(Box::new(app::App::new(cc, data_dir, show_settings, open)))), &event_loop);
    event_loop.run_app(&mut Batched { app, drew: false })?;
    Ok(())
}

/// The program's icon (Sproutling), for the window and the taskbar.
fn icon() -> Option<egui::IconData> {
    let im = image::load_from_memory_with_format(include_bytes!("../assets/icon-256.png"), image::ImageFormat::Png).ok()?.to_rgba8();
    Some(egui::IconData { width: im.width(), height: im.height(), rgba: im.into_raw() })
}

use egui_winit::winit;
use winit::application::ApplicationHandler;
use winit::event::{DeviceEvent, DeviceId, StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::WindowId;

/// eframe's event loop, which wakes for every input event. A mouse moving
/// over a window (or dragging a pet) sends one per report, thousands a second
/// with a fast mouse, while the frame-rate limit only draws 60 of them. After
/// a turn of the loop that only read motion held for the next frame, pause up
/// to 1 ms before waiting again, never past the next scheduled repaint, so
/// the events that arrive meanwhile are read in one batch. A turn that drew
/// does not pause: egui may have asked for another frame right away.
struct Batched<'a> {
    app: eframe::EframeWinitApplication<'a>,
    drew: bool,
}

impl ApplicationHandler<eframe::UserEvent> for Batched<'_> {
    fn new_events(&mut self, el: &ActiveEventLoop, cause: StartCause) {
        self.app.new_events(el, cause);
    }
    fn resumed(&mut self, el: &ActiveEventLoop) {
        self.app.resumed(el);
    }
    fn user_event(&mut self, el: &ActiveEventLoop, event: eframe::UserEvent) {
        // Hold repaints egui asks for to the frame-rate limit (input and
        // window commands still reach eframe at once, as window events).
        #[allow(irrefutable_let_patterns, reason = "eframe has a second variant with accesskit")]
        let event = if let eframe::UserEvent::RequestRepaint { viewport_id, when, cumulative_pass_nr } = event {
            eframe::UserEvent::RequestRepaint { viewport_id, when: app::paced_repaint(viewport_id, when), cumulative_pass_nr }
        } else {
            event
        };
        self.app.user_event(el, event);
    }
    fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        self.drew |= matches!(event, WindowEvent::RedrawRequested);
        self.app.window_event(el, id, event);
    }
    fn device_event(&mut self, el: &ActiveEventLoop, id: DeviceId, event: DeviceEvent) {
        self.app.device_event(el, id, event);
    }
    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        self.app.about_to_wait(el);
        let drew = std::mem::take(&mut self.drew);
        if egui_winit::take_motion_held() && !drew {
            let now = std::time::Instant::now();
            let until = match el.control_flow() {
                ControlFlow::Poll => now,
                ControlFlow::Wait => now + std::time::Duration::from_millis(1),
                ControlFlow::WaitUntil(t) => t.min(now + std::time::Duration::from_millis(1)),
            };
            if until > now {
                std::thread::sleep(until - now);
            }
        }
    }
    fn suspended(&mut self, el: &ActiveEventLoop) {
        self.app.suspended(el);
    }
    fn exiting(&mut self, el: &ActiveEventLoop) {
        self.app.exiting(el);
    }
    fn memory_warning(&mut self, el: &ActiveEventLoop) {
        self.app.memory_warning(el);
    }
}
