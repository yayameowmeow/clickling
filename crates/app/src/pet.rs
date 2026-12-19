// SPDX-License-Identifier: GPL-3.0-or-later
//! One character on the desktop: its window, animation state and drawing.

use crate::anim::{Ease, Track, Tween, key, rand_pm};
use crate::assets::{CharAssets, LAYERS, PAD, Params};
use crate::audio::Audio;
use crate::bubble::{self, BbImages, Bubble};
use crate::dolls::{self, Dolls};
use crate::fx::{Fx, SpawnEnv};
use crate::gfx::{Affine, DrawList, Mode, TexId, Textures, premul};
use crate::lines::{self, Picker};
use crate::rigview::{Follow, LiftOpts, RigView};
use crate::settings::PetCfg;
use clickling_core::js::Obj;
use clickling_core::store::Store;
use egui::{Pos2, Rect, ViewportId, pos2, vec2};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::Receiver;

pub const NECK: f32 = 0.64;

/// The pet window: the character's square box with room around it for the
/// speech bubble and the round menu.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geometry {
    pub size: f32,
    /// Room left and right of the box.
    pub side: f32,
    /// Room above the box.
    pub bz: f32,
    /// Room below the box.
    pub below: f32,
    pub w: f32,
    pub h: f32,
}

pub fn geometry(size: f32) -> Geometry {
    let size = size.round().clamp(48.0, 640.0);
    // The round menu circles the middle of the head.
    let b = crate::radial::button(size);
    let reach = crate::radial::radius(size, b) + b / 2.0 + 12.0;
    let side = (reach - size / 2.0).max(130.0).round();
    let bz = (reach - 0.2 * size).max(200.0).round();
    let below = 120.0;
    Geometry { size, side, bz, below, w: size + 2.0 * side, h: size + bz + below }
}

impl Geometry {
    /// The character's center in the padded window, before any edge offset.
    fn center(self) -> egui::Vec2 {
        vec2(self.w * 0.5, self.bz + self.size * 0.5)
    }

    /// Preserve the character's physical center across display scale changes.
    pub fn rescale_origin(self, origin: Pos2, ratio: f32) -> Pos2 {
        (origin + self.center()) * ratio - self.center()
    }

    /// Return the native window origin and the drawing offset inside it.
    fn placement(self, origin: Pos2, monitors: &[crate::platform::Monitor], ppp: f32) -> (Pos2, egui::Vec2) {
        // Work in physical pixels so fractional scaling doesn't shift the
        // remembered center by half a pixel on each monitor change.
        let center = (origin + self.center()) * ppp;
        let mut desktop = Rect::NOTHING;
        let mut nearest = center;
        let mut distance = f32::INFINITY;
        for monitor in monitors {
            let bounds = crate::app::pixel_rect(monitor.bounds);
            desktop = desktop.union(bounds);
            // Only the center must be on a real screen. Project points in
            // gaps onto the nearest edge, leaving shared seams unrestricted.
            let candidate = bounds.clamp(center);
            let d = candidate.distance_sq(center);
            if d < distance {
                distance = d;
                nearest = candidate;
            }
        }
        if monitors.is_empty() {
            return ((origin * ppp).round() / ppp, egui::Vec2::ZERO);
        }

        // Keep the padded window inside the virtual desktop where possible.
        // Fitting it to one monitor would clip the other half at a seam.
        let base = nearest.round() - self.center() * ppp;
        let last = desktop.max - (vec2(self.w, self.h) * ppp).round();
        let pos = base.min(last).max(desktop.min).round();
        (pos / ppp, (base - pos) / ppp)
    }
}

/// Things a pet asks the app to do.
#[derive(Debug, Clone)]
pub enum Request {
    OpenSettings,
    Close,
    Quit,
    Capture,
    RecordGif,
    Save,
    OpenParts,
    RemindDone { kind: String, slot: String },
}

struct Loaded {
    ch: Obj,
    decoded: std::collections::HashMap<String, crate::img::Decoded>,
    font: Option<Vec<u8>>,
    /// Only new textures for the current size (see `Pet::rebuild`).
    rebuild: bool,
}

/// Read the button endpoint before any later motion in the same frame.
/// winit reuses the last window-local position on button up. If the window
/// moved since the last motion event, adding its new origin would move the
/// pet twice. In that case keep the last drag placement.
fn primary_button_pos(events: &[egui::Event], down: bool) -> Option<Pos2> {
    let mut fresh = false;
    let mut endpoint = None;
    for event in events {
        match event {
            egui::Event::PointerMoved(_) => fresh = true,
            egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, .. } if *pressed == down => {
                endpoint = (down || fresh).then_some(*pos);
            }
            _ => {}
        }
    }
    endpoint
}

#[derive(Default)]
struct Drag {
    start_cursor: [f32; 2],
    start_win: [f32; 2],
    moved: bool,
    last_t: f64,
    last_x: f32,
    last_y: f32,
    locked_warned: bool,
}

#[derive(Default)]
struct Swing {
    a: f32,
    w: f32,
    hh: f32,
    hw: f32,
    vx: f32,
    last_move: f64,
    last_t: f64,
    stretch: Stretch,
    alt: f32,
}

/// Vertical strain relative to the resting height. A new grab or landing
/// changes velocity only, so even interrupting a bounce keeps the same pose.
#[derive(Default)]
struct Stretch {
    height: f32,
    velocity: f32,
}

impl Stretch {
    fn impulse(&mut self, speed: f32) {
        self.velocity = (self.velocity + speed).clamp(-3.2, 1.6);
    }

    fn step(&mut self, dt: f32) {
        self.velocity -= (420.0 * self.height + 25.0 * self.velocity) * dt;
        self.height += self.velocity * dt;
        if !self.active() {
            *self = Self::default();
        }
    }

    fn active(&self) -> bool {
        self.height.abs() > 0.00005 || self.velocity.abs() > 0.001
    }

    fn scale(&self, size: f32) -> (f32, f32, f32) {
        // The stack pivots around the neck. Keep the feet planted as it flexes.
        (1.0 - 0.6 * self.height, 1.0 + self.height, -(1.0 - NECK) * self.height * size)
    }
}

#[derive(Default)]
struct Pat {
    last_t: f64,
    last: Option<Pos2>,
    sx: i8,
    sy: i8,
    rev_at: f64,
    active_until: f64,
    next_spawn: f64,
    follow: Tween,
    tilt: Tween,
    face_until: f64,
    session_start: f64,
    session_last: f64,
    last_line: f64,
    active: bool,
}

pub struct Pet {
    pub cfg: PetCfg,
    pub ch: Obj,
    pub eyes: Option<clickling_core::eyes::Eyes>,
    pub gaze: crate::eyes::Gaze,
    pub char_dir: PathBuf,
    pub assets: Option<CharAssets>,
    loading: Option<Receiver<Loaded>>,
    /// Where the character's pictures are read from (set by `reload`).
    source: Option<(std::path::PathBuf, clickling_core::protect::RestKey)>,
    pub vid: ViewportId,
    pub title: String,
    pub geo: Geometry,
    /// Drawing offset inside the window when its transparent padding
    /// would extend beyond the desktop. Shared monitor edges need no offset.
    pub off: [f32; 2],
    /// Real window top-left in points.
    pub pos: [f32; 2],
    /// When the window was last asked to move.
    pub moved_at: f64,
    /// Where the window really is, as last reported.
    pub seen: Option<[f32; 2]>,
    /// The cursor is over a see-through pixel inside the (coarse) input
    /// shape, so the shape is down to the bubble and menu for now.
    pub pos_dirty: bool,
    pub ppp: f32,
    // press
    down: bool,
    press_at: f64,
    release_at: Option<f64>,
    pose: Tween,
    pressed_vis: bool,
    // blink
    next_blink: f64,
    blink_until: f64,
    blink2_at: Option<f64>,
    // shiver
    shiver_next: f64,
    shiver_body: [f32; 3],
    shiver_head: [f32; 3],
    // drag & lift
    drag: Option<Drag>,
    /// Playback speed of the current click sound (pitch variation).
    click_pitch: f32,
    held: bool,
    held_face_until: f64,
    swing: Swing,
    lift_fade: Tween,
    unlock_armed: f64,
    last_tap: f64,
    // motion
    nod: Option<Track<2>>,
    nod_sign: f32,
    last_beat: f64,
    beat_n: u32,
    key_n: u32,
    key_times: Vec<f64>,
    key_loop: Option<(f64, f64)>,
    last_key: f64,
    // pat
    pat: Pat,
    // talk
    pub bubble: Option<Bubble>,
    queue: Vec<Bubble>,
    picker: Picker,
    idle_next: f64,
    // parts
    dolls: Dolls,
    rig: RigView,
    fx: Fx,
    // look
    bb: BbImages,
    pet_imgs: [Option<egui::TextureHandle>; 3],
    float_tex: Option<TexId>,
    pub font_family: egui::FontFamily,
    // hit-testing
    pub mask: Option<(usize, usize, Vec<bool>)>,
    /// What `mask` was built for (window size, size, top, flip).
    mask_key: Option<([u32; 4], bool)>,
    pub shape_dirty: bool,
    pub hot: Vec<Rect>,
    pub menu: crate::radial::Menu,
    pub requests: Vec<Request>,
    pub resting: bool,
    pub list: Arc<DrawList>,
    t_ms0: f64,
    pub hover_inside: bool,
    react_release: Option<f64>,
    pending_patch: Vec<(String, Value)>,
    pub solid_under_cursor: bool,
    pub ghost_applied: bool,
    placed: bool,
    rec: Option<crate::capture::Recorder>,
    /// The transition being played (see `clickling_core::transitions`).
    trans: Option<Playing>,
    /// The pose drawn last (head, body) and the frames into it, if playing
    /// (see `clickling_core::tweens`).
    pose_cur: [&'static str; 2],
    pose_play: [Option<PoseFrames>; 2],
    last_shape: f64,
    pace: Pace,
}

/// Slow idle motion as drawn in the last frame (see `Pet::idle_wait`).
#[derive(Default)]
struct Pace {
    /// Rig points, window px.
    pts: Vec<[f32; 2]>,
    /// Breathing offset, window px.
    breath: f32,
    t: f64,
}

/// Pose frames being played on the head or the body.
struct PoseFrames {
    /// (asset key `tw:<file>`, ms)
    frames: Vec<(String, f64)>,
    start: f64,
    total: f64,
    from: &'static str,
    to: &'static str,
}

/// A transition being played.
struct Playing {
    event: &'static str,
    slot: String,
    start: f64,
    speed: f64,
    /// 0 whole character, 1 head, 2 body
    target: u8,
    hold: bool,
    total_ms: f64,
}

fn f(c: &Obj, k: &str, d: f64) -> f32 {
    c.get(k).and_then(Value::as_f64).unwrap_or(d) as f32
}
fn b(c: &Obj, k: &str, d: bool) -> bool {
    c.get(k).and_then(Value::as_bool).unwrap_or(d)
}
fn s<'a>(c: &'a Obj, k: &str) -> &'a str {
    c.get(k).and_then(Value::as_str).unwrap_or("")
}
fn hex3(sv: &str) -> [f32; 3] {
    let c = bubble::color(sv).unwrap_or(egui::Color32::BLACK);
    [c.r() as f32 / 255.0, c.g() as f32 / 255.0, c.b() as f32 / 255.0]
}

impl Pet {
    pub fn new(cfg: PetCfg, store: &Store) -> Pet {
        let geo = geometry(cfg.size);
        let id = cfg.char_id.clone();
        let title = format!("Clickling · {}", cfg.id);
        let ch = store.read(&id);
        let mut p = Pet {
            vid: ViewportId::from_hash_of(("pet", &cfg.id)),
            title,
            char_dir: store.dir_of(&id),
            eyes: clickling_core::eyes::Eyes::parse(&ch),
            gaze: Default::default(),
            ch,
            cfg,
            assets: None,
            loading: None,
            source: None,
            geo,
            off: [0.0, 0.0],
            moved_at: 0.0,
            seen: None,
            pos: [0.0, 0.0],
            pos_dirty: true,
            ppp: 1.0,
            down: false,
            press_at: 0.0,
            release_at: None,
            pose: Tween::fixed(0.0),
            pressed_vis: false,
            next_blink: 0.0,
            blink_until: 0.0,
            blink2_at: None,
            shiver_next: f64::INFINITY,
            shiver_body: [0.0; 3],
            shiver_head: [0.0; 3],
            drag: None,
            click_pitch: 1.0,
            held: false,
            held_face_until: 0.0,
            swing: Swing::default(),
            lift_fade: Tween::fixed(0.0),
            unlock_armed: -99.0,
            last_tap: -99.0,
            nod: None,
            nod_sign: 1.0,
            last_beat: -9.0,
            beat_n: 0,
            key_n: 0,
            key_times: Vec::new(),
            key_loop: None,
            last_key: -9.0,
            pat: Pat { follow: Tween::fixed(0.0), tilt: Tween::fixed(0.0), ..Default::default() },
            bubble: None,
            queue: Vec::new(),
            picker: Picker::default(),
            idle_next: 0.0,
            dolls: Dolls::default(),
            rig: RigView::default(),
            fx: Fx::default(),
            bb: BbImages::default(),
            pet_imgs: [None, None, None],
            float_tex: None,
            font_family: egui::FontFamily::Proportional,
            mask: None,
            mask_key: None,
            shape_dirty: true,
            hot: Vec::new(),
            menu: Default::default(),
            requests: Vec::new(),
            resting: false,
            list: Arc::new(DrawList::default()),
            t_ms0: 0.0,
            hover_inside: false,
            react_release: None,
            pending_patch: Vec::new(),
            solid_under_cursor: true,
            ghost_applied: false,
            placed: false,
            rec: None,
            trans: None,
            pose_cur: ["", ""],
            pose_play: [None, None],
            last_shape: 0.0,
            pace: Pace::default(),
        };
        p.reload(store);
        p
    }

    pub fn needs_first_place(&mut self) -> bool {
        !std::mem::replace(&mut self.placed, true)
    }

