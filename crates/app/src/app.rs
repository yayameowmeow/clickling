// SPDX-License-Identifier: GPL-3.0-or-later
//! The application: settings window (root viewport) plus one transparent
//! window per character on the desktop.

use crate::audio::Audio;
use crate::gfx::{SharedRenderer, Textures};
use crate::pet::{Pet, Request};
use crate::platform;
use crate::settings::State;
use clickling_core::store::Store;
use egui::{FontData, FontDefinitions, FontFamily, Rect, ViewportCommand, ViewportId, pos2, vec2};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, LazyLock, Mutex, RwLock};
use std::time::{Duration, Instant};

// ---------------------------------------------------------------------------
// global flags read by the drawing code
// ---------------------------------------------------------------------------

static LITE: AtomicBool = AtomicBool::new(false);
static FPS_LIMIT: AtomicU32 = AtomicU32::new(60);
static FPS_MONITOR: AtomicBool = AtomicBool::new(false);
/// In monitor mode, the fastest refresh rate (mHz) a window has reported:
/// pointer motion is paced to it.
static FASTEST_MHZ: AtomicU32 = AtomicU32::new(0);
static LIMIT_SET: AtomicBool = AtomicBool::new(false);
static REDUCE: AtomicBool = AtomicBool::new(false);
static RADIAL: AtomicBool = AtomicBool::new(true);
static GHOST: AtomicBool = AtomicBool::new(false);
static THEME: RwLock<String> = RwLock::new(String::new());
static START: LazyLock<Instant> = LazyLock::new(Instant::now);

pub fn lite() -> bool {
    LITE.load(Ordering::Relaxed)
}
/// The frame-rate limit (frames per second) of a window on a monitor
/// refreshing `refresh` times a second, if there is one.
pub fn fps_limit(refresh: Option<f32>) -> Option<f64> {
    if FPS_MONITOR.load(Ordering::Relaxed) {
        return Some(refresh.map_or(60.0, |r| r as f64).max(30.0));
    }
    match FPS_LIMIT.load(Ordering::Relaxed) {
        0 => None,
        n => Some(n as f64),
    }
}
/// When each window's latest frame started, and its frame interval under the
/// frame-rate limit.
type FrameTimes = HashMap<ViewportId, (Instant, Option<Duration>)>;
static FRAME_AT: LazyLock<Mutex<FrameTimes>> = LazyLock::new(Default::default);

fn note_frame(ctx: &egui::Context) {
    let refresh = ctx.input(|i| i.viewport().monitor_refresh_rate);
    let fps = fps_limit(refresh);
    if FPS_MONITOR.load(Ordering::Relaxed)
        && let Some(fps) = fps
    {
        let mhz = (fps * 1000.0) as u32;
        if FASTEST_MHZ.fetch_max(mhz, Ordering::Relaxed) < mhz {
            egui_winit::set_min_motion_frame_interval(Duration::from_secs_f64(1.0 / fps));
        }
    }
    FRAME_AT.lock().unwrap().insert(ctx.viewport_id(), (Instant::now(), fps.map(|f| Duration::from_secs_f64(1.0 / f))));
}

/// When a repaint of window `id` asked for at `when` may happen: no sooner
/// than one frame interval of the frame-rate limit after its latest frame.
/// egui asks for repaints at once after every frame with input and after
/// every window command (a dragged pet moves its window each frame), and
/// then once more "to let things settle"; unpaced, those draw as fast as
/// the machine can.
pub fn paced_repaint(id: ViewportId, when: Instant) -> Instant {
    match FRAME_AT.lock().unwrap().get(&id) {
        Some(&(at, Some(interval))) => when.max(at + interval),
        _ => when,
    }
}
pub fn reduce_motion() -> bool {
    REDUCE.load(Ordering::Relaxed)
}
pub fn ghost() -> bool {
    GHOST.load(Ordering::Relaxed)
}
pub fn radial() -> bool {
    RADIAL.load(Ordering::Relaxed)
}
pub fn bubble_theme() -> String {
    THEME.read().unwrap().clone()
}
pub fn now() -> f64 {
    START.elapsed().as_secs_f64()
}

