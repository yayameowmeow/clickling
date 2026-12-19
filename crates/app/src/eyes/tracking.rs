// SPDX-License-Identifier: GPL-3.0-or-later
//! One event stream per desktop. The worker never locks a pet or enters
//! egui with the sample lock held.
use super::{Point, distance};
use crate::platform;
use egui::{Context, ViewportId};
use std::collections::HashMap;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::ConnectionExt as _;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
type Feed = Arc<Mutex<Samples>>;

#[derive(Default)]
pub struct Samples {
    pub point: Option<Point>,
    pub windows: HashMap<ViewportId, (Point, f32)>,
    pub error: Option<String>,
}
fn publish(feed: &Feed, ctx: &Context, point: Option<Point>) {
    let mut data = feed.lock().unwrap();
    let old = data.point;
    if old == point {
        return;
    }
    if old.is_none() && point.is_some() {
        log::debug!("Global gaze stream connected");
    }
    data.point = point;
    let mut wake = Vec::new();
    for (&id, &(face, r)) in &data.windows {
        if r == 0. || [point, old].into_iter().flatten().any(|p| distance(p, face) <= r) {
            wake.push(id);
        }
    }
    drop(data);
    for id in wake {
        ctx.request_repaint_of(id);
    }
}

#[derive(Default)]
pub struct Tracker {
    worker: Option<std::thread::JoinHandle<()>>,
    stop: Arc<AtomicBool>,
}
impl Tracker {
    pub fn want(&mut self, on: bool, feed: &Feed, ctx: &Context) {
        if self.worker.is_some() == on {
            return;
        }
        if !on {
            self.shutdown();
            *feed.lock().unwrap() = Samples::default();
            return;
        }
        self.stop.store(false, Ordering::Relaxed);
        let (stop, feed, ctx) = (self.stop.clone(), feed.clone(), ctx.clone());
        self.worker = Some(std::thread::spawn(move || {
            let res = if platform::wayland_session() {
                kwin(&feed, &ctx, &stop)
            } else {
                x11(&feed, &ctx, &stop)
            };
            if let Err(e) = res {
                log::warn!("Cursor tracking: {e}");
                feed.lock().unwrap().error = Some(e.to_string());
                publish(&feed, &ctx, None);
                ctx.request_repaint();
            }
        }));
    }
    fn shutdown(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.worker.take() {
            let _ = thread.join();
        }
    }
}
impl Drop for Tracker {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn x11(feed: &Feed, ctx: &Context, stop: &AtomicBool) -> Result<()> {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    use x11rb::protocol::{
        Event,
        xinput::{ConnectionExt as _, EventMask, XIEventMask},
    };
    let (conn, s) = platform::x11_connect()?;
    let root = conn.setup().roots[s].root;
    conn.xinput_xi_query_version(2, 0)?.reply()?;
    let mask = EventMask {
        deviceid: 1,
        mask: vec![XIEventMask::RAW_MOTION],
    };
    conn.xinput_xi_select_events(root, &[mask])?.check()?;
    let mut dirty = true;
    let mut last = Instant::now();
    let mut fds = [PollFd::new(conn.stream(), PollFlags::IN)];
    while !stop.load(Ordering::Relaxed) {
        while let Some(ev) = conn.poll_for_event()? {
            dirty |= matches!(ev, Event::XinputRawMotion(_));
        }
        if dirty {
            std::thread::sleep(Duration::from_millis(16).saturating_sub(last.elapsed()));
            let p = conn.query_pointer(root)?.reply()?;
            last = Instant::now();
            publish(feed, ctx, Some([p.root_x as f32, p.root_y as f32]));
            dirty = false;
            continue;
        }
        poll(
            &mut fds,
            Some(&Timespec {
                tv_sec: 0,
                tv_nsec: 150_000_000,
            }),
        )?;
    }
    Ok(())
}

fn kwin(feed: &Feed, ctx: &Context, stop: &AtomicBool) -> Result<()> {
    use dbus::{
        blocking::Connection as Bus,
        channel::{MatchingReceiver, Sender},
        message::MatchRule,
    };
    let bus = Bus::new_session()?;
    let (x, s) = platform::x11_connect()?;
    let root = x.setup().roots[s].root;
    let (samples, context) = (feed.clone(), ctx.clone());
    let mut width = 0.;
    let mut scale = 1.;
    let rule = MatchRule::new_method_call()
        .with_interface("org.clickling.Eyes")
        .with_member("Move");
    bus.start_receive(
        rule,
        Box::new(move |msg, conn| {
            if let Ok((px, py, w)) = msg.read3::<String, String, String>()
                && let (Ok(px), Ok(py), Ok(w)) = (px.parse::<f32>(), py.parse::<f32>(), w.parse::<f32>())
                && px.is_finite()
                && py.is_finite()
                && w > 0.
            {
                // KWin sends logical coordinates. XWayland may be scaled.
                if w != width
                    && let Some(g) = x.get_geometry(root).ok().and_then(|r| r.reply().ok())
                {
                    scale = g.width as f32 / w;
                    width = w;
                }
                publish(&samples, &context, Some([px * scale, py * scale]));
            }
            let _ = conn.send(msg.method_return());
            true
        }),
    );
    use dbus::blocking::stdintf::org_freedesktop_dbus::RequestNameReply;
    if bus.request_name("org.clickling.Eyes", false, false, true)? != RequestNameReply::PrimaryOwner {
        return Err("Another Clickling instance is receiving cursor positions".into());
    }
    while !stop.load(Ordering::Relaxed) {
        bus.process(Duration::from_millis(150))?;
    }
    Ok(())
}