    pub fn reset_place(&mut self) {
        self.placed = false;
    }

    pub fn update_scale(&mut self, ppp: f32) {
        if (ppp - self.ppp).abs() < 0.01 {
            return;
        }
        let ratio = self.ppp / ppp;
        self.ppp = ppp;
        if self.placed {
            let [x, y] = self.base_pos();
            let at = self.geo.rescale_origin(pos2(x, y), ratio);
            self.place(at.x, at.y);
            self.pos_dirty = true;
            self.shape_dirty = true;
            if let Some(d) = &mut self.drag {
                // The grab offset is in points. Only the global motion
                // samples need converting, or a DPI change kicks the swing.
                d.last_x *= ratio;
                d.last_y *= ratio;
            }
        }
        self.rebuild();
    }

    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// Rig parts move: refresh the input region at most 4× a second.
    pub fn rig_moving(&mut self) -> bool {
        let now = crate::app::now();
        if self.rig.active() && now - self.last_shape > 0.25 {
            self.last_shape = now;
            return true;
        }
        false
    }

    pub fn flip_changed(&mut self) {
        self.shape_dirty = true;
    }

    pub fn rig_settings(&mut self, c: &Obj) {
        self.rig.update_settings(c);
    }

    /// Play the character's transition for `event`, if it has one.
    pub fn transition(&mut self, event: &'static str, now: f64) {
        let Some(a) = &self.assets else { return };
        let slot = format!("tr:{event}");
        let Some(im) = a.imgs.get(&slot) else { return };
        if im.frames.is_empty() || crate::app::reduce_motion() {
            return;
        }
        let list = clickling_core::transitions::parse(self.ch.get(clickling_core::transitions::KEY));
        let Some((_, t)) = list.into_iter().find(|(e, _)| e == event) else { return };
        let target = match t.target.as_str() {
            "head" => 1,
            "body" => 2,
            _ => 0,
        };
        self.trans = Some(Playing { event, slot, start: now, speed: t.speed, target, hold: t.hold, total_ms: im.src.total_ms() as f64 });
        self.shape_dirty = true;
    }

    /// Whether the state a held transition waits on is still going.
    fn trans_hold_active(&self, event: &str) -> bool {
        match event {
            "pickup" => self.held || self.drag.as_ref().is_some_and(|d| d.moved),
            "patStart" => self.pat.active,
            "sleep" => self.resting,
            _ => false,
        }
    }

    /// The transition frame to draw now: (asset slot, frame time ms, target).
    fn trans_view(&self, now: f64) -> Option<(String, f64, u8)> {
        let p = self.trans.as_ref()?;
        let el = (now - p.start) * 1000.0 * p.speed / 100.0;
        if el < p.total_ms {
            return Some((p.slot.clone(), el, p.target));
        }
        if p.hold && self.trans_hold_active(p.event) {
            return Some((p.slot.clone(), p.total_ms - 0.5, p.target));
        }
        None
    }

    /// Drop a finished transition; true while frames are still changing.
    fn trans_tick(&mut self, now: f64) -> bool {
        let Some(p) = &self.trans else { return false };
        let animating = (now - p.start) * 1000.0 * p.speed / 100.0 < p.total_ms;
        if self.trans_view(now).is_none() {
            self.trans = None;
            self.shape_dirty = true;
        }
        animating
    }