fn apply_flags(st: &State) {
    let ui = &st.prefs.ui;
    LITE.store(ui.lite, Ordering::Relaxed);
    let changed = (FPS_LIMIT.swap(ui.fps_limit, Ordering::Relaxed) != ui.fps_limit)
        | (FPS_MONITOR.swap(ui.fps_monitor, Ordering::Relaxed) != ui.fps_monitor)
        | !LIMIT_SET.swap(true, Ordering::Relaxed);
    if changed {
        // Pointer motion asks for frames at once; with no vsync that is as
        // fast as the machine can draw. Pace those repaints too (in monitor
        // mode, note_frame raises this to the fastest monitor's rate).
        FASTEST_MHZ.store(0, Ordering::Relaxed);
        egui_winit::set_min_motion_frame_interval(match (ui.fps_monitor, ui.fps_limit) {
            (true, _) => Duration::from_secs_f64(1.0 / 60.0),
            (false, 0) => Duration::ZERO,
            (false, n) => Duration::from_secs_f64(1.0 / n as f64),
        });
    }
    REDUCE.store(ui.reduce_motion, Ordering::Relaxed);
    RADIAL.store(ui.menu_style != "native", Ordering::Relaxed);
    GHOST.store(ui.ghost, Ordering::Relaxed);
    *THEME.write().unwrap() = ui.bubble_theme.clone();
}

// ---------------------------------------------------------------------------
// monitors (cached, physical px)
// ---------------------------------------------------------------------------

static MONITORS: Mutex<(f64, Vec<platform::Monitor>)> = Mutex::new((-10.0, Vec::new()));

pub fn with_monitors<T>(f: impl FnOnce(&[platform::Monitor]) -> T) -> T {
    let mut g = MONITORS.lock().unwrap();
    let t = now();
    if t - g.0 > 2.0 {
        g.1 = platform::monitors();
        g.0 = t;
    }
    f(&g.1)
}

pub fn pixel_rect([x, y, w, h]: platform::Rect) -> Rect {
    Rect::from_min_max(pos2(x as f32, y as f32), pos2((x + w) as f32, (y + h) as f32))
}

/// Use the monitor at the desktop origin for new pets, even when another
/// monitor ends at x=0 or y=0.
fn default_work_area(ppp: f32) -> Rect {
    with_monitors(|monitors| {
        let origin = pos2(0.5, 0.5);
        monitors.iter()
            .min_by(|a, b| {
                let distance = |m: &platform::Monitor| pixel_rect(m.bounds).distance_sq_to_pos(origin);
                distance(a).total_cmp(&distance(b))
            })
            .map(|m| pixel_rect(m.work) / ppp)
            .unwrap_or_else(|| pixel_rect([0.0, 0.0, 1920.0, 1080.0]) / ppp)
    })
}

/// Give menus and bubbles the visible part of the window. Join adjacent
/// work areas when they cover a rectangle, avoiding gaps on offset screens.
pub fn work_area_local(pos: [f32; 2], size: [f32; 2], ppp: f32) -> Rect {
    let win = Rect::from_min_size(pos2(pos[0], pos[1]), vec2(size[0], size[1]));
    let visible = with_monitors(|monitors| {
        monitors.iter()
            .map(|m| win.intersect(pixel_rect(m.work) / ppp))
            .filter(Rect::is_positive)
            .reduce(|a, b| {
                let both = a.union(b);
                if a.intersects(b) && (a.x_range() == b.x_range() || a.y_range() == b.y_range()) {
                    both
                } else if a.area() > b.area() {
                    a
                } else {
                    b
                }
            })
            .unwrap_or(win)
    });
    visible.translate(-win.min.to_vec2())
}

// ---------------------------------------------------------------------------
// fonts
// ---------------------------------------------------------------------------

pub struct Fonts {
    defs: FontDefinitions,
    db: Option<fontdb::Database>,
    loaded: HashMap<String, FontFamily>,
}

impl Default for Fonts {
    fn default() -> Self {
        Fonts { defs: FontDefinitions::default(), db: None, loaded: HashMap::new() }
    }
}

impl Fonts {
    fn db(&mut self) -> &mut fontdb::Database {
        self.db.get_or_insert_with(|| {
            let mut db = fontdb::Database::new();
            db.load_system_fonts();
            db
        })
    }