    /// The body picture for the current state.
    fn body_slot(&self) -> &'static str {
        if self.held && self.assets.as_ref().is_some_and(|a| a.imgs.contains_key("body2")) { "body2" } else { "body" }
    }

    /// Notice pose changes and start their frames; true while frames play.
    fn pose_tick(&mut self, now: f64) -> bool {
        let targets = [self.head_slot(now), self.body_slot()];
        let mut busy = false;
        for (i, to) in targets.into_iter().enumerate() {
            let from = self.pose_cur[i];
            if from != to {
                self.pose_cur[i] = to;
                if !from.is_empty() {
                    self.pose_start(i, from, to, now);
                }
            }
            if let Some(p) = &self.pose_play[i] {
                if (now - p.start) * 1000.0 >= p.total {
                    self.pose_play[i] = None;
                    self.shape_dirty = true;
                } else {
                    busy = true;
                }
            }
        }
        busy
    }

    /// Start the frames between two poses of the head (`i` 0) or body (1):
    /// the new pose's "in" frames, or else the old pose's "out" frames.
    fn pose_start(&mut self, i: usize, from: &'static str, to: &'static str, now: f64) {
        use clickling_core::tweens;
        let Some(a) = &self.assets else { return };
        let base = if i == 0 { "head1" } else { "body" };
        let mut list = if to != base { tweens::of(&self.ch, to).play(true) } else { Vec::new() };
        if list.is_empty() && from != base {
            list = tweens::of(&self.ch, from).play(false);
        }
        let frames: Vec<(String, f64)> = if crate::app::reduce_motion() {
            Vec::new()
        } else {
            list.into_iter().map(|f| (format!("tw:{}", f.file), f.ms)).filter(|(k, _)| a.imgs.get(k).is_some_and(|im| !im.frames.is_empty())).collect()
        };
        let total: f64 = frames.iter().map(|f| f.1).sum();
        let mut start = now;
        // Turned back partway through the same frames: run them backward
        // from the one showing now.
        if let Some(p) = &self.pose_play[i] {
            let el = (now - p.start) * 1000.0;
            if el < p.total && p.from == to && p.to == from && frames.iter().eq(p.frames.iter().rev()) {
                start = now - (p.total - el) / 1000.0;
            }
        }
        self.pose_play[i] = (total > 0.0).then_some(PoseFrames { frames, start, total, from, to });
        self.shape_dirty = true;
    }

    /// The pose frame to draw now on the head (0) or body (1): (asset key,
    /// how far toward the pose being entered, 0-1).
    fn pose_view(&self, i: usize, now: f64) -> Option<(&str, f32)> {
        let p = self.pose_play[i].as_ref()?;
        let el = (now - p.start) * 1000.0;
        if el >= p.total {
            return None;
        }
        let mut acc = 0.0;
        let k = p.frames.iter().position(|f| {
            acc += f.1;
            el < acc
        })?;
        let t = (k + 1) as f32 / (p.frames.len() + 1) as f32;
        let base = if i == 0 { "head1" } else { "body" };
        Some((p.frames[k].0.as_str(), if p.to == base { 1.0 - t } else { t }))
    }

    /// Play a pose's frames on the desktop: going in, the pose, coming back.
    pub fn preview_pose(&mut self, slot: &str, now: f64) {
        use clickling_core::tweens;
        let Some(&(pose, ..)) = tweens::POSES.iter().find(|p| p.0 == slot) else { return };
        let Some(a) = &self.assets else { return };
        let i = if pose.starts_with("head") { 0 } else { 1 };
        let t = tweens::of(&self.ch, pose);
        let key = |f: tweens::Frame| (format!("tw:{}", f.file), f.ms);
        let mut frames: Vec<(String, f64)> = t.play(true).into_iter().map(key).collect();
        frames.push((pose.to_string(), 600.0));
        frames.extend(t.play(false).into_iter().map(key));
        frames.retain(|(k, _)| a.imgs.contains_key(k));
        let total = frames.iter().map(|f| f.1).sum();
        self.pose_play[i] = Some(PoseFrames { frames, start: now, total, from: if i == 0 { "head1" } else { "body" }, to: pose });
        self.shape_dirty = true;
    }

    /// How long a blink shows: its frames going in, then the closed eyes.
    fn blink_s(&self) -> f64 {
        0.11 + clickling_core::tweens::of(&self.ch, "head3").in_.iter().map(|f| f.ms).sum::<f64>() / 1000.0
    }

    /// Enter or leave rest (the user is away).
    pub fn set_resting(&mut self, on: bool, now: f64) {
        if on == self.resting {
            return;
        }
        self.resting = on;
        self.transition(if on { "sleep" } else { "wake" }, now);
    }

    /// Start recording this pet's window (see [`crate::capture`]).
    pub fn start_rec(&mut self, r: crate::capture::Recorder) {
        self.rec = Some(r);
        if self.menu.open {
            self.menu.close(crate::app::now());
        }
    }

    pub fn cancel_rec(&mut self) {
        self.rec = None;
    }

    /// The recorded frames, once the recording is complete.
    pub fn take_rec(&mut self, now: f64) -> Option<Vec<crate::capture::RecFrame>> {
        if self.rec.as_ref().is_some_and(|r| r.finished(now)) {
            let r = self.rec.take().unwrap();
            return Some(std::mem::take(&mut *r.frames.lock().unwrap()));
        }
        None
    }

    fn rec_step(&mut self, ui: &egui::Ui, now: f64) {
        let Some(r) = &mut self.rec else { return };
        if r.fresh && now >= r.start {
            r.fresh = false;
            if r.show_extras {
                self.bubble = None;
            }
        }
        let Some(r) = &mut self.rec else { return };
        if r.want(now) {
            r.next = (r.next + r.interval).max(now + r.interval * 0.5);
            r.pending.store(true, std::sync::atomic::Ordering::Relaxed);
            let (frames, pending) = (r.frames.clone(), r.pending.clone());
            let win = [(self.pos[0] * self.ppp).round() as i32, (self.pos[1] * self.ppp).round() as i32];
            let ctx = ui.ctx().clone();
            let vid = self.vid;
            ui.ctx().request_screenshot(move |img| {
                crate::capture::Recorder::push(&frames, now, &img, win);
                pending.store(false, std::sync::atomic::Ordering::Relaxed);
                ctx.request_repaint_of(vid);
                ctx.request_repaint_of(egui::ViewportId::ROOT);
            });
        }
    }

    fn capturing(&self) -> bool {
        self.rec.as_ref().is_some_and(|r| crate::app::now() >= r.start - 0.05)
    }

    /// Still pictures leave out bubbles and particles.
    fn hide_extras(&self) -> bool {
        self.capturing() && self.rec.as_ref().is_some_and(|r| !r.show_extras)
    }

    /// Re-read the character and decode its pictures in the background.
    pub fn reload(&mut self, store: &Store) {
        let id = self.cfg.char_id.clone();
        store.invalidate(&id);
        self.ch = store.read(&id);
        self.source = Some((store.data_dir.clone(), store.rest.clone()));
        self.decode(false);
    }

    /// Decode the character's pictures in the background, for `poll_load`.
    fn decode(&mut self, rebuild: bool) {
        let Some((dir, rest)) = self.source.clone() else { return };
        let id = self.cfg.char_id.clone();
        let ch = self.ch.clone();
        let (txs, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let st = Store::with_key(&dir, rest);
            let decoded = CharAssets::decode(&st, &id, &ch);
            let font = if rebuild { None } else { ch.get("fontFile").and_then(Value::as_str).filter(|s| !s.is_empty()).and_then(|f| st.read_file(&id, f)) };
            let _ = txs.send(Loaded { ch, decoded, font, rebuild });
        });
        self.loading = Some(rx);
    }

    fn params(&self) -> Params {
        let c = &self.ch;
        let k = self.geo.size / 200.0;
        let floor = if b(c, "floorOn", true) && f(c, "floorDepth", 6.0) > 0.0 { 1.35 * f(c, "floorDepth", 6.0) * k / 2.0 } else { 0.0 };
        let neck = if b(c, "neckOn", true) && f(c, "neckDepth", 6.0) > 0.0 { 0.9 * f(c, "neckDepth", 6.0) * k } else { 0.0 };
        let ol = match s(c, "olMode") {
            "line" => 1,
            "glow" => 2,
            _ => 0,
        };
        Params { size: self.geo.size, ppp: self.ppp, floor_sigma: floor, neck_sigma: neck, outline: (ol, (f(c, "olWidth", 3.0) * self.geo.size / 200.0).max(0.5)) }
    }

    /// Poll background loading; build textures when ready. Returns true if (re)built.
    pub fn poll_load(&mut self, ctx: &egui::Context, tx: &Textures, fonts: &mut crate::app::Fonts) -> bool {
        if let Some(rx) = &self.loading {
            if let Ok(l) = rx.try_recv() {
                self.loading = None;
                if let Some(a) = self.assets.take() {
                    a.free(tx);
                }
                self.rig.clear(tx);
                let decoded = l.decoded;
                if !l.rebuild {
                    self.ch = l.ch;
                    self.eyes = clickling_core::eyes::Eyes::parse(&self.ch);
                    self.gaze = Default::default();
                    self.font_family = match l.font {
                        Some(bytes) => fonts.char_font(ctx, &self.cfg.char_id, bytes),
                        None => egui::FontFamily::Proportional,
                    };
                    let fam = bubble_family(&self.ch);
                    if !fam.is_empty() && fam != "@file" {
                        if let Some(ff) = fonts.system_family(ctx, &fam) {
                            self.font_family = ff;
                        }
                    }
                    // Bubble decoration and pat images as egui textures.
                    let tex = |slot: &str| {
                        decoded.get(slot).map(|d| {
                            let im = d.first();
                            let ci = egui::ColorImage::from_rgba_unmultiplied([im.width() as usize, im.height() as usize], im.as_raw());
                            ctx.load_texture(format!("{}-{slot}", self.cfg.id), ci, egui::TextureOptions::LINEAR)
                        })
                    };
                    self.bb = BbImages { tl: tex("bbTL"), tr: tex("bbTR"), bl: tex("bbBL"), br: tex("bbBR"), skin: tex("bbSkin") };
                    self.pet_imgs = [tex("petImg1"), tex("petImg2"), tex("petImg3")];
                }
                let assets = CharAssets::build(tx, &decoded, &self.ch, self.params());
                self.rig.sync(&self.ch, &decoded, tx, self.geo.size, self.ppp);
                self.assets = Some(assets);
                // Only the textures and small summaries are kept; decoding and
                // blurring leave large freed buffers in the heap.
                drop(decoded);
                #[cfg(all(target_os = "linux", target_env = "gnu"))]
                unsafe {
                    libc::malloc_trim(0);
                }
                self.mask_key = None;
                self.shape_dirty = true;
                if !l.rebuild {
                    self.trans = None;
                    self.transition("appear", crate::app::now());
                }
                return true;
            }
        }
        false
    }

    /// Rebuild textures for a new size, pixel density or shadow. The decoded
    /// pictures are not kept, so they are decoded again in the background;
    /// the current textures are drawn until the new ones are ready, and a
    /// load already under way builds for the newest settings.
    pub fn rebuild(&mut self) {
        let Some(a) = &self.assets else { return };
        if a.params == self.params() || self.loading.is_some() {
            return;
        }
        self.decode(true);
    }

    pub fn set_size(&mut self, size: f32) {
        let old = self.geo;
        let base = self.base_pos();
        let foot = [base[0] + old.w / 2.0, base[1] + old.bz + old.size];
        self.geo = geometry(size);
        self.cfg.size = self.geo.size;
        self.place(foot[0] - self.geo.w / 2.0, foot[1] - self.geo.bz - self.geo.size);
        self.pos_dirty = true;
        self.rebuild();
        self.shape_dirty = true;
    }

    /// Window size in points.
    pub fn win_size(&self) -> [f32; 2] {
        [self.geo.w, self.geo.h]
    }

    /// Put the character's full window at (x, y), including its transparent padding.
    pub fn place(&mut self, x: f32, y: f32) {
        let (pos, off) = crate::app::with_monitors(|m| self.geo.placement(pos2(x, y), m, self.ppp));
        self.set_off([off.x, off.y]);
        self.set_pos([pos.x, pos.y]);
    }

    fn set_off(&mut self, off: [f32; 2]) {
        if off != self.off {
            self.off = off;
            self.shape_dirty = true;
        }
    }

    fn set_pos(&mut self, pos: [f32; 2]) {
        if pos != self.pos {
            self.pos = pos;
            self.pos_dirty = true;
        }
        // Remember where the character is, even when only `off` changed.
        let base = self.base_pos();
        self.cfg.x = Some(base[0]);
        self.cfg.y = Some(base[1]);
        self.cfg.position_ppp = Some(self.ppp);
    }

    /// The window manager put the window somewhere else (or the user moved
    /// it): take that as the new place.
    pub fn moved_to(&mut self, at: [f32; 2]) {
        self.pos = at;
        let base = self.base_pos();
        self.place(base[0], base[1]);
    }

    /// A window point on the screen, without a global cursor: relative to
    /// where the window really is, not where it was last asked to go.
    fn screen_point(&self, p: Pos2) -> [f32; 2] {
        let at = self.seen.unwrap_or(self.pos);
        [p.x + at[0], p.y + at[1]]
    }

    /// Top-left of the character's full window.
    pub fn base_pos(&self) -> [f32; 2] {
        [self.pos[0] + self.off[0], self.pos[1] + self.off[1]]
    }

    fn bz(&self) -> f32 {
        self.geo.bz + self.off[1]
    }

    fn k(&self) -> f32 {
        self.geo.size / 200.0
    }

    fn flip(&self) -> f32 {
        if self.cfg.flip { -1.0 } else { 1.0 }
    }

    // ------------------------------------------------------------------
    // transforms (stack-local → window points)
    // ------------------------------------------------------------------

    fn stack_xf(&self) -> Affine {
        let size = self.geo.size;
        let x0 = (self.geo.w - size) / 2.0 + self.off[0];
        let y0 = self.bz();
        let origin = [size / 2.0, NECK * size];
        let (psx, psy, plop) = self.swing.stretch.scale(size);
        let sw = self.swing.a * self.flip();
        let m = Affine::translate(self.shiver_body[0], self.shiver_body[1])
            .then_apply(&Affine::rotate(self.shiver_body[2].to_radians()))
            .then_apply(&Affine::translate(0.0, plop))
            .then_apply(&Affine::rotate(sw))
            .then_apply(&Affine::scale(self.flip(), 1.0))
            .then_apply(&Affine::scale(psx, psy));
        Affine::translate(x0, y0).then_apply(&Affine::about(origin, &m))
    }

    fn breath_y(&self, ms: f64) -> f32 {
        let c = &self.ch;
        if !b(c, "breathe", true) || f(c, "breathAmp", 12.0) <= 0.0 {
            return 0.0;
        }
        let n = self.geo.size * f(c, "breathAmp", 12.0) / 1000.0;
        let dur = f(c, "breathMs", 3400.0).round().max(600.0) as f64;
        let p = ((ms % dur) / dur) as f32;
        if self.cfg.size > 0.0 && crate::app::lite() {
            let r = (n * self.ppp * 3.0).round().clamp(8.0, 16.0);
            let step = (p * r).floor();
            -n * (1.0 - (std::f32::consts::TAU * step / r).cos()) / 2.0
        } else if p < 0.5 {
            -n * Ease::IN_OUT.at(p * 2.0)
        } else {
            -n * Ease::IN_OUT.at(2.0 - p * 2.0)
        }
    }

    fn head_origin(&self) -> [f32; 2] {
        let ho = self.assets.as_ref().map(|a| a.head_origin).unwrap_or(0.68);
        [self.geo.size / 2.0, ho * self.geo.size]
    }

    /// bob · nod · pat · head, with `include_pat` = false for noPet props.
    fn head_chain(&self, now: f64, ms: f64, include_pat: bool) -> Affine {
        let o = self.head_origin();
        let bob = Affine::translate(0.0, self.breath_y(ms));
        let [ny, nr] = self.nod.as_ref().and_then(|t| t.sample(now)).unwrap_or([0.0, 0.0]);
        let nod = Affine::about(o, &Affine::translate(0.0, ny).then_apply(&Affine::rotate(nr.to_radians())));
        let k = self.k();
        let pat = if include_pat {
            let lag = (self.swing.hh - self.swing.a) * self.flip();
            let px = self.pat.follow.value(now) * f(&self.ch, "petSway", 3.0) * k;
            let pr = self.pat.tilt.value(now) * f(&self.ch, "petTilt", 3.0);
            Affine::about(o, &Affine::rotate(lag).then_apply(&Affine::translate(px, 0.0)).then_apply(&Affine::rotate(pr.to_radians())))
        } else {
            Affine::IDENTITY
        };
        let pv = self.pose.value(now);
        let depth = f(&self.ch, "depth", 5.0);
        let sq = f(&self.ch, "squash", 0.0);
        let press = Affine::translate(0.0, pv * depth * k).then_apply(&Affine::scale(1.0 + pv * sq / 200.0, 1.0 - pv * sq / 100.0));
        let shv = Affine::translate(self.shiver_head[0], self.shiver_head[1]).then_apply(&Affine::rotate(self.shiver_head[2].to_radians()));
        let head = Affine::about(o, &shv.then_apply(&press));
        bob.then_apply(&nod).then_apply(&pat).then_apply(&head)
    }

    // ------------------------------------------------------------------
    // events
    // ------------------------------------------------------------------

    fn sound_down(&mut self, audio: &mut Audio, up: bool) {
        // One pitch per click: the release sounds at the press's pitch.
        if !up {
            self.click_pitch = crate::audio::random_pitch(f(&self.ch, "soundPitch", 0.0) as f64);
        }
        let pitch = self.click_pitch;
        let c = &self.ch;
        if !b(c, "sound", true) || self.cfg.mute {
            return;
        }
        let vol = f(c, "volume", 0.45);
        if vol <= 0.0 {
            return;
        }
        let ty = s(c, "soundType");
        if ty == "custom" {
            if up {
                return;
            }
            let mut files: Vec<String> = vec![s(c, "soundFile").to_string()];
            if let Some(m) = c.get("soundMore").and_then(Value::as_array) {
                files.extend(m.iter().filter_map(|v| v.as_str().map(String::from)));
            }
            files.retain(|x| !x.is_empty());
            if files.is_empty() {
                return;
            }
            let i = rand::random_range(0..files.len());
            let _ = audio.file(&self.char_dir.join(&files[i]), vol, pitch);
            return;
        }
        audio.click(if ty.is_empty() { "click" } else { ty }, up, vol, pitch);
    }

    fn dolls_env<'a>(c: &'a Obj, a: &'a CharAssets, size: f32, now: f64, ms: f64) -> dolls::Env<'a> {
        dolls::Env { c, assets: a, size, now, ms, blink_ms: f(c, "blinkMs", 4200.0) }
    }

    pub fn press(&mut self, now: f64, ms: f64, audio: &mut Audio) {
        crate::react::quiet(260);
        self.pat_rest(now);
        self.held_face_until = 0.0;
        self.transition("click", now);
        let hold = f(&self.ch, "hold", 110.0);
        let dur = (0.6 * hold).max(40.0) as f64 / 1000.0;
        if self.down {
            self.pose = Tween::fixed(0.0);
        }
        self.pose.go(1.0, now, dur, Ease(0.32, 0.86, 0.4, 1.0));
        self.down = true;
        self.press_at = now;
        self.release_at = None;
        self.pressed_vis = true;
        self.blink_until = 0.0;
        self.blink2_at = None;
        self.shiver_next = now + 0.28;
        self.sound_down(audio, false);
        if let Some(a) = &self.assets {
            let env = Self::dolls_env(&self.ch, a, self.geo.size, now, ms);
            self.dolls.press(&env);
        }
        self.rig.press("down", now);
    }

    pub fn release(&mut self, now: f64) {
        if !self.down {
            return;
        }
        self.down = false;
        let hold = f(&self.ch, "hold", 110.0) as f64 / 1000.0;
        self.release_at = Some(now + (hold - (now - self.press_at)).max(0.0));
        self.shiver_next = f64::INFINITY;
        self.shiver_body = [0.0; 3];
        self.shiver_head = [0.0; 3];
    }

    fn do_release(&mut self, now: f64, ms: f64, audio: &mut Audio) {
        let hold = f(&self.ch, "hold", 110.0);
        let dur = (0.6 * hold).max(40.0) as f64 / 1000.0;
        self.pose.go(0.0, now, dur, Ease(0.32, 0.86, 0.4, 1.0));
        self.pressed_vis = false;
        if let Some(a) = &self.assets {
            let env = Self::dolls_env(&self.ch, a, self.geo.size, now, ms);
            self.dolls.release(&env);
        }
        self.rig.press("up", now);
        self.sound_down(audio, true);
        self.schedule_blink(now);
    }

    fn schedule_blink(&mut self, now: f64) {
        let bm = f(&self.ch, "blinkMs", 4200.0);
        self.next_blink = if bm >= 300.0 { now + (bm * (0.55 + 0.9 * rand::random::<f32>())) as f64 / 1000.0 } else { f64::INFINITY };
    }

    /// Show a line from `key`.
    pub fn say(&mut self, key: &str, now: f64, audio: &mut Audio) {
        if !b(&self.ch, "bubble", true) {
            return;
        }
        let Some(text) = self.picker.pick(&self.ch, key) else { return };
        let style_id = lines::style_of(&self.ch, key, &text);
        let st = bubble::resolve(&self.ch, &style_id, &crate::app::bubble_theme(), crate::app::reduce_motion());
        let mut bb = Bubble::new(&text, st, now, f(&self.ch, "bubbleMs", 1500.0), key);
        if b(&self.ch, "lineSoundOn", true) && !self.cfg.mute {
            if let Some((file, a, bb_, v)) = lines::sound_of(&self.ch, key, &text) {
                let gain = (v as f32 * f(&self.ch, "lineSoundVol", 1.0)).clamp(0.0, 4.0);
                if let Some(d) = audio.line(&self.char_dir.join(file), a, bb_, gain) {
                    crate::react::quiet((d * 1000.0) as u64);
                    bb.hold_for_sound(now + d);
                }
            }
        }
        self.bubble = Some(bb);
    }

    /// Show raw text (system messages).
    pub fn say_raw(&mut self, text: &str, now: f64, ms: f32) {
        self.say_styled(text, "", now, ms);
    }

    /// Show `text` in the named bubble style (`""` = the default style).
    pub fn say_styled(&mut self, text: &str, style: &str, now: f64, ms: f32) {
        let st = bubble::resolve(&self.ch, style, &crate::app::bubble_theme(), crate::app::reduce_motion());
        self.bubble = Some(Bubble::raw(text, st, now, ms));
    }

    /// A reminder: shows until clicked.
    pub fn remind(&mut self, ev: &crate::remind::Event, group_name: Option<&str>, now: f64, audio: &mut Audio, sound: Option<(&str, f32)>) {
        let phase_key = |phase: &str| {
            if !ev.group.is_empty() {
                let k = format!("sp_{}_{phase}", ev.group);
                if !lines::pool(&self.ch, &k).is_empty() {
                    return k;
                }
            }
            format!("sp_{}_{phase}", ev.kind)
        };
        let key = phase_key("before");
        let title = match ev.kind {
            "pill" => "Medicine time",
            "water" => "Water time",
            "todo" => "To-do",
            _ => "Reminder",
        };
        let icon = match ev.kind {
            "pill" => "💊",
            "water" => "💧",
            "todo" => "✅",
            _ => "⏰",
        };
        let mut header = format!("{icon} {}", group_name.filter(|g| !g.is_empty()).unwrap_or(title));
        if !ev.memo.is_empty() {
            header += &format!(" · {}", ev.memo);
            if ev.kind == "todo" && ev.left > 1 {
                header += &format!(" +{}", ev.left - 1);
            }
        }
        let tm = ev.slot.clone();
        let mut footer = (if ev.kind == "pill" { "Click: \"Taken\"" } else { "Click to close" }).to_string();
        if !tm.is_empty() {
            footer += &format!(" · {tm}");
        }
        let line = self.picker.pick(&self.ch, &key);
        let style_id = line.as_deref().map(|l| lines::style_of(&self.ch, &key, l)).unwrap_or_default();
        let st = bubble::resolve(&self.ch, &style_id, &crate::app::bubble_theme(), crate::app::reduce_motion());
        // Without lines of its own the character shows the header itself
        // (icon, title, memo) as the message.
        let text = line.as_deref().map(|l| lines::fill_memo(l, &ev.memo)).unwrap_or_else(|| header.clone());
        let mut bb = Bubble::raw(&text, st, now, 1e9);
        bb.remind = Some(bubble::Remind { header, footer, kind: ev.kind.to_string(), key: ev.key.clone(), slot: ev.slot.clone(), icon_only: line.is_none() });
        if let Some((kind, vol)) = sound {
            if !self.cfg.mute {
                audio.chime(kind, vol);
            }
        }
        let same_kind = self.bubble.as_ref().and_then(|b| b.remind.as_ref()).is_some_and(|r| r.kind == ev.kind && ev.kind != "pill");
        if self.bubble.as_ref().is_some_and(|b| b.remind.is_some()) && !same_kind {
            self.queue.push(bb);
        } else {
            self.bubble = Some(bb);
        }
    }

    fn remind_clicked(&mut self, now: f64, ms: f64, audio: &mut Audio) {
        let Some(bb) = self.bubble.take() else { return };
        let Some(rm) = bb.remind else { return };
        if rm.kind == "pill" {
            self.requests.push(Request::RemindDone { kind: rm.kind.clone(), slot: rm.slot.clone() });
        }
        self.press(now, ms, audio);
        self.say("lines", now, audio);
        self.release(now);
        if rm.kind != "todo" {
            let key = format!("sp_{}_after", rm.kind);
            if let Some(l) = self.picker.pick(&self.ch, &key) {
                let text = lines::fill_memo(&l, rm.header.split(" · ").nth(1).unwrap_or(""));
                let style = lines::style_of(&self.ch, &key, &l);
                let st = bubble::resolve(&self.ch, &style, &crate::app::bubble_theme(), crate::app::reduce_motion());
                self.bubble = Some(Bubble::raw(&text, st, now, (f(&self.ch, "bubbleMs", 1500.0)).max(2200.0)));
            } else {
                self.react_motion("beat", 1.0, 0.45, now, ms);
            }
        }
        if !self.queue.is_empty() {
            let mut q = self.queue.remove(0);
            q.start = now + 1.6;
            q.until = q.start + 1e9;
            self.queue.insert(0, q);
        }
    }

    /// beat / key motion (Motion.build).
    pub fn react_motion(&mut self, kind: &str, strength: f32, interval: f32, now: f64, ms: f64) {
        if self.down || self.release_at.is_some() || self.drag.as_ref().is_some_and(|d| d.moved) {
            return;
        }
        let keyk = kind == "key";
        let m = self.ch.get(if keyk { "keyMotion" } else { "beatMotion" }).cloned().unwrap_or(Value::Null);
        let mf = |k: &str, d: f64| m.get(k).and_then(Value::as_f64).unwrap_or(d) as f32;
        let style = m.get("style").and_then(Value::as_str).unwrap_or(if keyk { "bob" } else { "nod" }).to_string();
        if keyk {
            let fast = m.get("fast").and_then(Value::as_str).unwrap_or("cap");
            let gap = match fast {
                "all" => 0.07,
                "loop" => 0.12,
                _ => mf("gap", 200.0) as f64 / 1000.0,
            };
            if fast == "loop" && style != "press" {
                self.key_times.retain(|t| now - t < 1.2);
                self.key_times.push(now);
                if self.key_times.len() >= 4 {
                    let n = self.key_times.len();
                    let avg = (self.key_times[n - 1] - self.key_times[0]) / (n - 1) as f64;
                    let dur = (2.2 * avg * 1000.0).clamp(260.0, 480.0) / 1000.0;
                    self.key_loop = Some((dur, now));
                    if self.nod.as_ref().is_none_or(|t| !t.looped) {
                        let keys = self.motion_keys(&style, &m, true, 1.0);
                        self.nod = Some(Track::new(keys, now, dur).looped());
                    }
                    return;
                }
            }
            if now - self.last_key < gap {
                return;
            }
            self.last_key = now;
            self.key_n += 1;
            if let Some(a) = &self.assets {
                let env = Self::dolls_env(&self.ch, a, self.geo.size, now, ms);
                self.dolls.key(&env);
            }
            self.rig.key(now);
        } else {
            if now - self.last_beat < 0.15 || self.nod.as_ref().is_some_and(|t| t.looped) {
                return;
            }
            self.last_beat = now;
            self.beat_n += 1;
            if let Some(a) = &self.assets {
                let env = Self::dolls_env(&self.ch, a, self.geo.size, now, ms);
                self.dolls.beat(&env, strength);
            }
            self.rig.beat(strength, now);
        }
        let be = mf("blinkEvery", 0.0) as u32;
        let n = if keyk { self.key_n } else { self.beat_n };
        if be > 0 && n % be == 0 && !self.down {
            self.blink_until = now + self.blink_s();
        }
        // Let predicted beats fade all the way to rest. Confirmed beats
        // retain the usual minimum sway even at the lowest sensitivity.
        let u = if keyk {
            1.0
        } else {
            let base = (0.55 + 0.45 * strength.min(1.0)) * strength.max(1.0);
            base * (strength / 0.45).min(1.0)
        };
        let dur = mf("dur", 0.0);
        // Use the full beat for the automatic sway. An explicit character
        // duration still wins, including short percussive bobs.
        let dur = if dur > 0.0 { dur } else if keyk { 150.0 } else { 1000.0 * interval };
        if style == "press" {
            let hold = dur.clamp(60.0, if keyk { 90.0 } else { 130.0 }) as f64 / 1000.0;
            let hd = (0.6 * f(&self.ch, "hold", 110.0)).max(40.0) as f64 / 1000.0;
            self.pose.go(1.0, now, hd, Ease(0.32, 0.86, 0.4, 1.0));
            self.pressed_vis = true;
            self.release_at = None;
            self.react_release = Some(now + hold);
            return;
        }
        let mut keys = self.motion_keys(&style, &m, keyk, u);
        // When a second pulse arrives early, continue from the visible pose.
        if let Some(pose) = self.nod.as_ref().and_then(|t| t.sample(now)) {
            keys[0].v = pose;
        }
        self.nod = Some(Track::new(keys, now, dur as f64 / 1000.0));
    }

    fn motion_keys(&mut self, style: &str, m: &Value, keyk: bool, u: f32) -> Vec<crate::anim::Key<2>> {
        let mf = |k: &str, d: f64| m.get(k).and_then(Value::as_f64).unwrap_or(d) as f32;
        let amp = mf("amp", 1.0);
        let s = self.geo.size / 200.0;
        self.nod_sign = -self.nod_sign;
        let sign = self.nod_sign;
        let h = if keyk { 0.38 } else { 0.3 };
        let e1 = Ease(0.2, 0.6, 0.4, 1.0);
        let e2 = Ease(0.4, 0.0, 0.4, 1.0);
        match style {
            "bob" => {
                let dy = -4.0 * amp * u * if keyk { 0.7 } else { 1.4 };
                vec![key(0.0, [0.0, 0.0], e1), key(h, [dy * s, 0.0], e2), key((h + 0.4f32).min(0.85), [-0.3 * dy * s, 0.0], e2), key(1.0, [0.0, 0.0], e2)]
            }
            "custom" => {
                let alt = m.get("alt").and_then(Value::as_bool).unwrap_or(!keyk);
                let dy = mf("dy", 3.2) * u;
                let rot = mf("rot", 2.6) * u * if alt { sign } else { 1.0 };
                vec![key(0.0, [0.0, 0.0], e1), key(h, [dy * s, rot], e2), key(1.0, [0.0, 0.0], e2)]
            }
            _ => {
                let dy = 3.2 * amp * u * if keyk { 0.7 } else { 1.4 };
                let rot = if keyk { 1.2 } else { 3.6 } * amp * u * sign;
                vec![key(0.0, [0.0, 0.0], e1), key(h, [dy * s, rot], e2), key(1.0, [0.0, 0.0], e2)]
            }
        }
    }

    // ------------------------------------------------------------------
    // drag
    // ------------------------------------------------------------------

    fn drag_start(&mut self, cursor: [f32; 2], now: f64) {
        self.drag = Some(Drag { start_cursor: cursor, start_win: self.base_pos(), last_t: now, last_x: cursor[0], last_y: cursor[1], ..Default::default() });
    }

    fn hold_start(&mut self, now: f64) {
        if self.ch.get("dragOn") != Some(&Value::Bool(true)) {
            return;
        }
        self.held = true;
        self.lift_fade.go(0.55, now, 0.18, Ease::EASE);
        if !crate::app::reduce_motion() {
            self.swing.stretch.impulse(0.65);
        }
        self.swing.last_t = now;
        self.rig.lift(1.0, 0.0, &self.lift_opts(), now);
    }

    fn hold_end(&mut self, now: f64) {
        if !self.held {
            return;
        }
        self.held = false;
        self.held_face_until = now + 0.32;
        self.lift_fade.go(0.0, now, 0.12, Ease::OUT);
        let wob = f(&self.ch, "dropWobble", 100.0).clamp(0.0, 200.0) / 100.0;
        let mut sgn = -self.swing.hh.signum();
        if self.swing.hh.abs() < 1e-3 {
            sgn = -self.swing.a.signum();
        }
        if self.swing.hh.abs() < 1e-3 && self.swing.a.abs() < 1e-3 {
            self.swing.alt = if self.swing.alt > 0.0 { -1.0 } else { 1.0 };
            sgn = self.swing.alt;
        }
        self.swing.hw += 2.6 * wob * sgn;
        // Carry angular momentum into the landing instead of snapping upright.
        self.swing.vx = 0.0;
        if !crate::app::reduce_motion() {
            let amount = f(&self.ch, "dropSquish", 100.0).clamp(0.0, 200.0) / 100.0;
            self.swing.stretch.impulse(-1.6 * amount);
        }
        self.swing.last_t = now;
        self.rig.lift(0.0, 0.0, &self.lift_opts(), now);
    }

    fn lift_opts(&self) -> LiftOpts {
        LiftOpts::from_char(&self.ch)
    }

    fn step_swing(&mut self, now: f64) {
        let dt = ((now - self.swing.last_t) as f32).clamp(0.0, 0.05);
        self.swing.last_t = now;
        let o = f(&self.ch, "dragSwing", 100.0) / 100.0;
        if now - self.swing.last_move > 0.06 {
            self.swing.vx *= (-10.0 * dt).exp();
        }
        let i = 0.08 + 0.62 * o.min(1.0) + 0.3 * (o - 1.0).max(0.0);
        let target = if self.held { i * ((self.swing.vx / self.geo.size) * 0.11 * o / i).tanh() } else { 0.0 };
        let steps = (dt * 240.0).ceil().max(1.0) as usize;
        let h = dt / steps as f32;
        let (spring, damping) = if self.held { (38.0, 7.5) } else { (240.0, 26.0) };
        let sw = &mut self.swing;
        for _ in 0..steps {
            sw.stretch.step(h);
            sw.w += (spring * (target - sw.a) - damping * sw.w) * h;
            sw.a += sw.w * h;
            sw.hw += (40.0 * (0.55 * sw.a - sw.hh) - 6.0 * sw.hw) * h;
            sw.hh += sw.hw * h;
        }
        if self.held {
            let a = self.swing.a;
            self.rig.lift(1.0, a, &self.lift_opts(), now);
        }
    }

    fn swing_active(&self) -> bool {
        let s = &self.swing;
        self.held || s.a.abs() + s.w.abs() + s.hh.abs() + s.hw.abs() > 0.001 || s.stretch.active()
    }

    // ------------------------------------------------------------------
    // pat
    // ------------------------------------------------------------------

    fn pat_rest(&mut self, now: f64) {
        if self.pat.active {
            self.pat.active = false;
            self.transition("patEnd", now);
            self.pat.follow.go(0.0, now, 0.72, Ease(0.4, 0.0, 0.2, 1.0));
            self.pat.tilt.go(0.0, now, 0.72, Ease(0.4, 0.0, 0.2, 1.0));
            self.pat.face_until = now + 0.42;
        }
        self.pat.active_until = 0.0;
    }

    fn in_pat_area(&self, p: Pos2) -> bool {
        let Some(a) = &self.assets else { return false };
        let (sx, sy) = self.stack_origin();
        let mut fx = (p.x - sx) / self.geo.size;
        let fy = (p.y - sy) / self.geo.size;
        if self.cfg.flip {
            fx = 1.0 - fx;
        }
        if !(0.0..1.0).contains(&fx) || !(0.0..1.0).contains(&fy) {
            return false;
        }
        if s(&self.ch, "petArea") == "head" {
            if let Some(g) = &a.pat_area {
                let n = 96;
                let (cx, cy) = ((fx * n as f32) as i32, (fy * n as f32) as i32);
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        let (x, y) = (cx + dx, cy + dy);
                        if x >= 0 && y >= 0 && x < n && y < n && g[(y * n + x) as usize] {
                            return true;
                        }
                    }
                }
                return false;
            }
            if let Some(hb) = a.boxes(false).headb {
                return fx >= hb[0] && fx < hb[0] + hb[2] && fy >= hb[1] && fy < hb[1] + hb[3];
            }
        }
        self.solid_at(p)
    }

    fn pat_move(&mut self, p: Pos2, now: f64, ms: f64, ctx: &egui::Context, audio: &mut Audio) {
        if self.ch.get("petOn") != Some(&Value::Bool(true)) || self.down || self.drag.is_some() || self.menu.open {
            return;
        }
        if !self.in_pat_area(p) {
            return;
        }
        let pt = &mut self.pat;
        if now - pt.last_t > 0.3 {
            pt.last = None;
            pt.sx = 0;
            pt.sy = 0;
        }
        let Some(last) = pt.last else {
            pt.last = Some(p);
            pt.last_t = now;
            return;
        };
        let d = p - last;
        if d.length() < 0.5 {
            return;
        }
        pt.last = Some(p);
        pt.last_t = now;
        if d.x.abs() > 1.5 {
            let sg = d.x.signum() as i8;
            if pt.sx != 0 && sg != pt.sx {
                pt.rev_at = now;
            }
            pt.sx = sg;
        }
        if d.y.abs() > 1.5 {
            let sg = d.y.signum() as i8;
            if pt.sy != 0 && sg != pt.sy {
                pt.rev_at = now;
            }
            pt.sy = sg;
        }
        if now - pt.rev_at > 0.9 {
            return;
        }
        // Rubbing.
        if pt.active_until < now {
            pt.next_spawn = now + 0.12;
        }
        pt.active_until = now + 0.45;
        if !pt.active {
            pt.session_start = now;
        }
        if now - pt.session_last > 0.7 {
            pt.session_start = now;
        }
        pt.session_last = now;
        let started = !pt.active;
        pt.active = true;
        if started {
            self.transition("patStart", now);
        }
        let tb = self.talk_rect();
        let o = ((p.x - tb.center().x) / (tb.width() / 2.0).max(1.0)).clamp(-1.0, 1.0) * self.flip();
        self.pat.follow.go(o, now, 0.22, Ease(0.25, 0.8, 0.35, 1.0));
        self.pat.tilt.go(o, now, 0.22, Ease(0.25, 0.8, 0.35, 1.0));
        self.pat.face_until = now + 0.48 + 0.42;
        if let Some(a) = &self.assets {
            let env = Self::dolls_env(&self.ch, a, self.geo.size, now, ms);
            self.dolls.petting(&env);
        }
        self.rig.pet(now);
        // pat lines
        let gap = f(&self.ch, "patLineGap", 8.0).max(3.0) as f64;
        if now - self.pat.session_start >= 0.5 && now - self.pat.last_line >= gap {
            let other = self.bubble.as_ref().is_some_and(|b| b.source != "patLines");
            if !other {
                self.pat.last_line = now;
                self.say("patLines", now, audio);
            }
        }
        let _ = ctx;
    }

    // ------------------------------------------------------------------
    // geometry helpers in window points
    // ------------------------------------------------------------------

    fn stack_origin(&self) -> (f32, f32) {
        ((self.geo.w - self.geo.size) / 2.0 + self.off[0], self.bz())
    }

    fn box_rect(&self, frac: Option<[f32; 4]>) -> Rect {
        let (sx, sy) = self.stack_origin();
        let size = self.geo.size;
        match frac {
            Some(b) => Rect::from_min_size(pos2(sx + b[0] * size, sy + b[1] * size), vec2(b[2] * size, b[3] * size)),
            None => Rect::from_min_size(pos2(sx, sy), vec2(size, size)),
        }
    }

    pub fn talk_rect(&self) -> Rect {
        let bx = self.assets.as_ref().map(|a| *a.boxes(self.cfg.flip)).unwrap_or_default();
        self.box_rect(bx.talk.or(bx.vis))
    }

    pub fn core_rect(&self) -> Rect {
        let bx = self.assets.as_ref().map(|a| *a.boxes(self.cfg.flip)).unwrap_or_default();
        self.box_rect(bx.core.or(bx.vis))
    }

    fn head_x(&self) -> f32 {
        let bx = self.assets.as_ref().map(|a| *a.boxes(self.cfg.flip)).unwrap_or_default();
        match bx.headb {
            Some(h) => self.box_rect(Some(h)).center().x,
            None => self.talk_rect().center().x,
        }
    }

    /// Is the point (window points) on a visible pixel of the character?
    pub fn solid_at(&self, p: Pos2) -> bool {
        let Some(a) = &self.assets else { return false };
        let (sx, sy) = self.stack_origin();
        let mut fx = (p.x - sx) / self.geo.size;
        let fy = (p.y - sy) / self.geo.size;
        if self.cfg.flip {
            fx = 1.0 - fx;
        }
        if !(0.0..1.0).contains(&fx) || !(0.0..1.0).contains(&fy) {
            return self.rig.solid_at(p);
        }
        for slot in ["body", "head1", "head2"] {
            if let Some(i) = a.imgs.get(slot) {
                if i.src.alpha_at(fx, fy) > 12 {
                    return true;
                }
            }
        }
        for (_, l, _) in LAYERS {
            if let Some(i) = a.imgs.get(l) {
                if i.src.alpha_at(fx, fy) > 12 {
                    return true;
                }
            }
        }
        self.rig.solid_at(p)
    }

    /// Is there a visible pixel of the character within a few points of
    /// `p`? The pictures breathe and bob a little, so allow some slack.
    pub fn solid_near(&self, p: Pos2) -> bool {
        const R: f32 = 3.0;
        [(0.0, 0.0), (R, 0.0), (-R, 0.0), (0.0, R), (0.0, -R)].iter().any(|(dx, dy)| self.solid_at(p + vec2(*dx, *dy)))
    }

    /// Mask cell lookup (window points).
    pub fn mask_at(&self, p: Pos2) -> bool {
        let Some((gw, gh, bits)) = &self.mask else { return true };
        let [w, h] = [self.geo.w, self.geo.h];
        // The mask covers the character's full window.
        let x = (((p.x - self.off[0]) / w) * *gw as f32).floor() as i32;
        let y = (((p.y - self.off[1]) / h) * *gh as f32).floor() as i32;
        x >= 0 && y >= 0 && (x as usize) < *gw && (y as usize) < *gh && bits[y as usize * gw + x as usize]
    }

    pub fn rebuild_mask(&mut self) {
        let g = &self.geo;
        let key = ([g.w.to_bits(), g.h.to_bits(), g.size.to_bits(), g.bz.to_bits()], self.cfg.flip);
        if self.mask.is_some() && self.mask_key == Some(key) {
            return;
        }
        self.mask_key = Some(key);
        if let Some(a) = &self.assets {
            let m = a.hit_mask(&self.ch, self.geo.w, self.geo.h, self.geo.size, self.geo.bz, self.cfg.flip);
            self.mask = Some(m);
        }
    }

    /// The input region: mask cells (+ hot rects), in window physical px.
    pub fn input_rects(&self) -> Vec<[i32; 4]> {
        let mut out = Vec::new();
        let ppp = self.ppp;
        if let Some((gw, gh, bits)) = &self.mask {
            let cw = self.geo.w / *gw as f32;
            let ch = self.geo.h / *gh as f32;
            for y in 0..*gh {
                let mut x = 0;
                while x < *gw {
                    if bits[y * gw + x] {
                        let x0 = x;
                        while x < *gw && bits[y * gw + x] {
                            x += 1;
                        }
                        let ry = y as f32 * ch + self.off[1];
                        let rx = x0 as f32 * cw + self.off[0];
                        out.push([(rx * ppp).floor() as i32, (ry * ppp).floor() as i32, ((x - x0) as f32 * cw * ppp).ceil() as i32 + 1, (ch * ppp).ceil() as i32 + 1]);
                    } else {
                        x += 1;
                    }
                }
            }
        }
        out.extend(self.hot_rects_px());
        for r in self.rig.bounds_px() {
            out.push([r[0].floor() as i32, r[1].floor() as i32, r[2].ceil() as i32 + 1, r[3].ceil() as i32 + 1]);
        }
        let _ = ppp;
        out
    }

    /// Hot rects (reminder bubble, menu) in window physical px.
    pub fn hot_rects_px(&self) -> Vec<[i32; 4]> {
        let ppp = self.ppp;
        self.hot.iter().map(|r| [(r.min.x * ppp) as i32, (r.min.y * ppp) as i32, (r.width() * ppp).ceil() as i32, (r.height() * ppp).ceil() as i32]).collect()
    }

    // ------------------------------------------------------------------
    // frame
    // ------------------------------------------------------------------

    /// Run one frame. Returns seconds until the next wanted repaint.
    #[allow(clippy::too_many_arguments)]
    pub fn frame(&mut self, ui: &mut egui::Ui, now: f64, tx: &Textures, shared: &crate::gfx::SharedRenderer, audio: &mut Audio, cursor: Option<[f32; 2]>) -> f64 {
        let ctx = ui.ctx().clone();
        if self.t_ms0 == 0.0 {
            self.t_ms0 = now;
            self.schedule_blink(now);
            self.idle_next = 0.0;
        }
        let ms = (now - self.t_ms0) * 1000.0;
        let mut wake = f64::INFINITY;
        let busy_anim;

        // ---------------- input ----------------
        let (pointer, pressed, released, sec, any_down, moved) = ui.input(|i| {
            (
                i.pointer.latest_pos(),
                i.pointer.primary_pressed(),
                i.pointer.primary_released(),
                i.pointer.secondary_pressed(),
                i.pointer.primary_down(),
                i.pointer.delta() != egui::Vec2::ZERO,
            )
        });
        let button_pos = |down| ui.input(|i| primary_button_pos(&i.events, down));
        let press_pos = pressed.then(|| button_pos(true).or(pointer)).flatten();
        let esc = ui.input(|i| i.key_pressed(egui::Key::Escape));
        let hover = ui.input(|i| i.pointer.hover_pos());
        self.hover_inside = hover.is_some();
        // Bubble/menu clicks first.
        let mut consumed = false;
        if pressed {
            if let Some(p) = press_pos {
                if self.menu.open {
                    if let Some(act) = self.menu.click(p, now) {
                        self.menu_action(&act, now, audio);
                    }
                    consumed = true;
                } else if let (Some(bb), Some(r)) = (&self.bubble, self.bubble.as_ref().and_then(|b| b.rect())) {
                    if r.expand(4.0).contains(p) {
                        if bb.remind.is_some() {
                            self.remind_clicked(now, ms, audio);
                        } else {
                            self.bubble = None;
                        }
                        consumed = true;
                    }
                }
            }
        }
        if esc && self.menu.open {
            self.menu.close(now);
        }
        if sec {
            if let Some(p) = pointer {
                self.drag = None;
                if self.down {
                    self.release(now);
                }
                if self.menu.open {
                    self.menu.close(now);
                } else if self.on_stack(p) {
                    self.menu.open_at(self.menu_items(), self.menu_center(), self.geo.size, now, crate::app::radial());
                    self.pat_rest(now);
                }
            }
        }
        if pressed && !consumed && !crate::app::ghost() {
            if let Some(p) = press_pos {
                if self.on_stack(p) && (self.solid_at(p) || !self.cfg.click_through) {
                    let cur = self.screen_point(p);
                    // double-tap unlock
                    if self.cfg.lock && now - self.last_tap < 0.45 && now - self.unlock_armed < 5.0 {
                        self.cfg.lock = false;
                        self.requests.push(Request::Save);
                        self.say_raw("Unlocked. You can move me again.", now, 2200.0);
                    }
                    self.last_tap = now;
                    self.press(now, ms, audio);
                    self.drag_start(cur, now);
                    if self.menu.open {
                        self.menu.close(now);
                    }
                }
            }
        }
        // drag motion
        let pointer_screen = if released {
            button_pos(false).map(|p| self.screen_point(p))
        } else {
            cursor.or_else(|| pointer.map(|p| self.screen_point(p)))
        };
        if let Some(d) = &mut self.drag {
            if any_down || released {
                let cur = pointer_screen;
                if let Some(cur) = cur {
                    let dx = cur[0] - d.start_cursor[0];
                    let dy = cur[1] - d.start_cursor[1];
                    if !d.moved && dx.abs() + dy.abs() >= 4.0 {
                        if self.cfg.lock {
                            if dx.abs() + dy.abs() > 12.0 && !d.locked_warned {
                                d.locked_warned = true;
                                self.unlock_armed = now;
                                let st = bubble::resolve(&self.ch, "", &crate::app::bubble_theme(), crate::app::reduce_motion());
                                self.bubble = Some(Bubble::raw("I'm pinned in place. Double-click to unpin.", st, now, 2800.0));
                            }
                        } else {
                            d.moved = true;
                        }
                        if d.moved {
                            // drag starts: cancel press
                            self.shiver_next = f64::INFINITY;
                            self.shiver_body = [0.0; 3];
                            self.shiver_head = [0.0; 3];
                            self.down = false;
                            self.release_at = None;
                            self.pose.go(0.0, now, 0.07, Ease::OUT);
                            self.pressed_vis = false;
                            if let Some(a) = &self.assets {
                                let env = Self::dolls_env(&self.ch, a, self.geo.size, now, ms);
                                self.dolls.cancel_press(&env);
                            }
                            if self.bubble.as_ref().is_some_and(|b| b.remind.is_none()) {
                                self.bubble = None;
                            }
                            self.hold_start(now);
                            self.transition("pickup", now);
                        }
                    }
                    if let Some(d) = &mut self.drag {
                        if d.moved {
                            let nx = d.start_win[0] + dx;
                            let ny = d.start_win[1] + dy;
                            let dt = (now - d.last_t).min(0.1);
                            if dt > 0.004 {
                                let inst = (cur[0] - d.last_x) / (dt as f32).max(0.004);
                                let instv = (cur[1] - d.last_y) / (dt as f32).max(0.004);
                                self.swing.vx += (inst - self.swing.vx) * (1.0 - (-(dt as f32) / 0.08).exp());
                                self.swing.last_move = now;
                                let flip = if self.cfg.flip { -1.0 } else { 1.0 };
                                self.rig.drag(inst / self.geo.size * flip, instv / self.geo.size, now);
                                d.last_t = now;
                                d.last_x = cur[0];
                                d.last_y = cur[1];
                            }
                            self.place(nx, ny);
                        }
                    }
                }
            }
            if (released || !any_down) && let Some(drag) = self.drag.take() {
                if drag.moved {
                    self.hold_end(now);
                    self.transition("drop", now);
                    self.requests.push(Request::Save);
                } else {
                    // Only a confirmed click should speak. Starting a line on
                    // mouse-down flashed a bubble at the start of every drag.
                    if released && !drag.locked_warned && self.bubble.as_ref().is_none_or(|b| b.remind.is_none()) {
                        self.say("lines", now, audio);
                    }
                    self.release(now);
                }
            }
        } else if released && self.down {
            self.release(now);
        }
        // hover → pat
        if !any_down {
            if let Some(h) = hover {
                if moved {
                    self.pat_move(h, now, ms, &ctx, audio);
                }
            } else if self.pat.active {
                self.pat_rest(now);
            }
        }

        // ---------------- timers ----------------
        if let Some(t) = self.release_at {
            if now >= t {
                self.release_at = None;
                self.do_release(now, ms, audio);
            } else {
                wake = wake.min(t);
            }
        }
        if let Some(t) = self.react_release {
            if now >= t {
                self.react_release = None;
                let hd = (0.6 * f(&self.ch, "hold", 110.0)).max(40.0) as f64 / 1000.0;
                self.pose.go(0.0, now, hd, Ease(0.32, 0.86, 0.4, 1.0));
                self.pressed_vis = false;
            } else {
                wake = wake.min(t);
            }
        }
        if self.down && now >= self.shiver_next {
            let k = self.k();
            let a = f(&self.ch, "shiverBody", 0.0) * k;
            let h = f(&self.ch, "shiverHead", 0.0) * k;
            if a > 0.0 || h > 0.0 {
                self.shiver_body = [rand_pm() * a, rand_pm() * a * 0.5, rand_pm() * a * 0.35];
                self.shiver_head = [rand_pm() * h, rand_pm() * h * 0.5, rand_pm() * h * 0.6];
                self.shiver_next = now + 0.033;
                wake = wake.min(self.shiver_next);
            } else {
                self.shiver_next = f64::INFINITY;
            }
        }
        // blink
        let has_head3 = self.assets.as_ref().is_some_and(|a| a.imgs.contains_key("head3"));
        if has_head3 && !self.down && !self.resting {
            if now >= self.next_blink {
                let bl = self.blink_s();
                self.blink_until = now + bl;
                if rand::random::<f32>() < 0.25 {
                    self.blink2_at = Some(now + bl + 0.15);
                }
                self.schedule_blink(now);
            }
            if let Some(t) = self.blink2_at {
                if now >= t {
                    self.blink_until = now + self.blink_s();
                    self.blink2_at = None;
                } else {
                    wake = wake.min(t);
                }
            }
            wake = wake.min(self.next_blink);
            if self.blink_until > now {
                wake = wake.min(self.blink_until);
            }
        }
        // idle lines
        let idle_ms = f(&self.ch, "idleMs", 0.0);
        if idle_ms >= 1000.0 && !lines::pool(&self.ch, "idleLines").is_empty() {
            if self.idle_next == 0.0 {
                self.idle_next = now + (idle_ms * (0.6 + 0.8 * rand::random::<f32>())) as f64 / 1000.0;
            }
            if now >= self.idle_next {
                if !self.down && !self.resting && self.bubble.is_none() {
                    if b(&self.ch, "soundIdle", false) {
                        self.sound_down(audio, false);
                        self.sound_down(audio, true);
                    }
                    self.say("idleLines", now, audio);
                }
                self.idle_next = now + (idle_ms * (0.6 + 0.8 * rand::random::<f32>())) as f64 / 1000.0;
            }
            wake = wake.min(self.idle_next);
        }
        // key loop stop
        if let Some((_, _)) = self.key_loop {
            if self.key_times.last().is_none_or(|t| now - t > 0.45) {
                self.key_loop = None;
                if let Some(t) = &mut self.nod {
                    let p = t.progress(now) as f64;
                    t.looped = false;
                    t.start = now - p * t.dur;
                }
            }
        }
        if self.nod.as_ref().is_some_and(|t| t.done(now)) {
            self.nod = None;
        }
        // pat timers
        if self.pat.active {
            if now > self.pat.active_until {
                self.pat_rest(now);
            } else {
                if now >= self.pat.next_spawn {
                    let n = f(&self.ch, "petAmount", 4.0).max(1.0);
                    let g = (1800.0 / n.powf(0.8)).round();
                    self.pat.next_spawn = now + (g * (0.85 + 0.3 * rand::random::<f32>())) as f64 / 1000.0;
                    self.spawn_particle(&ctx, now, true);
                }
                wake = wake.min(self.pat.next_spawn).min(self.pat.active_until);
            }
        }
        // dolls
        if let Some(a) = &self.assets {
            let env = Self::dolls_env(&self.ch, a, self.geo.size, now, ms);
            let busy = self.down || self.drag.is_some();
            wake = wake.min(self.dolls.tick(&env, busy));
        }
        // bubble
        if let Some(bb) = &mut self.bubble {
            if !bb.tick(now) {
                self.bubble = None;
                self.hot.clear();
                self.shape_dirty = true;
            } else {
                wake = wake.min(bb.until);
            }
        }
        if self.bubble.as_ref().is_none_or(|b| b.remind.is_none()) && !self.queue.is_empty() {
            if self.queue[0].start <= now && self.bubble.is_none() {
                let mut q = self.queue.remove(0);
                q.start = now;
                self.bubble = Some(q);
            } else {
                wake = wake.min(self.queue[0].start);
            }
        }
        self.menu.tick(now);
        if self.swing_active() {
            self.step_swing(now);
        } else {
            self.swing.last_t = now;
        }
        self.rig.step(now);

        busy_anim = self.pose.moving(now)
            || self.nod.is_some()
            || self.swing_active()
            || self.pat.follow.moving(now)
            || self.pat.tilt.moving(now)
            || self.pat.active
            || self.fx.active()
            || self.dolls.busy(now)
            || self.menu.animating(now)
            || self.drag.is_some()
            || self.shiver_next.is_finite()
            || self.bubble.as_ref().is_some_and(|b| b.needs_anim(now))
            || self.lift_fade.moving(now);
        let tr_anim = self.trans_tick(now) | self.pose_tick(now);
        let busy_anim = busy_anim || tr_anim;

        // ---------------- draw ----------------
        self.rec_step(ui, now);
        self.draw(ui, now, ms, tx, shared);
        let busy_anim = busy_anim || (self.eyes.is_some() && self.gaze.moving);
        if self.eyes.is_some() && self.assets.is_some() {
            wake = wake.min(self.gaze.deadline);
        }
        if let Some(r) = &self.rec {
            wake = wake.min(if now < r.start { r.start } else { now + r.interval.min(1.0 / 30.0) });
        }
        let breathing = b(&self.ch, "breathe", true) && f(&self.ch, "breathAmp", 12.0) > 0.0;
        if self.loading.is_some() {
            // Pick up pictures decoding in the background soon.
            wake = wake.min(now + 0.05);
        }
        if self.resting && !tr_anim {
            return if self.loading.is_some() { 0.05 } else { 2.0 };
        }
        if busy_anim || breathing || self.has_animated_gif() || self.rig.active() {
            let refresh = ui.input(|i| i.viewport().monitor_refresh_rate);
            let mut hz = if crate::app::lite() {
                if busy_anim { 60.0 } else { 15.0 }
            } else {
                refresh.unwrap_or(60.0).max(60.0) as f64
            };
            // With no limit, animation still stops at 165 Hz.
            hz = hz.min(crate::app::fps_limit(refresh).unwrap_or(165.0));
            let mut dt = 1.0 / hz;
            if !busy_anim && !crate::app::lite() && self.rec.is_none() && !self.has_animated_gif() {
                dt = self.idle_wait(now, ms, dt);
            }
            wake = wake.min(now + dt);
        }
        (wake - now).clamp(0.0, 5.0)
    }

    /// The wait before the next frame while only slow idle motion runs
    /// (breathing, a swaying rig part): about when the drawing will have
    /// moved `IDLE_STEP_PX` again, at the rate it moved since the last frame,
    /// between a monitor refresh (`min_dt`) and 1/60 s (or `min_dt`, if the
    /// frame-rate limit is lower). Anything faster
    /// already runs at the full refresh rate.
    fn idle_wait(&mut self, now: f64, ms: f64, min_dt: f64) -> f64 {
        const IDLE_STEP_PX: f64 = 0.25;
        let max_dt = min_dt.max(1.0 / 60.0);
        let breath = self.breath_y(ms) * self.ppp;
        let moved = self.rig.shift_since(&mut self.pace.pts).max((breath - self.pace.breath).abs());
        let since = now - self.pace.t;
        self.pace.breath = breath;
        self.pace.t = now;
        if !moved.is_finite() || !(since > 0.0 && since < 0.5) {
            return min_dt;
        }
        if moved <= 0.0 {
            return max_dt;
        }
        (IDLE_STEP_PX * since / moved as f64).clamp(min_dt, max_dt)
    }

    fn has_animated_gif(&self) -> bool {
        self.assets.as_ref().is_some_and(|a| a.imgs.iter().any(|(k, i)| !k.starts_with("tr:") && !k.starts_with("tw:") && i.src.animated() && !i.frames.is_empty()))
    }

    fn on_stack(&self, p: Pos2) -> bool {
        self.box_rect(None).contains(p) || self.rig.solid_at(p)
    }

    fn spawn_particle(&mut self, ctx: &egui::Context, now: f64, auto: bool) {
        let tb = self.talk_rect();
        let head = Rect::from_min_size(tb.min, vec2(tb.width(), tb.height() * 0.55));
        let env = SpawnEnv {
            c: &self.ch,
            head,
            size: self.geo.size,
            ppp: self.ppp,
            now,
            images: [self.pet_imgs[0].as_ref(), self.pet_imgs[1].as_ref(), self.pet_imgs[2].as_ref()],
        };
        self.fx.spawn(ctx, &env, auto);
    }

    fn menu_center(&self) -> Pos2 {
        let r = self.core_rect();
        pos2(r.center().x, r.min.y + 0.45 * r.height())
    }

    fn menu_items(&self) -> Vec<crate::radial::Item> {
        use crate::radial::Item;
        let mut items = vec![Item::toggle("top", "Always on top", "pin", self.cfg.always_on_top)];
        let has_doll = dolls::PREFIXES.iter().any(|p| self.assets.as_ref().is_some_and(|a| a.imgs.contains_key(*p)));
        let rig = self.ch.get("rig").and_then(Value::as_array).cloned().unwrap_or_default();
        if has_doll || !rig.is_empty() {
            let mut sub = Vec::new();
            if has_doll {
                let on = dolls::PREFIXES.iter().any(|p| self.ch.get(&format!("{p}On")) != Some(&Value::Bool(false)));
                sub.push(Item::toggle("doll", "Head-top doll", "doll", on));
            }
            for p in &rig {
                let id = p["id"].as_str().unwrap_or("").to_string();
                let kind = p["kind"].as_str().unwrap_or("");
                let s_ = &p["s"];
                let label = match kind {
                    "ear" if s_["drop"] == Value::Bool(true) => "Floppy ear",
                    "ear" if s_["ant"] == Value::Bool(true) => "Antenna",
                    "ear" => "Ears",
                    "tail" if s_["head"] == Value::Bool(true) => "Hair strand",
                    "tail" => "Tail",
                    "wing" => "Wings",
                    _ => "Prop",
                };
                let name = s_["name"].as_str().filter(|n| !n.is_empty()).unwrap_or(label).to_string();
                sub.push(Item::toggle(&format!("part:{id}"), &name, kind, p["on"] != Value::Bool(false)));
            }
            if sub.len() >= 2 {
                let all_on = sub.iter().all(|i| i.on == Some(true));
                sub.push(Item::action("allParts", if all_on { "Hide all" } else { "Show all" }, "all"));
            }
            items.push(Item::sub("parts", "Show parts", "parts", sub));
        } else {
            items.push(Item::action("addParts", "Add parts…", "parts"));
        }
        let kb = self.cfg.key_bg.clone();
        items.push(Item::sub(
            "cam",
            "Capture",
            "cam",
            vec![
                Item::action("shot", "Save picture", "cam"),
                Item::action("gif", "Record GIF", "rec"),
                Item::radio("keyBg:", "Clear live background", "none", kb.is_empty()),
                Item::radio("keyBg:#00ff00", "Green screen", "green", kb == "#00ff00"),
                Item::radio("keyBg:#0000ff", "Blue screen", "blue", kb == "#0000ff"),
                Item::radio("keyBg:#ff00ff", "Pink screen", "pink", kb == "#ff00ff"),
            ],
        ));
        items.push(Item::action("settings", "Settings…", "gear"));
        items.push(Item::action("off", "Hide this character", "off"));
        items.push(Item::action("quit", "Quit", "quit"));
        items
    }

    fn menu_action(&mut self, act: &str, now: f64, _audio: &mut Audio) {
        log::debug!("{}: menu {act}", self.cfg.id);
        match act {
            "top" => {
                self.cfg.always_on_top = !self.cfg.always_on_top;
                self.requests.push(Request::Save);
                self.menu.refresh(self.menu_items());
            }
            "doll" => {
                let on = dolls::PREFIXES.iter().any(|p| self.ch.get(&format!("{p}On")) != Some(&Value::Bool(false)));
                for p in dolls::PREFIXES {
                    self.ch.insert(format!("{p}On"), (!on).into());
                }
                self.requests.push(Request::Save);
                self.patch_char(&dolls::PREFIXES.iter().map(|p| (format!("{p}On"), Value::Bool(!on))).collect::<Vec<_>>());
                self.menu.refresh(self.menu_items());
            }
            "allParts" => {
                let rig = self.ch.get("rig").and_then(Value::as_array).cloned().unwrap_or_default();
                let all_on = rig.iter().all(|p| p["on"] != Value::Bool(false))
                    && dolls::PREFIXES.iter().all(|p| self.ch.get(&format!("{p}On")) != Some(&Value::Bool(false)));
                let rig: Vec<Value> = rig
                    .into_iter()
                    .map(|mut p| {
                        p["on"] = (!all_on).into();
                        p
                    })
                    .collect();
                let mut patch = vec![("rig".to_string(), Value::Array(rig))];
                for p in dolls::PREFIXES {
                    patch.push((format!("{p}On"), (!all_on).into()));
                }
                self.patch_char(&patch);
                self.menu.refresh(self.menu_items());
            }
            "addParts" => {
                self.requests.push(Request::OpenParts);
                self.menu.close(now);
            }
            "gif" => {
                self.requests.push(Request::RecordGif);
                self.menu.close(now);
            }
            "shot" => {
                self.requests.push(Request::Capture);
                self.menu.close(now);
            }
            "settings" => {
                self.requests.push(Request::OpenSettings);
                self.menu.close(now);
            }
            "off" => {
                self.requests.push(Request::Close);
                self.menu.close(now);
            }
            "quit" => {
                self.requests.push(Request::Quit);
                self.menu.close(now);
            }
            a if a.starts_with("keyBg:") => {
                self.cfg.key_bg = a[6..].to_string();
                self.requests.push(Request::Save);
                self.menu.refresh(self.menu_items());
            }
            a if a.starts_with("part:") => {
                let id = &a[5..];
                let rig: Vec<Value> = self
                    .ch
                    .get("rig")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
                    .map(|mut p| {
                        if p["id"].as_str() == Some(id) {
                            let on = p["on"] != Value::Bool(false);
                            p["on"] = (!on).into();
                        }
                        p
                    })
                    .collect();
                self.patch_char(&[("rig".to_string(), Value::Array(rig))]);
                self.menu.refresh(self.menu_items());
            }
            _ => {}
        }
    }

    /// Queue a character patch for the app to write (and apply it locally).
    fn patch_char(&mut self, kv: &[(String, Value)]) {
        for (k, v) in kv {
            self.ch.insert(k.clone(), v.clone());
        }
        self.pending_patch.extend(kv.iter().cloned());
        self.rig.update_settings(&self.ch);
    }

    pub fn take_patch(&mut self) -> Vec<(String, Value)> {
        std::mem::take(&mut self.pending_patch)
    }

    /// The token draw order (partOrder) with defaults for unlisted dolls.
    fn order(&self) -> Vec<String> {
        let mut order: Vec<String> = self.ch.get("partOrder").and_then(Value::as_array).map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default();
        if !order.contains(&"body".to_string()) {
            order.insert(0, "body".into());
        }
        if !order.contains(&"head".to_string()) {
            order.push("head".into());
        }
        // Layers not in the order go by their Pos.
        for (key, a, _) in LAYERS {
            let tok = format!("L:{key}");
            if order.contains(&tok) || !self.assets.as_ref().is_some_and(|x| x.imgs.contains_key(a)) {
                continue;
            }
            let pos = self.ch.get(&format!("{key}Pos")).and_then(Value::as_str).unwrap_or(if key == "back" { "behindBody" } else { "front" });
            let i = match pos {
                "behindBody" => order.iter().position(|t| t == "body").unwrap_or(0),
                "behindHead" => order.iter().position(|t| t == "head").unwrap_or(order.len()),
                _ => order.len(),
            };
            order.insert(i, tok);
        }
        for t in ["top3", "top2", "top"] {
            if !order.contains(&t.to_string()) {
                order.push(t.into());
            }
        }
        // Rig parts not yet ordered go in front.
        for p in self.ch.get("rig").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]) {
            if let Some(id) = p["id"].as_str() {
                if !order.iter().any(|t| t == id) {
                    order.push(id.to_string());
                }
            }
        }
        order
    }

    fn show_press(&self, now: f64) -> bool {
        // Begin the physical press immediately, but give quick grabs a few
        // frames to cross the threshold before changing the face and layers.
        self.pressed_vis && (!self.down || now - self.press_at >= 0.055)
    }

    fn head_slot(&self, now: f64) -> &'static str {
        let a = match &self.assets {
            Some(a) => a,
            None => return "head1",
        };
        let has = |s: &str| a.imgs.contains_key(s);
        let lifted = self.held || self.held_face_until > now;
        if lifted && has("head5") {
            return "head5";
        }
        if lifted && has("head4") {
            return "head4";
        }
        if self.show_press(now) {
            return if has("head2") { "head2" } else { "head1" };
        }
        if self.pat.active || self.pat.face_until > now {
            if has("head4") {
                return "head4";
            }
            if has("head3") {
                return "head3";
            }
        }
        if self.blink_until > now && has("head3") {
            return "head3";
        }
        "head1"
    }

    fn draw(&mut self, ui: &mut egui::Ui, now: f64, ms: f64, tx: &Textures, shared: &crate::gfx::SharedRenderer) {
        let painter = ui.painter().clone();
        let win = ui.ctx().content_rect();
        // OBS key background (not in captures)
        if let Some(c) = bubble::color(&self.cfg.key_bg).filter(|_| !self.capturing()) {
            painter.rect_filled(win, 0.0, c);
        }
        let behind = b(&self.ch, "bubbleBehind", false);
        let cap = self.hide_extras();
        if behind && !cap {
            self.paint_bubble(&painter, now);
        }
        let list = self.build_list(now, ms, tx);
        self.list = Arc::new(list);
        painter.add(crate::gfx::callback(win, shared.clone(), tx.clone(), self.list.clone()));
        if !behind && !cap {
            self.paint_bubble(&painter, now);
        }
        // particles
        let tb = self.talk_rect();
        let head = Rect::from_min_size(tb.min, vec2(tb.width(), tb.height() * 0.55));
        let env = SpawnEnv {
            c: &self.ch,
            head,
            size: self.geo.size,
            ppp: self.ppp,
            now,
            images: [self.pet_imgs[0].as_ref(), self.pet_imgs[1].as_ref(), self.pet_imgs[2].as_ref()],
        };
        let ctx = ui.ctx().clone();
        if !cap {
            self.fx.paint(&ctx, &painter, &env);
        }
        // menu (never in captures)
        let area = if self.menu.open {
            crate::app::work_area_local(self.pos, self.win_size(), self.ppp)
        } else {
            win
        };
        if self.capturing() {
            self.set_hot("menu", None);
        } else if let Some(r) = self.menu.paint(&painter, area, now) {
            self.set_hot("menu", Some(r));
        } else {
            self.set_hot("menu", None);
        }
    }

    fn set_hot(&mut self, _key: &str, r: Option<Rect>) {
        let before = self.hot.clone();
        let bubble_r = self.bubble.as_ref().filter(|b| b.remind.is_some()).and_then(|b| b.rect());
        self.hot = [bubble_r, r].into_iter().flatten().collect();
        if before != self.hot {
            self.shape_dirty = true;
        }
    }

    fn paint_bubble(&mut self, painter: &egui::Painter, now: f64) {
        let k = self.k();
        let flip = self.flip();
        let mut r = self.talk_rect();
        let cx = self.head_x() + f(&self.ch, "bubbleX", 0.0) * k * flip;
        let by = f(&self.ch, "bubbleY", 0.0) * k;
        r.min.y += by;
        let area = crate::app::work_area_local(self.pos, self.win_size(), self.ppp);
        let env = bubble::Env { char_rect: r, cx, area, family: self.font_family.clone(), images: &self.bb };
        if let Some(bb) = &mut self.bubble {
            bb.paint(painter, &env, now);
        }
    }

    /// Build the GL draw list for the character stack (window physical px).
    fn build_list(&mut self, now: f64, ms: f64, tx: &Textures) -> DrawList {
        let mut list = DrawList::default();
        let Some(a) = &self.assets else { return list };
        let c = &self.ch;
        let size = self.geo.size;
        let k = self.k();
        let scale = Affine::scale(self.ppp, self.ppp);
        let st = scale.then_apply(&self.stack_xf());
        let head_local = self.head_chain(now, ms, true);
        let hx = st.then_apply(&head_local);
        let art = hx.then_apply(&Affine::scale(size / 600.0, size / 600.0));
        if let Some(eyes) = &self.eyes {
            let origin = self.pos.map(|x| x * self.ppp);
            self.gaze.step(eyes, now, origin, art, self.resting || crate::app::reduce_motion());
        }
        let hx_nopet = st.then_apply(&self.head_chain(now, ms, false));
        let order = self.order();
        let head_back = b(c, "headBack", false);
        let pressed = self.show_press(now);
        let held2 = self.held && a.imgs.contains_key("body2");
        let full = [0.0, 0.0, 1.0, 1.0];
        let ol_mode = s(c, "olMode");
        let ol_col = hex3(s(c, "olColor"));
        let ol_a = f(c, "olAlpha", 1.0);
        let lift_opts = self.lift_opts();
        let hidden = |id: &str| -> bool {
            if self.held { lift_opts.hide.iter().any(|h| h == id) } else { lift_opts.only.iter().any(|h| h == id) && c.get("dragOn") == Some(&Value::Bool(true)) }
        };

        // Each drawable item: (transform, asset key, rect, floor?)
        struct Item {
            xf: Affine,
            slot: String,
            rect: [f32; 4],
            floor: bool,
            /// Frame time override (transitions).
            at: Option<f64>,
        }
        let tv = self.trans_view(now);
        let (head_pose, body_pose) = (self.pose_view(0, now), self.pose_view(1, now));
        let mut items: Vec<Item> = Vec::new();
        let mut rig_items: Vec<(String, Affine)> = Vec::new();
        let mut dolls_at: Vec<(usize, usize)> = Vec::new();
        let body_idx = order.iter().position(|t| t == "body").unwrap_or(0);
        let mut seq: Vec<(usize, String)> = order.iter().cloned().enumerate().collect();
        if head_back {
            // Everything that follows the head goes before the body.
            let follows = |t: &str| -> bool {
                t == "head"
                    || t.starts_with("top")
                    || t.strip_prefix("L:").is_some_and(|k| c.get(&format!("{k}Move")).and_then(Value::as_str).unwrap_or(if k == "back" { "fixed" } else { "head" }) == "head")
                    || self.rig.follow(t) == Follow::Head
            };
            let (mut pre, mut post): (Vec<_>, Vec<_>) = seq.into_iter().partition(|(i, t)| *i < body_idx || (*i > body_idx && follows(t)));
            pre.sort_by_key(|(i, t)| if *i < body_idx { (0, *i) } else if t == "head" { (1, 0) } else { (1, *i) });
            pre.append(&mut post);
            seq = pre;
        }
        let mut draw_seq: Vec<(String, Option<Item>)> = Vec::new();
        for (idx, tok) in &seq {
            match tok.as_str() {
                "body" => {
                    // Where Body · lifted is drawn.
                    let lifted_rect = |im: &crate::assets::ImgAsset| {
                        let s_ = f(c, "dragBodyS", 100.0) / 100.0;
                        let w = size * s_;
                        let h = w * im.src.h() as f32 / im.src.w().max(1) as f32;
                        let top = f(c, "dragBodyY", 0.0) / 800.0 * size + NECK * size * (1.0 - s_);
                        [size * (0.5 - 0.5 * s_), top, w, h]
                    };
                    let body_floor = !(head_back && !b(c, "headBackSh", true));
                    if let Some((key, im, t)) = body_pose.and_then(|(k, t)| a.imgs.get(k).map(|im| (k, im, t))) {
                        // Between Body and Body · lifted: also move between their places.
                        let r0 = im.fit_rect(0.0, 0.0, size);
                        let r1 = a.imgs.get("body2").map_or(r0, |b2| {
                            let r = lifted_rect(b2);
                            // The frame keeps its own shape at the lifted width.
                            [r[0], r[1], r[2], r[2] * im.src.h() as f32 / im.src.w().max(1) as f32]
                        });
                        let rect = std::array::from_fn(|j| r0[j] + (r1[j] - r0[j]) * t);
                        draw_seq.push(("body".into(), Some(Item { xf: st, slot: key.to_string(), rect, floor: body_floor, at: Some(0.0) })));
                    } else if held2 {
                        let im = &a.imgs["body2"];
                        draw_seq.push(("body".into(), Some(Item { xf: st, slot: "body2".into(), rect: lifted_rect(im), floor: true, at: None })));
                    } else if let Some((tslot, at, 2)) = &tv {
                        if let Some(im) = a.imgs.get(tslot) {
                            draw_seq.push(("body".into(), Some(Item { xf: st, slot: tslot.clone(), rect: im.fit_rect(0.0, 0.0, size), floor: false, at: Some(*at) })));
                        }
                    } else if let Some(im) = a.imgs.get("body") {
                        draw_seq.push(("body".into(), Some(Item { xf: st, slot: "body".into(), rect: im.fit_rect(0.0, 0.0, size), floor: body_floor, at: None })));
                    }
                    draw_seq.push(("neck".into(), None));
                }
                "head" => {
                    if let Some((tslot, at, 1)) = &tv {
                        if let Some(im) = a.imgs.get(tslot) {
                            draw_seq.push(("head".into(), Some(Item { xf: hx, slot: tslot.clone(), rect: im.fit_rect(0.0, 0.0, size), floor: false, at: Some(*at) })));
                            continue;
                        }
                    }
                    let (slot, at) = match head_pose.filter(|(k, _)| a.imgs.contains_key(*k)) {
                        Some((k, _)) => (k, Some(0.0)),
                        None => (self.head_slot(now), None),
                    };
                    if let Some(im) = a.imgs.get(slot) {
                        draw_seq.push(("head".into(), Some(Item { xf: hx, slot: slot.into(), rect: im.fit_rect(0.0, 0.0, size), floor: false, at })));
                    }
                }
                t if t.starts_with("L:") => {
                    let key = &t[2..];
                    let Some((_, s1, s2)) = LAYERS.iter().find(|l| l.0 == key) else { continue };
                    if hidden(t) {
                        continue;
                    }
                    let slot = if pressed && a.imgs.contains_key(*s2) { *s2 } else { *s1 };
                    let Some(im) = a.imgs.get(slot) else { continue };
                    let mv = c.get(&format!("{key}Move")).and_then(Value::as_str).unwrap_or(if key == "back" { "fixed" } else { "head" });
                    let ox = c.get(&format!("{key}X")).and_then(Value::as_f64).unwrap_or(0.0) as f32 / 800.0 * size;
                    let oy = c.get(&format!("{key}Y")).and_then(Value::as_f64).unwrap_or(0.0) as f32 / 800.0 * size;
                    let base = if mv == "head" { hx } else { st };
                    let mut xf = base.then_apply(&Affine::translate(ox, oy));
                    // liftAux fol: counter-rotate while swinging
                    if let Some(fol) = c.get("liftAux").and_then(|m| m.get(t)).and_then(|x| x.get("fol")).and_then(Value::as_f64) {
                        let rot = -(1.0 - (fol as f32).clamp(0.0, 100.0) / 100.0) * self.swing.a * self.flip();
                        xf = xf.then_apply(&Affine::about([size / 2.0, NECK * size], &Affine::rotate(rot)));
                    }
                    draw_seq.push((t.to_string(), Some(Item { xf, slot: slot.into(), rect: im.fit_rect(0.0, 0.0, size), floor: *idx < body_idx, at: None })));
                }
                t if dolls::TOKENS.contains(&t) => {
                    let i = dolls::TOKENS.iter().position(|x| *x == t).unwrap();
                    if hidden(t) {
                        continue;
                    }
                    dolls_at.push((draw_seq.len(), i));
                    draw_seq.push((t.to_string(), None));
                }
                id => {
                    if hidden(id) {
                        continue;
                    }
                    let xf = match self.rig.follow(id) {
                        Follow::Head => hx,
                        Follow::NoPet => hx_nopet,
                        Follow::Fixed => st,
                    };
                    rig_items.push((id.to_string(), xf));
                    draw_seq.push((format!("rig:{id}"), None));
                }
            }
        }
        for (_, it) in &draw_seq {
            if let Some(it) = it {
                items.push(Item { xf: it.xf, slot: it.slot.clone(), rect: it.rect, floor: it.floor, at: it.at });
            }
        }
        let whole = tv.as_ref().filter(|t| t.2 == 0).and_then(|t| a.imgs.get(&t.0).map(|im| (im, t.1)));
        // ---- outlines (under everything) ----
        if whole.is_none() && (ol_mode == "line" || ol_mode == "glow") {
            let col = premul(ol_col, ol_a);
            let reps = if ol_mode == "glow" { 2 } else { 1 };
            for it in &items {
                let Some(im) = a.imgs.get(&it.slot) else { continue };
                if let Some(sil) = im.outline {
                    for _ in 0..reps {
                        list.quad(sil.tex, Mode::Silhouette, im.expand(it.rect, sil.pad), full, &it.xf, col, None);
                    }
                }
            }
        }
        // ---- lift floor shadow ----
        let lf = self.lift_fade.value(now);
        if lf > 0.0 && b(c, "floorOn", true) && b(c, "liftShadow", true) {
            let t = self.float_tex.get_or_insert_with(|| {
                let n = 64u32;
                let mut aa = vec![0.0f32; (n * n) as usize];
                for y in 0..n {
                    for x in 0..n {
                        let dx = (x as f32 + 0.5) / n as f32 * 2.0 - 1.0;
                        let dy = (y as f32 + 0.5) / n as f32 * 2.0 - 1.0;
                        aa[(y * n + x) as usize] = (1.0 - (dx * dx + dy * dy).sqrt()).max(0.0) * 0.34;
                    }
                }
                tx.add(crate::img::to_pixels(crate::img::from_alpha(n, n, &aa)), true)
            });
            let lsy = -(f(c, "liftShadowY", 0.0) / 800.0) * size;
            let w = 0.46 * size;
            let h = 0.045 * size;
            let bottom = self.geo.below + lsy;
            let rect = [self.geo.w / 2.0 + self.off[0] - w / 2.0, self.geo.h + self.off[1] - bottom - h + 0.4 * h, w, h];
            list.quad(*t, Mode::Silhouette, rect, full, &scale, premul([0.0, 0.0, 0.0], lf), None);
        }
        // ---- whole-character transition replaces everything ----
        if let Some((im, at)) = whole {
            let rect = im.fit_rect(0.0, 0.0, size);
            list.quad(im.tex_at(at), Mode::Image, im.expand(rect, PAD as f32), full, &st, [1.0; 4], None);
            return list;
        }
        // ---- content in order ----
        let floor_col = premul(hex3(s(c, "floorColor")), f(c, "floorAlpha", 0.34));
        let floor_d = f(c, "floorDepth", 6.0) * k;
        let floor_on = b(c, "floorOn", true) && floor_d > 0.0;
        let neck_on = b(c, "neckOn", true) && f(c, "neckDepth", 6.0) > 0.0 && !head_back && !held2;
        let menv = Self::dolls_env(c, a, size, now, ms);
        for (i, (tok, it)) in draw_seq.iter().enumerate() {
            if let Some(it) = it {
                let Some(im) = a.imgs.get(&it.slot) else { continue };
                if it.floor && floor_on {
                    if let Some(sil) = im.floor {
                        let xf = it.xf.then_apply(&Affine::translate(0.0, floor_d));
                        list.quad(sil.tex, Mode::Silhouette, im.expand(it.rect, sil.pad), full, &xf, floor_col, None);
                    }
                }
                list.quad(im.tex_at(it.at.unwrap_or(ms)), Mode::Image, im.expand(it.rect, PAD as f32), full, &it.xf, [1.0; 4], None);
                if tok == "head" && let Some(eyes) = &self.eyes
                    && let Some(pose) = clickling_core::eyes::HEADS.iter().position(|&k| k == it.slot)
                {
                    self.gaze.draw(&mut list, a, eyes, pose, art, ms);
                }
            } else if tok == "neck" && neck_on && tv.as_ref().is_none_or(|t| t.2 == 1) {
                if let (Some(head1), Some(body)) = (a.imgs.get("head1"), a.imgs.get("body")) {
                    if let Some(sil) = head1.neck {
                        let nd = f(c, "neckDepth", 6.0) * k;
                        let xf = hx.then_apply(&Affine::translate(0.0, nd));
                        let col = premul(hex3(s(c, "neckColor")), f(c, "neckAlpha", 0.3));
                        // mask: window px → body texture uv
                        let br = body.expand(body.fit_rect(0.0, 0.0, size), PAD as f32);
                        let to_uv = Affine::scale(1.0 / br[2], 1.0 / br[3]).then_apply(&Affine::translate(-br[0], -br[1]));
                        let mask = to_uv.then_apply(&st.invert());
                        list.quad(sil.tex, Mode::Silhouette, head1.expand(head1.fit_rect(0.0, 0.0, size), sil.pad), full, &xf, col, Some((body.tex_at(ms), &mask)));
                    }
                }
            } else if let Some(id) = tok.strip_prefix("rig:") {
                if let Some((_, xf)) = rig_items.iter().find(|(r, _)| r == id) {
                    self.rig.draw(id, &mut list, xf, 1.0);
                }
            } else if let Some(&(_, di)) = dolls_at.iter().find(|(pos, _)| *pos == i) {
                let head_mask = a.imgs.get("head1").map(|h1| {
                    let hr = h1.expand(h1.fit_rect(0.0, 0.0, size), PAD as f32);
                    let to_uv = Affine::scale(1.0 / hr[2], 1.0 / hr[3]).then_apply(&Affine::translate(-hr[0], -hr[1]));
                    (h1.tex_at(ms), to_uv.then_apply(&hx.invert()))
                });
                self.dolls.draw(di, &menv, tx, &mut list, &hx, head_mask, 1.0);
            }
        }
        list
    }

    pub fn beat(&mut self, strength: f32, interval: f32, now: f64) {
        let ms = (now - self.t_ms0) * 1000.0;
        self.react_motion("beat", strength, interval, now, ms);
    }

    pub fn key(&mut self, now: f64) {
        let ms = (now - self.t_ms0) * 1000.0;
        self.react_motion("key", 1.0, 0.5, now, ms);
    }

    pub fn viewport_builder(&self) -> egui::ViewportBuilder {
        let [w, h] = self.win_size();
        // An omitted level leaves the existing viewport unchanged. Explicitly
        // restore normal stacking when the user unchecks Always on top.
        let level = if self.cfg.always_on_top { egui::WindowLevel::AlwaysOnTop } else { egui::WindowLevel::Normal };
        egui::ViewportBuilder::default()
            .with_title(&self.title)
            .with_window_level(level)
            .with_app_id("clickling-pet")
            .with_inner_size([w, h])
            .with_position(self.pos)
            .with_decorations(false)
            .with_transparent(true)
            .with_resizable(false)
            .with_taskbar(false)
            .with_has_shadow(false)
            .with_active(false)
    }
}