    /// Add system fallbacks so Korean, Japanese and Chinese text renders.
    pub fn init(&mut self, ctx: &egui::Context) {
        let wanted = [
            "Noto Sans CJK KR",
            "Noto Sans KR",
            "Noto Sans CJK JP",
            "Noto Sans CJK SC",
            "Source Han Sans K",
            "Source Han Sans KR",
            "Malgun Gothic",
            "Apple SD Gothic Neo",
            "NanumGothic",
            "Microsoft YaHei",
            "Hiragino Sans",
            "Yu Gothic",
            "WenQuanYi Micro Hei",
        ];
        let mut added = 0;
        for name in wanted {
            if added >= 2 {
                break;
            }
            if let Some(data) = self.load_family(name) {
                let key = format!("sys:{name}");
                self.defs.font_data.insert(key.clone(), Arc::new(data));
                for fam in [FontFamily::Proportional, FontFamily::Monospace] {
                    self.defs.families.entry(fam).or_default().push(key.clone());
                }
                added += 1;
            }
        }
        // Emoji / symbols fallback.
        for name in ["Noto Color Emoji", "Segoe UI Emoji", "Apple Color Emoji", "Noto Emoji", "Symbola"] {
            if name.contains("Color") || name.contains("Apple") {
                // Bitmap color fonts are not supported by epaint.
                continue;
            }
            if let Some(data) = self.load_family(name) {
                let key = format!("sys:{name}");
                self.defs.font_data.insert(key.clone(), Arc::new(data));
                self.defs.families.entry(FontFamily::Proportional).or_default().push(key);
                break;
            }
        }
        ctx.set_fonts(self.defs.clone());
    }

    /// A system font, memory-mapped (faces of one file share the mapping).
    fn load_family(&mut self, name: &str) -> Option<FontData> {
        let db = self.db();
        let q = fontdb::Query { families: &[fontdb::Family::Name(name)], ..Default::default() };
        let id = db.query(&q)?;
        // SAFETY: the file is mapped read-only. Package managers replace font
        // files rather than rewrite them in place, so the mapping stays valid.
        let (blob, index) = unsafe { db.make_shared_face_data(id) }?;
        Some(FontData::from_blob(blob, index))
    }

    fn family_with(&mut self, ctx: &egui::Context, key: String, data: FontData) -> FontFamily {
        if let Some(f) = self.loaded.get(&key) {
            return f.clone();
        }
        let fam = FontFamily::Name(key.clone().into());
        self.defs.font_data.insert(key.clone(), Arc::new(data));
        let mut list = vec![key.clone()];
        list.extend(self.defs.families.get(&FontFamily::Proportional).cloned().unwrap_or_default());
        self.defs.families.insert(fam.clone(), list);
        ctx.set_fonts(self.defs.clone());
        self.loaded.insert(key, fam.clone());
        fam
    }

    /// A character's own font file.
    pub fn char_font(&mut self, ctx: &egui::Context, char_id: &str, bytes: Vec<u8>) -> FontFamily {
        // Validate before handing it to egui (a bad font would panic in ab_glyph).
        if skrifa::FontRef::from_index(&bytes, 0).is_err() {
            return FontFamily::Proportional;
        }
        let key = format!("char:{char_id}:{}", bytes.len());
        self.family_with(ctx, key, FontData::from_owned(bytes))
    }

    /// A named system font (bubble `family`), first name of a CSS list.
    pub fn system_family(&mut self, ctx: &egui::Context, css: &str) -> Option<FontFamily> {
        for name in css.split(',') {
            let name = name.trim().trim_matches(|c| c == '"' || c == '\'');
            if name.is_empty() || ["sans-serif", "serif", "monospace", "system-ui", "cursive"].contains(&name) {
                continue;
            }
            let key = format!("sysfam:{name}");
            if let Some(f) = self.loaded.get(&key) {
                return Some(f.clone());
            }
            if let Some(data) = self.load_family(name) {
                return Some(self.family_with(ctx, key, data));
            }
        }
        None
    }
}

// ---------------------------------------------------------------------------
// shared state between the root and pet viewports
// ---------------------------------------------------------------------------

pub struct Shared {
    pub store: Arc<Store>,
    pub tx: Textures,
    pub renderer: SharedRenderer,
    pub audio: Mutex<Audio>,
    pub fonts: Mutex<Fonts>,
    /// (pet id, request) from pet windows for the root to handle.
    pub events: Mutex<Vec<(String, Request)>>,
    pub patches: Mutex<Vec<(String, Vec<(String, serde_json::Value)>)>>,
    pub has_shape: bool,
    #[cfg(target_os = "linux")]
    pub gaze: Arc<Mutex<crate::eyes::tracking::Samples>>,
    #[cfg(not(target_os = "linux"))]
    cursor_sample: Mutex<Option<(Instant, Option<[f64; 2]>)>>,
}

type PetRef = Arc<Mutex<Pet>>;

pub struct App {
    pub shared: Arc<Shared>,
    pub state: State,
    pub data_dir: PathBuf,
    pub pets: Vec<PetRef>,
    pub settings_open: bool,
    pub ui: crate::studio::Studio,
    quit: bool,
    started: bool,
    save_at: Option<f64>,
    listener: crate::react::Listener,
    #[cfg(target_os = "linux")]
    tracker: crate::eyes::tracking::Tracker,
    resting: bool,
    idle_check: f64,
    launch_ms: i64,
    rot_next: f64,
    rot_force: bool,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, data_dir: PathBuf, show_settings: bool, open: Vec<PathBuf>) -> App {
        let store = Arc::new(Store::open(&data_dir).expect("open data dir"));
        let mut state = State::load(&data_dir);
        crate::defaults::initialize(&store, &mut state);
        apply_flags(&state);
        let mut fonts = Fonts::default();
        fonts.init(&cc.egui_ctx);
        crate::studio::style(&cc.egui_ctx, &state.prefs.ui.theme);
        let shared = Arc::new(Shared {
            store,
            tx: Textures::default(),
            renderer: Arc::new(Mutex::new(None)),
            audio: Mutex::new(Audio::default()),
            fonts: Mutex::new(fonts),
            events: Mutex::new(Vec::new()),
            patches: Mutex::new(Vec::new()),
            has_shape: platform::has_shape(),
            #[cfg(target_os = "linux")]
            gaze: Default::default(),
            #[cfg(not(target_os = "linux"))]
            cursor_sample: Default::default(),
        });
        let pets = state.pets.iter().map(|c| Arc::new(Mutex::new(Pet::new(c.clone(), &shared.store)))).collect();
        let mut ui = crate::studio::Studio::default();
        if let Some(f) = open.into_iter().next() {
            ui.open_file(&shared, f);
        }
        let settings_open = show_settings || !state.onboarded || state.prefs.ui.open_on_start || ui.import_pending();
        App {
            shared, state, data_dir, pets, settings_open, ui, quit: false, started: false, save_at: None,
            listener: Default::default(),
            #[cfg(target_os = "linux")]
            tracker: Default::default(),
            resting: false, idle_check: 0.0, launch_ms: crate::remind::now_ms(), rot_next: now() + 1.5, rot_force: false,
        }
    }

    pub fn save_soon(&mut self) {
        self.save_at = Some(now() + 0.5);
    }

    fn save_now(&mut self) {
        // Copy pet configs back.
        self.state.pets = self.pets.iter().map(|p| p.lock().unwrap().cfg.clone()).collect();
        if let Err(e) = self.state.save(&self.data_dir) {
            log::error!("saving settings: {e}");
        }
        self.save_at = None;
    }

    pub fn add_pet(&mut self, char_id: &str) {
        let cfg = self.state.new_pet(char_id, start_size(&self.shared.store, char_id));
        self.pets.push(Arc::new(Mutex::new(Pet::new(cfg, &self.shared.store))));
        self.save_soon();
    }

    pub fn remove_pet(&mut self, pet_id: &str) {
        if let Some(i) = self.pets.iter().position(|p| p.lock().unwrap().cfg.id == pet_id) {
            let p = self.pets.remove(i);
            #[cfg(target_os = "linux")]
            {
                let id = p.lock().unwrap().vid;
                self.shared.gaze.lock().unwrap().windows.remove(&id);
            }
            let mut p = p.lock().unwrap();
            self.state.remember(&p.cfg);
            if let Some(a) = p.assets.take() {
                a.free(&self.shared.tx);
            }
        }
        self.save_soon();
    }

    /// Re-read a character in every pet that shows it.
    pub fn reload_char(&mut self, char_id: &str) {
        self.shared.store.invalidate(char_id);
        for p in &self.pets {
            let mut p = p.lock().unwrap();
            if p.cfg.char_id == char_id {
                p.reload(&self.shared.store);
            }
        }
    }

    pub fn pet_by_id(&self, pet_id: &str) -> Option<PetRef> {
        self.pets.iter().find(|p| p.lock().unwrap().cfg.id == pet_id).cloned()
    }

    fn handle_events(&mut self, ctx: &egui::Context) {
        let evs: Vec<(String, Request)> = std::mem::take(&mut *self.shared.events.lock().unwrap());
        for (pid, ev) in evs {
            match ev {
                Request::OpenSettings => {
                    self.settings_open = true;
                    ctx.send_viewport_cmd(ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(ViewportCommand::Focus);
                }
                Request::OpenParts => {
                    self.settings_open = true;
                    self.ui.open_parts(&pid);
                    ctx.send_viewport_cmd(ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(ViewportCommand::Focus);
                }
                Request::Close => self.remove_pet(&pid),
                Request::Quit => self.quit = true,
                Request::Save => self.save_soon(),
                Request::Capture | Request::RecordGif => {
                    if let Some(p) = self.pet_by_id(&pid) {
                        self.ui.capture(&[p], matches!(ev, Request::RecordGif), &self.state);
                    }
                }
                Request::RemindDone { kind, slot } => {
                    self.ui.reminder_done(&mut self.state, &kind, &slot);
                    self.save_soon();
                }
            }
        }
        let patches: Vec<_> = std::mem::take(&mut *self.shared.patches.lock().unwrap());
        for (char_id, kv) in patches {
            let pairs: Vec<(&str, serde_json::Value)> = kv.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
            if let Err(e) = self.shared.store.write_kv(&char_id, &pairs) {
                log::error!("saving {char_id}: {e}");
            }
            // Other pets with the same character pick up the change.
            for p in &self.pets {
                let mut p = p.lock().unwrap();
                if p.cfg.char_id == char_id {
                    for (k, v) in &kv {
                        p.ch.insert(k.clone(), v.clone());
                    }
                }
            }
        }
    }

    fn show_pets(&mut self, ctx: &egui::Context) {
        for pet in &self.pets {
            let p = pet.lock().unwrap();
            let vid = p.vid;
            let builder = p.viewport_builder();
            drop(p);
            let pet = pet.clone();
            let shared = self.shared.clone();
            ctx.show_viewport_deferred(vid, builder, move |ui, _class| {
                pet_frame(ui, &pet, &shared);
            });
        }
    }
}

/// `startSize` from character.json (0 = none).
fn start_size(store: &clickling_core::store::Store, char_id: &str) -> f32 {
    store.read(char_id).get("startSize").and_then(serde_json::Value::as_f64).filter(|v| *v > 0.0).unwrap_or(0.0) as f32
}

fn first_place(p: &mut Pet, ppp: f32) {
    let (x, y) = match (p.cfg.x, p.cfg.y) {
        (Some(x), Some(y)) => {
            let scale = p.cfg.position_ppp.unwrap_or(ppp) / ppp;
            let at = p.geo.rescale_origin(pos2(x, y), scale);
            (at.x, at.y)
        }
        _ => {
            let a = default_work_area(ppp);
            let n = p.cfg.id.trim_start_matches(|c: char| !c.is_ascii_digit()).parse::<f32>().unwrap_or(1.0);
            let x = a.max.x - p.geo.w * 0.5 - p.geo.size * (0.6 + 0.9 * (n - 1.0) % 4.0) - 40.0;
            let y = a.max.y - p.geo.h + p.geo.below - 8.0;
            (x, y)
        }
    };
    p.place(x, y);
    p.pos_dirty = true;
}

/// One frame of a pet window.
fn pet_frame(ui: &mut egui::Ui, pet: &PetRef, shared: &Arc<Shared>) {
    let ctx = ui.ctx().clone();
    note_frame(&ctx);
    let mut p = pet.lock().unwrap();
    let now = now();
    let ppp = ctx.pixels_per_point();
    p.update_scale(ppp);
    if p.needs_first_place() {
        first_place(&mut p, ppp);
        platform::pet_hints(&p.title);
    }
    {
        let mut fonts = shared.fonts.lock().unwrap();
        p.poll_load(&ctx, &shared.tx, &mut fonts);
    }
    // With an input shape the global cursor only feeds drags; without one
    // it also drives click-through, so it is polled every frame there.
    #[cfg(target_os = "linux")]
    let need_cursor = !shared.has_shape || p.dragging() || ctx.input(|i| i.pointer.any_down() || i.pointer.any_released());
    #[cfg(target_os = "linux")]
    let raw = need_cursor.then(platform::cursor).flatten();
    #[cfg(not(target_os = "linux"))]
    let raw = {
        let mut sample = shared.cursor_sample.lock().unwrap();
        if p.dragging() || ctx.input(|i| i.pointer.any_down() || i.pointer.any_released())
            || sample.is_none_or(|(when, _)| when.elapsed() >= Duration::from_millis(3)) {
            *sample = Some((Instant::now(), platform::cursor()));
        }
        sample.unwrap().1
    };
    let cursor = raw.map(|c| [(c[0] / ppp as f64) as f32, (c[1] / ppp as f64) as f32]);
    // The window manager has the last word on where the window is: when it
    // sits somewhere other than asked (kept on screen, moved with a
    // window-drag key…), go from there instead of fighting it.
    p.seen = ctx.input(|i| i.viewport().outer_rect).map(|r| [r.min.x, r.min.y]);
    if !p.dragging()
        && !p.pos_dirty
        && now - p.moved_at > 0.6
        && let Some(r) = ctx.input(|i| i.viewport().outer_rect)
    {
        let at = [r.min.x.round(), r.min.y.round()];
        if (at[0] - p.pos[0]).abs() > 1.0 || (at[1] - p.pos[1]).abs() > 1.0 {
            p.moved_to(at);
            p.moved_at = now;
        }
    }
    #[cfg(target_os = "linux")]
    {
        p.gaze.cursor = shared.gaze.lock().unwrap().point;
    }
    #[cfg(not(target_os = "linux"))]
    {
        let scale = if cfg!(target_os = "macos") { ctx.native_pixels_per_point().unwrap_or(1.0) } else { 1.0 };
        p.gaze.cursor = raw.map(|c| c.map(|v| v as f32 * scale));
    }
    let mut wait = {
        let mut audio = shared.audio.lock().unwrap();
        p.frame(ui, now, &shared.tx, &shared.renderer, &mut audio, cursor)
    };
    #[cfg(target_os = "linux")]
    {
        let mut samples = shared.gaze.lock().unwrap();
        if let Some(rig) = p.eyes.as_ref().filter(|r| r.follow && !p.resting && !reduce_motion()) {
            samples.windows.insert(p.vid, (p.gaze.center, rig.radius));
        } else {
            samples.windows.remove(&p.vid);
        }
    }
    // Window placement.
    if p.pos_dirty {
        p.pos_dirty = false;
        p.moved_at = now;
        let [w, h] = p.win_size();
        ctx.send_viewport_cmd(ViewportCommand::OuterPosition(pos2(p.pos[0], p.pos[1])));
        if ctx.input(|i| i.viewport().inner_rect).is_none_or(|r| (r.width() - w).abs() > 0.5 || (r.height() - h).abs() > 0.5) {
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(vec2(w, h)));
        }
    }
    // Input region / click-through.
    let ghost = ghost();
    if ghost != p.ghost_applied {
        p.ghost_applied = ghost;
        p.shape_dirty = true;
    }
    // The cursor in window points, and whether it is over the window.
    let local = cursor.map(|c| {
        let at = p.seen.unwrap_or(p.pos);
        pos2(c[0] - at[0], c[1] - at[1])
    });
    let inside = local.filter(|l| l.x >= 0.0 && l.y >= 0.0 && l.x < p.geo.w && l.y < p.geo.h);
    let hot = inside.is_some_and(|l| p.hot.iter().any(|r| r.contains(l)));
    {
        if shared.has_shape {
            // The input shape follows the drawing closely (see hit_mask). It
            // must not depend on the cursor: through XWayland the cursor is
            // only known while it is over an X11 window.
            if p.shape_dirty && p.assets.is_some() {
                p.rebuild_mask();
                let ok = if ghost {
                    platform::set_input_region(&p.title, Some(&p.hot_rects_px()))
                } else if p.cfg.click_through {
                    let r = p.input_rects();
                    platform::set_input_region(&p.title, Some(&r))
                } else {
                    platform::set_input_region(&p.title, None)
                };
                if ok {
                    p.shape_dirty = false;
                }
            }
            if p.rig_moving() {
                // Rig parts move: refresh the region a few times a second.
                p.shape_dirty = true;
            }
        } else if p.assets.is_some() {
            if p.shape_dirty {
                p.rebuild_mask();
                p.shape_dirty = false;
            }
            // Poll the cursor and let clicks through where nothing is drawn.
            if cursor.is_some() {
                let solid = inside.is_some_and(|l| hot || (!ghost && (!p.cfg.click_through || (p.mask_at(l) && p.solid_near(l)) || p.dragging())));
                if solid != p.solid_under_cursor {
                    p.solid_under_cursor = solid;
                    ctx.send_viewport_cmd(ViewportCommand::MousePassthrough(!solid));
                }
                if inside.is_some() || p.dragging() {
                    wait = wait.min(0.05);
                } else {
                    wait = wait.min(0.12);
                }
            }
        }
    }
    // Requests for the app.
    let reqs = std::mem::take(&mut p.requests);
    let patch = p.take_patch();
    if !reqs.is_empty() || !patch.is_empty() {
        let id = p.cfg.id.clone();
        let cid = p.cfg.char_id.clone();
        shared.events.lock().unwrap().extend(reqs.into_iter().map(|r| (id.clone(), r)));
        if !patch.is_empty() {
            shared.patches.lock().unwrap().push((cid, patch));
        }
        ctx.request_repaint_of(ViewportId::ROOT);
    }
    // The normal five-second idle sentinel mustn't swallow a longer
    // inactivity or return timer on a character with no idle animation.
    if wait >= 5.0 && p.eyes.is_some() && p.gaze.deadline.is_finite() {
        ctx.request_repaint_after(Duration::from_secs_f64((p.gaze.deadline - now).max(0.0)));
    }
    drop(p);
    if wait < 5.0 {
        // The pet's deadlines are relative to frame start. Account for
        // simulation, painting and platform calls before starting the timer.
        let remaining = wait - (crate::app::now() - now);
        ctx.request_repaint_after(Duration::from_secs_f64(remaining.max(0.0)));
    }
}