fn bubble_family(c: &Obj) -> String {
    c.get("bubbleStyle").and_then(|b| b.get("family")).and_then(Value::as_str).unwrap_or("").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(bounds: crate::platform::Rect) -> crate::platform::Monitor {
        let [x, y, w, h] = bounds;
        crate::platform::Monitor { bounds, work: [x, y, w, h - 40.0] }
    }

    #[test]
    fn topmost_toggle_updates_the_existing_viewport_in_both_directions() {
        use egui::{ViewportCommand, WindowLevel};
        let dir = std::env::temp_dir().join(format!("clickling-level-{}", rand::random::<u64>()));
        let store = Store::open(&dir).unwrap();
        let mut pet = Pet::new(PetCfg::default(), &store);
        let mut current = pet.viewport_builder();
        assert_eq!(current.window_level, Some(WindowLevel::AlwaysOnTop));
        for level in [WindowLevel::Normal, WindowLevel::AlwaysOnTop] {
            pet.cfg.always_on_top = level == WindowLevel::AlwaysOnTop;
            let (commands, recreate) = current.patch(pet.viewport_builder());
            assert!(!recreate);
            assert!(commands.iter().any(|cmd| matches!(cmd, ViewportCommand::WindowLevel(l) if *l == level)));
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn crosses_horizontal_and_vertical_seams_one_pixel_at_a_time() {
        let g = geometry(160.0);
        let main = monitor([0.0, 0.0, 1920.0, 1080.0]);
        let left = monitor([-1280.0, 80.0, 1280.0, 1024.0]);
        let below = monitor([0.0, 1080.0, 1920.0, 1080.0]);
        for step in -100..=100 {
            let n = step as f32;
            for (other, center) in [(left, pos2(n, 500.0)), (below, pos2(880.0, 1080.0 + n))] {
                let origin = center - g.center();
                let (pos, off) = g.placement(origin, &[main, other], 1.0);
                assert_eq!(pos, origin);
                assert_eq!(off, egui::Vec2::ZERO);
            }
        }
    }

    #[test]
    fn outer_edges_stop_at_character_center_and_restore_there() {
        let g = geometry(160.0);
        let monitors = [monitor([0.0, 0.0, 1280.0, 720.0])];
        for (requested, expected) in [
            (pos2(-30.0, 240.0), pos2(0.0, 240.0)),
            (pos2(1330.0, 240.0), pos2(1280.0, 240.0)),
            (pos2(320.0, -40.0), pos2(320.0, 0.0)),
            (pos2(320.0, 760.0), pos2(320.0, 720.0)),
            (pos2(-50.0, 800.0), pos2(0.0, 720.0)),
        ] {
            let (pos, off) = g.placement(requested - g.center(), &monitors, 1.0);
            assert_eq!(pos + off + g.center(), expected);
            assert!(pos.x >= 0.0 && pos.x + g.w <= 1280.0);
            assert!(pos.y >= 0.0 && pos.y + g.h <= 720.0);
            assert_eq!(g.placement(pos + off, &monitors, 1.0), (pos, off));
        }
    }

    #[test]
    fn gaps_use_nearest_real_display_and_unknown_screens_stay_unrestricted() {
        let g = geometry(160.0);
        let screens = [monitor([0.0, 0.0, 1280.0, 900.0]), monitor([1280.0, 300.0, 1024.0, 768.0])];
        let origin = pos2(1650.0, 220.0) - g.center();
        let (pos, off) = g.placement(origin, &screens, 1.0);
        assert_eq!(pos + off + g.center(), pos2(1650.0, 300.0));
        assert_eq!(g.placement(origin, &[], 1.0), (origin, egui::Vec2::ZERO));
    }

    #[test]
    fn changing_display_scale_preserves_physical_center() {
        let g = geometry(160.0);
        let screens = [monitor([0.0, 0.0, 1920.0, 1080.0]), monitor([1920.0, 0.0, 2560.0, 1440.0])];
        let center = pos2(1920.0, 625.0);
        for ppp in [1.0, 1.25, 1.5, 2.0] {
            let origin = g.rescale_origin(center - g.center(), 1.0 / ppp);
            let (pos, off) = g.placement(origin, &screens, ppp);
            assert!(((pos + off + g.center()) * ppp).distance(center) < 0.01);
        }
    }

    #[test]
    fn release_ignores_stale_window_coordinates_and_later_motion() {
        use egui::Event::{PointerButton, PointerMoved};
        let pos = pos2(150.0, 300.0);
        let up = PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() };
        let later = PointerMoved(pos2(240.0, 300.0));
        assert_eq!(primary_button_pos(&[up.clone(), later.clone()], false), None);
        assert_eq!(primary_button_pos(&[PointerMoved(pos), up, later], false), Some(pos));
    }

    #[test]
    fn landing_keeps_the_feet_anchored_and_settles_after_a_quick_regrab() {
        for hz in [60, 120, 165] {
            let mut spring = Stretch::default();
            let size = 260.0;
            let steps = (240.0 / hz as f32).ceil() as usize;
            let mut prev = 0.0;
            let mut min = 0.0_f32;
            let mut max = 0.0_f32;
            for frame in 0..hz * 2 {
                let speed = match frame {
                    0 => 0.65,
                    n if n == hz / 4 => -1.6,
                    n if n == hz / 3 => 0.65,
                    n if n == hz / 2 => -1.6,
                    _ => 0.0,
                };
                let before = spring.scale(size);
                spring.impulse(speed);
                assert_eq!(before, spring.scale(size));
                for _ in 0..steps {
                    spring.step(1.0 / (hz as f32 * steps as f32));
                }
                let (_, sy, offset) = spring.scale(size);
                let bottom = size * NECK + size * (1.0 - NECK) * sy + offset;
                assert!((bottom - size).abs() < 0.001);
                assert!((spring.height - prev).abs() < 0.025);
                prev = spring.height;
                min = min.min(prev);
                max = max.max(prev);
            }
            assert!((-0.05..-0.02).contains(&min));
            assert!((0.01..0.025).contains(&max));
            assert!(!spring.active());
        }
    }
}