impl eframe::App for App {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if !self.started {
            self.started = true;
            if !self.settings_open {
                ctx.send_viewport_cmd(ViewportCommand::Visible(false));
            }
        }
        self.handle_events(ctx);
        // Closing the settings window hides it while characters remain.
        if ctx.input(|i| i.viewport().close_requested()) && !self.quit {
            if !self.pets.is_empty() {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                ctx.send_viewport_cmd(ViewportCommand::Visible(false));
                self.settings_open = false;
                self.state.onboarded = true;
                self.save_soon();
            }
        }
        if self.quit {
            self.save_now();
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        apply_flags(&self.state);
        self.rest(ctx);
        self.react(ctx);
        self.rotate_tick(ctx);
        self.show_pets(ctx);
        self.ui.tick(ctx, &self.shared, &mut self.state, &self.pets, now());
        if let Some(t) = self.save_at {
            if now() >= t {
                self.save_now();
            } else {
                ctx.request_repaint_after(Duration::from_secs_f64(t - now()));
            }
        }
        // Wake periodically for reminders and settings sync.
        ctx.request_repaint_after(Duration::from_secs(5));
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        note_frame(ui.ctx());
        if !self.settings_open {
            return;
        }
        let actions = crate::studio::show(ui, &mut self.ui, &self.shared, &mut self.state, &self.pets);
        for a in actions {
            self.apply(ui.ctx(), a);
        }
    }

    fn on_exit(&mut self, _gl: Option<&glow::Context>) {
        self.save_now();
    }
}

impl App {
    /// Feed key presses and beats to the characters that want them.
    fn react(&mut self, ctx: &egui::Context) {
        let r = &self.state.prefs.react;
        crate::react::set_prefs(r.sense, r.gain, r.beat_offset);
        let (mut keys, mut music) = (false, false);
        #[cfg(target_os = "linux")]
        let mut eyes = false;
        for p in &self.pets {
            let p = p.lock().unwrap();
            keys |= p.cfg.typing;
            music |= p.cfg.music && !p.resting;
            #[cfg(target_os = "linux")]
            if !p.resting && p.eyes.as_ref().is_some_and(|r| r.follow && r.eyes.iter().any(|e| !e.pupil.file.is_empty() && e.poses.contains(&true))) {
                eyes = true;
            }
        }
        #[cfg(target_os = "linux")]
        self.tracker.want(eyes && !reduce_motion() && (!platform::wayland_session() || platform::kde_session()), &self.shared.gaze, ctx);
        self.listener.want(keys, music, ctx);
        let every = r.key_every;
        let sigs: Vec<crate::react::Signal> = self.listener.rx.try_iter().collect();
        let now = now();
        for s in sigs {
            match s {
                crate::react::Signal::Key => {
                    if !self.listener.key_passes(every) {
                        continue;
                    }
                    for p in &self.pets {
                        let mut p = p.lock().unwrap();
                        if p.cfg.typing && !p.resting {
                            p.key(now);
                            ctx.request_repaint_of(p.vid);
                        }
                    }
                }
                crate::react::Signal::Beat { strength, interval } => {
                    for p in &self.pets {
                        let mut p = p.lock().unwrap();
                        if p.cfg.music && !p.resting {
                            p.beat(strength, interval, now);
                            ctx.request_repaint_of(p.vid);
                        }
                    }
                }
            }
        }
    }

    /// Swap characters in and out (see [`crate::rotate`]).
    fn rotate_tick(&mut self, ctx: &egui::Context) {
        let t = now();
        if t < self.rot_next {
            ctx.request_repaint_after(Duration::from_secs_f64((self.rot_next - t).min(60.0)));
            return;
        }
        self.rot_next = t + 60.0;
        ctx.request_repaint_after(Duration::from_secs(60));
        let r = &self.state.prefs.rotate;
        if !r.on || r.pool.is_empty() || self.ui.capture_busy() {
            self.rot_force = false;
            return;
        }
        let key = crate::rotate::period_key(&r.every, self.launch_ms, crate::remind::now_ms());
        if key == r.slot && !std::mem::take(&mut self.rot_force) {
            return;
        }
        // Drop characters that no longer exist.
        let known: std::collections::HashSet<String> = self.shared.store.ids().into_iter().collect();
        self.state.prefs.rotate.pool.retain(|c| known.contains(c));
        let picked = crate::rotate::pick(&self.state.prefs.rotate, &mut rand::rng());
        let pool = self.state.prefs.rotate.pool.clone();
        let current: Vec<(usize, String)> = self
            .pets
            .iter()
            .enumerate()
            .filter_map(|(i, p)| {
                let c = p.lock().unwrap().cfg.char_id.clone();
                pool.contains(&c).then_some((i, c))
            })
            .collect();
        let plan = crate::rotate::plan(&current, &picked);
        for (i, cid) in &plan.reassign {
            let mut p = self.pets[*i].lock().unwrap();
            self.state.remember(&p.cfg);
            let (x, y) = (p.cfg.x, p.cfg.y);
            let (id, start) = (p.cfg.id.clone(), start_size(&self.shared.store, cid));
            let mut cfg = crate::settings::PetCfg { id, char_id: cid.clone(), x, y, position_ppp: p.cfg.position_ppp, ..Default::default() };
            self.state.recall_into(&mut cfg, start);
            p.cfg = cfg;
            p.char_dir = self.shared.store.dir_of(cid);
            p.reload(&self.shared.store);
        }
        let close: Vec<String> = plan.close.iter().map(|&i| self.pets[i].lock().unwrap().cfg.id.clone()).collect();
        for id in close {
            self.remove_pet(&id);
        }
        for cid in &plan.add {
            self.add_pet(cid);
        }
        let r = &mut self.state.prefs.rotate;
        r.slot = key;
        r.shown = picked;
        self.save_soon();
    }

    /// Pause animation while the user is away.
    fn rest(&mut self, ctx: &egui::Context) {
        let t = now();
        if t - self.idle_check < 5.0 {
            return;
        }
        self.idle_check = t;
        let u = &self.state.prefs.ui;
        let away = u.rest_idle && platform::idle_seconds().is_some_and(|s| s >= u.rest_min as f64 * 60.0);
        if away != self.resting {
            self.resting = away;
            for p in &self.pets {
                let mut p = p.lock().unwrap();
                p.set_resting(away, t);
                ctx.request_repaint_of(p.vid);
            }
        }
    }
}

/// What the settings UI asks the app to do.
pub enum Action {
    AddPet(String),
    RemovePet(String),
    ReloadChar(String),
    Save,
    Quit,
    HideSettings,
    /// Pick new characters for rotation now.
    RotateNow,
}

impl App {
    fn apply(&mut self, ctx: &egui::Context, a: Action) {
        match a {
            Action::AddPet(id) => self.add_pet(&id),
            Action::RemovePet(id) => self.remove_pet(&id),
            Action::ReloadChar(id) => self.reload_char(&id),
            Action::Save => self.save_soon(),
            Action::Quit => self.quit = true,
            Action::RotateNow => {
                self.rot_force = true;
                self.rot_next = 0.0;
            }
            Action::HideSettings => {
                self.settings_open = false;
                self.state.onboarded = true;
                ctx.send_viewport_cmd(ViewportCommand::Visible(false));
                self.save_soon();
            }
        }
    }
}
