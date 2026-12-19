// SPDX-License-Identifier: GPL-3.0-or-later
//! The settings window: desktop characters, the character studio,
//! reminders, music and typing, sharing, and app options.

use crate::app::{Action, Shared};
use crate::pet::Pet;
use crate::remind::{self, Alarm, LocalClock};
use crate::settings::State;
use clickling_core::bundle::{self, ExportOptions, ImportOptions};
use clickling_core::js::Obj;
use clickling_core::model;
use egui::{Color32, RichText, Ui};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

type PetRef = Arc<Mutex<Pet>>;

mod eyes;
mod frames;
mod sections;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Page {
    #[default]
    Desktop,
    Character,
    Reminders,
    React,
    Share,
    About,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum CharTab {
    #[default]
    Images,
    Eyes,
    Parts,
    Motion,
    Pats,
    Sound,
    Bubble,
    Lines,
    Credits,
}

#[derive(Default)]
pub struct Studio {
    pub page: Page,
    tab: CharTab,
    eye_editor: eyes::Editor,
    /// Character being edited.
    cur: String,
    /// Working copy of the character, flushed to disk after edits settle.
    draft: Option<(String, Obj)>,
    dirty_at: Option<f64>,
    thumbs: HashMap<String, egui::TextureHandle>,
    msg: Option<(String, bool, f64)>,
    // share
    import_path: Option<PathBuf>,
    peek: Option<Result<bundle::Peek, String>>,
    owner_code: String,
    export_sel: Vec<String>,
    export: ExportOptionsUi,
    // lines
    line_key: String,
    new_line: String,
    // reminders
    remind_last: i64,
    edit_alarm: Option<Alarm>,
    new_todo: String,
    // capture
    cap_job: Option<CapJob>,
    last_capture: Option<PathBuf>,
    dialog: Option<DialogJob>,
    tr_fps: u16,
    /// Work running on other threads; each sends back what to do with its result.
    jobs: Vec<BgJob>,
    /// Layers of a Krita/OpenRaster file waiting to be assigned to pictures.
    layers: Option<LayerImport>,
    /// Head-top doll being edited (0–2).
    doll: usize,
    /// Part whose pickup settings are shown (a `partOrder` token).
    lift_part: String,
    /// Named bubble style being edited (its id).
    style_sel: String,
    /// Character to reload once the mouse button is up (see [`RELOAD_KEYS`]).
    reload_after: Option<String>,
    /// Pose picture whose in-between frames are shown (see [`frames`]).
    pose_sel: Option<String>,
}

type Apply = Box<dyn FnOnce(&mut Studio, &Arc<Shared>, &[PetRef], &mut Vec<Action>) + Send>;

struct BgJob {
    what: String,
    rx: std::sync::mpsc::Receiver<Apply>,
}

/// The "Import layers" panel.
struct LayerImport {
    id: String,
    file: String,
    doc: crate::layered::Doc,
    /// Picture slot chosen for each source (see [`LayerImport::sources`]).
    pick: Vec<Option<&'static str>>,
    thumbs: Vec<Option<egui::TextureHandle>>,
}

impl LayerImport {
    fn new(id: String, file: String, doc: crate::layered::Doc) -> LayerImport {
        let mut li = LayerImport { id, file, doc, pick: vec![], thumbs: vec![] };
        let n = li.sources().len();
        li.pick = vec![None; n];
        li.thumbs = vec![None; n];
        let mut used = Vec::new();
        let extra = li.extra();
        for i in extra..n {
            let l = &li.doc.layers[i - extra];
            if l.img.is_none() {
                continue;
            }
            if let Some(slot) = crate::layered::guess_slot(&l.name, &SLOTS) {
                if !used.contains(&slot) {
                    used.push(slot);
                    li.pick[i] = Some(slot);
                }
            }
        }
        li
    }

    /// Sources before the layers: the whole picture and the animation.
    fn extra(&self) -> usize {
        1 + self.doc.anim.is_some() as usize
    }

    /// (name, note, picture) for every row: whole picture, animation, layers.
    fn sources(&self) -> Vec<(String, String, Option<crate::layered::Placed>)> {
        let d = &self.doc;
        let mut v = vec![("Whole picture".to_string(), "as the painting program shows it".to_string(), Some(crate::layered::Placed { x: 0, y: 0, img: d.merged.clone() }))];
        if let Some(a) = &d.anim {
            let total: u32 = a.delays.iter().sum();
            v.push(("Animation".into(), format!("{} frames, {:.2} s, saved as an animated PNG", a.frames.len(), total as f64 / 1000.0), Some(crate::layered::Placed { x: 0, y: 0, img: a.frames[0].clone() })));
        }
        for l in &d.layers {
            let mut note = l.note.clone().unwrap_or_default();
            if !l.visible {
                note = if note.is_empty() { "hidden".into() } else { format!("hidden, {note}") };
            }
            if l.group && note.is_empty() {
                note = "group".into();
            }
            let name = if l.path.is_empty() { l.name.clone() } else { format!("{} / {}", l.path, l.name) };
            v.push((name, note, l.img.clone()));
        }
        v
    }
}

/// What a file dialog asks for.
pub enum Ask {
    Open(&'static [(&'static str, &'static [&'static str])]),
    OpenMany(&'static [(&'static str, &'static [&'static str])]),
    Save(&'static [(&'static str, &'static [&'static str])], String),
    Folder(PathBuf),
}

type DialogDone = Box<dyn FnOnce(&mut Studio, &Arc<Shared>, &mut State, &[PetRef], Vec<PathBuf>, &mut Vec<Action>) + Send>;

/// A file dialog running off the UI thread, so characters keep moving.
struct DialogJob {
    rx: std::sync::mpsc::Receiver<Option<Vec<PathBuf>>>,
    done: DialogDone,
}

fn run_dialog(ask: Ask) -> Option<Vec<PathBuf>> {
    let filtered = |filters: &[(&str, &[&str])]| {
        let mut d = rfd::FileDialog::new();
        for (n, e) in filters {
            d = d.add_filter(*n, e);
        }
        d
    };
    match ask {
        Ask::Open(f) => filtered(f).pick_file().map(|p| vec![p]),
        Ask::OpenMany(f) => filtered(f).pick_files().filter(|v| !v.is_empty()),
        Ask::Save(f, name) => filtered(f).set_file_name(name).save_file().map(|p| vec![p]),
        Ask::Folder(dir) => rfd::FileDialog::new().set_directory(dir).pick_folder().map(|p| vec![p]),
    }
}

/// A picture or GIF being made.
struct CapJob {
    gif: bool,
    pets: Vec<PetRef>,
    tracks: Vec<Option<Vec<crate::capture::RecFrame>>>,
    start: f64,
    len: f64,
    count_said: u32,
    ppp: f32,
    encode: Option<std::sync::mpsc::Receiver<Result<PathBuf, String>>>,
}

#[derive(Default)]
struct ExportOptionsUi {
    parts: bool,
    deco: bool,
    line_sounds: bool,
    edit_lock: bool,
    allow_reexport: bool,
    owner_code: String,
    init: bool,
}

pub fn style(ctx: &egui::Context, theme: &str) {
    let dark = theme != "light";
    let mut v = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    let accent = Color32::from_rgb(0x5c, 0xc2, 0x7a);
    v.selection.bg_fill = accent.gamma_multiply(0.6);
    v.hyperlink_color = accent;
    v.window_corner_radius = 10.into();
    ctx.set_visuals(v);
    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = egui::vec2(8.0, 6.0);
        s.spacing.button_padding = egui::vec2(10.0, 4.0);
    });
}

fn char_name(c: &Obj) -> String {
    c.get("name").and_then(Value::as_str).unwrap_or("").to_string()
}

impl Studio {
    fn flash(&mut self, text: impl Into<String>, ok: bool) {
        self.msg = Some((text.into(), ok, crate::app::now()));
    }

    pub fn open_parts(&mut self, _pet_id: &str) {
        self.page = Page::Character;
        self.tab = CharTab::Parts;
    }

    pub fn reminder_done(&mut self, state: &mut State, kind: &str, slot: &str) {
        if kind == "pill" && state.reminders.pill.track {
            let today = remind::today_str(&LocalClock);
            let t = &mut state.reminders.pill.taken;
            if t.date != today {
                t.date = today;
                t.times.clear();
            }
            if !t.times.iter().any(|x| x == slot) {
                t.times.push(slot.to_string());
            }
        }
    }

    /// Open a file dialog; `done` runs with the chosen path.
    pub fn ask(&mut self, ask: Ask, done: impl FnOnce(&mut Studio, &Arc<Shared>, &mut State, &[PetRef], PathBuf, &mut Vec<Action>) + Send + 'static) {
        self.ask_many(ask, move |st, sh, state, pets, mut v, actions| {
            if !v.is_empty() {
                done(st, sh, state, pets, v.swap_remove(0), actions)
            }
        });
    }

    /// Like [`Studio::ask`], for dialogs that may return several files.
    pub fn ask_many(&mut self, ask: Ask, done: impl FnOnce(&mut Studio, &Arc<Shared>, &mut State, &[PetRef], Vec<PathBuf>, &mut Vec<Action>) + Send + 'static) {
        if self.dialog.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        // macOS dialogs must run on the main thread; elsewhere keep the UI live.
        if cfg!(target_os = "macos") {
            let _ = tx.send(run_dialog(ask));
        } else {
            std::thread::Builder::new().name("dialog".into()).spawn(move || {
                let _ = tx.send(run_dialog(ask));
            }).ok();
        }
        self.dialog = Some(DialogJob { rx, done: Box::new(done) });
    }

    /// Run `work` on another thread; what it returns is applied on the UI thread.
    fn spawn(&mut self, what: impl Into<String>, work: impl FnOnce() -> Apply + Send + 'static) {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(work());
        });
        self.jobs.push(BgJob { what: what.into(), rx });
    }

    fn poll_jobs(&mut self, ctx: &egui::Context, shared: &Arc<Shared>, pets: &[PetRef], actions: &mut Vec<Action>) {
        let mut done = Vec::new();
        self.jobs.retain(|j| match j.rx.try_recv() {
            Ok(f) => {
                done.push(f);
                false
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => true,
            Err(_) => false,
        });
        for f in done {
            f(self, shared, pets, actions);
        }
        if !self.jobs.is_empty() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }

    fn poll_dialog(&mut self, ctx: &egui::Context, shared: &Arc<Shared>, state: &mut State, pets: &[PetRef], actions: &mut Vec<Action>) {
        let Some(job) = &self.dialog else { return };
        match job.rx.try_recv() {
            Ok(res) => {
                let job = self.dialog.take().unwrap();
                if let Some(p) = res {
                    (job.done)(self, shared, state, pets, p, actions);
                }
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => ctx.request_repaint_after(std::time::Duration::from_millis(150)),
            Err(_) => self.dialog = None,
        }
    }

    /// Show a character file on the Share page, ready to add.
    pub fn open_file(&mut self, shared: &Shared, path: PathBuf) {
        self.page = Page::Share;
        self.peek = Some(bundle::peek_file(&shared.store, &path).map_err(|e| e.to_string()));
        self.import_path = Some(path);
    }

    /// Save a picture (or record a GIF) of the given pets.
    pub fn capture(&mut self, pets: &[PetRef], gif: bool, state: &State) {
        if self.cap_job.is_some() || pets.is_empty() {
            return;
        }
        let now = crate::app::now();
        let len = if state.prefs.ui.gif_len >= 5 { 5.0 } else { 3.0 };
        // GIFs count down 3-2-1 (0.8 s each) first.
        let start = if gif { now + 2.45 } else { now + 0.05 };
        let mut ppp = 1.0;
        for p in pets {
            let mut p = p.lock().unwrap();
            ppp = p.ppp;
            p.start_rec(if gif { crate::capture::Recorder::new(start, len, 25.0, true) } else { crate::capture::Recorder::still(start) });
        }
        self.cap_job = Some(CapJob { gif, pets: pets.to_vec(), tracks: pets.iter().map(|_| None).collect(), start, len, count_said: 0, ppp, encode: None });
    }

    fn capture_tick(&mut self, ctx: &egui::Context, state: &State, now: f64) {
        let Some(job) = &mut self.cap_job else { return };
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
        if job.encode.is_none() {
            // Countdown bubbles.
            if job.gif && job.count_said < 3 && now >= job.start - 2.45 + 0.8 * job.count_said as f64 {
                let n = 3 - job.count_said;
                job.count_said += 1;
                if let Some(p) = job.pets.first() {
                    p.lock().unwrap().say_raw(&n.to_string(), now, 700.0);
                }
            }
            for (i, p) in job.pets.iter().enumerate() {
                if job.tracks[i].is_none() {
                    job.tracks[i] = p.lock().unwrap().take_rec(now);
                }
            }
            let timed_out = now > job.start + job.len + 6.0;
            if job.tracks.iter().all(Option::is_some) || timed_out {
                for p in &job.pets {
                    p.lock().unwrap().cancel_rec();
                }
                let tracks: Vec<_> = job.tracks.iter_mut().filter_map(Option::take).filter(|t| !t.is_empty()).collect();
                if tracks.is_empty() {
                    self.cap_job = None;
                    self.flash("Capture failed: no frames.", false);
                    return;
                }
                let name = job.pets.first().map(|p| char_name(&p.lock().unwrap().ch)).unwrap_or_default();
                let base = format!("{}-{}", sanitize(&name), timestamp());
                let dir = if state.prefs.ui.cap_dir.is_empty() { dirs_pictures() } else { PathBuf::from(&state.prefs.ui.cap_dir) };
                let (gif, ppp) = (job.gif, job.ppp);
                let opts = crate::capture::GifOpts {
                    bg: crate::capture::Background::parse(&state.prefs.ui.gif_bg),
                    square: state.prefs.ui.gif_square,
                    frames_too: state.prefs.ui.gif_frames,
                };
                let (tx, rx) = std::sync::mpsc::channel();
                let ctx2 = ctx.clone();
                std::thread::Builder::new()
                    .name("capture".into())
                    .spawn(move || {
                        let res = if gif {
                            crate::capture::encode_gif(&tracks, ppp, &opts).and_then(|(bytes, pngs)| crate::capture::save_gif(&dir, &base, &bytes, &pngs, 40))
                        } else {
                            crate::capture::compose_png(&tracks, ppp).and_then(|img| {
                                std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                                let path = dir.join(format!("{base}.png"));
                                img.save(&path).map_err(|e| e.to_string())?;
                                Ok(path)
                            })
                        };
                        let _ = tx.send(res);
                        ctx2.request_repaint_of(egui::ViewportId::ROOT);
                    })
                    .ok();
                job.encode = Some(rx);
            }
            return;
        }
        let Some(rx) = &job.encode else { return };
        match rx.try_recv() {
            Ok(res) => {
                let first = job.pets.first().cloned();
                self.cap_job = None;
                match res {
                    Ok(path) => {
                        let file = path.file_name().unwrap_or_default().to_string_lossy().to_string();
                        if let Some(p) = first {
                            p.lock().unwrap().say_raw(&format!("Saved {file}"), crate::app::now(), 2400.0);
                        }
                        self.last_capture = Some(path);
                        self.flash(format!("Saved {file}"), true);
                    }
                    Err(e) => {
                        log::error!("capture: {e}");
                        self.flash(format!("Capture failed: {e}"), false);
                    }
                }
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(_) => {
                self.cap_job = None;
                self.flash("Capture failed.", false);
            }
        }
    }

    pub fn import_pending(&self) -> bool {
        self.peek.is_some()
    }

    pub fn capture_busy(&self) -> bool {
        self.cap_job.is_some()
    }

    /// Background work: reminders, draft flushing, capture results.
    pub fn tick(&mut self, ctx: &egui::Context, shared: &Arc<Shared>, state: &mut State, pets: &[PetRef], now: f64) {
        // Flush the draft.
        if let Some(t) = self.dirty_at {
            if now - t > 0.4 {
                self.flush(shared);
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(450));
            }
        }
        // Reminders every 15 s.
        let ms = remind::now_ms();
        if self.remind_last == 0 {
            self.remind_last = ms;
        }
        if ms - self.remind_last >= 15_000 {
            let mut evs = remind::due(&state.reminders, self.remind_last, ms, &LocalClock);
            if ms - self.remind_last > 180_000 {
                let mut seen = std::collections::HashSet::new();
                evs.retain(|e| seen.insert(format!("{}{}", e.kind, e.id)));
            }
            self.remind_last = ms;
            for ev in evs {
                if ev.once {
                    if let Some(a) = state.reminders.alarms.iter_mut().find(|a| a.id == ev.id) {
                        a.on = false;
                    }
                }
                deliver(&ev, state, pets, shared);
            }
        }
        self.capture_tick(ctx, state, now);
    }

    fn draft<'a>(&'a mut self, shared: &Shared, id: &str) -> &'a mut Obj {
        if self.draft.as_ref().is_none_or(|d| d.0 != id) {
            self.flush(shared);
            self.draft = Some((id.to_string(), shared.store.read(id)));
        }
        &mut self.draft.as_mut().unwrap().1
    }

    fn flush(&mut self, shared: &Shared) {
        if let (Some(_), Some((id, obj))) = (self.dirty_at.take(), &self.draft) {
            if let Err(e) = shared.store.write(id, obj, false) {
                log::error!("saving {id}: {e}");
            }
        }
    }

    /// Change one field of the current character; pets see it at once.
    fn set(&mut self, shared: &Shared, pets: &[PetRef], id: &str, k: &str, v: Value) {
        let d = self.draft(shared, id);
        if d.get(k) == Some(&v) {
            return;
        }
        d.insert(k.to_string(), v.clone());
        self.dirty_at = Some(crate::app::now());
        if RELOAD_KEYS.contains(&k) || k.ends_with("Pos") {
            self.reload_after = Some(id.to_string());
        }
        for p in pets {
            let mut p = p.lock().unwrap();
            if p.cfg.char_id == id {
                p.ch.insert(k.to_string(), v.clone());
                if k == clickling_core::eyes::KEY {
                    p.eyes = clickling_core::eyes::Eyes::parse(&p.ch);
                }
                p.rebuild();
            }
        }
    }

    fn thumb(&mut self, ctx: &egui::Context, shared: &Shared, id: &str, c: &Obj, slot: &str) -> Option<egui::TextureHandle> {
        let file = c.get(slot).and_then(Value::as_str).unwrap_or("");
        if file.is_empty() {
            return None;
        }
        let key = format!("{id}/{slot}/{file}");
        if let Some(t) = self.thumbs.get(&key) {
            return Some(t.clone());
        }
        let bytes = shared.store.slot_image(id, c, slot)?;
        let dec = crate::img::decode(&bytes)?;
        let im = image::imageops::thumbnail(dec.first(), 96, 96);
        let ci = egui::ColorImage::from_rgba_unmultiplied([im.width() as usize, im.height() as usize], im.as_raw());
        let t = ctx.load_texture(key.clone(), ci, egui::TextureOptions::LINEAR);
        self.thumbs.insert(key, t.clone());
        Some(t)
    }
}

fn sanitize(s: &str) -> String {
    let s: String = s.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    if s.is_empty() { "clickling".into() } else { s }
}

fn timestamp() -> String {
    remind::local_stamp(remind::now_ms())
}

fn dirs_pictures() -> PathBuf {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_default();
    let p = home.join("Pictures");
    if p.is_dir() { p.join("Clickling") } else { home.join("Clickling") }
}

fn deliver(ev: &remind::Event, state: &State, pets: &[PetRef], shared: &Shared) {
    let mut targets: Vec<&PetRef> = Vec::new();
    if !ev.chars.is_empty() {
        targets = pets.iter().filter(|p| ev.chars.contains(&p.lock().unwrap().cfg.char_id)).collect();
    }
    if targets.is_empty() {
        if ev.target != "all" && !ev.target.is_empty() && ev.chars.is_empty() {
            targets = pets.iter().filter(|p| p.lock().unwrap().cfg.id == ev.target).collect();
        }
        if targets.is_empty() {
            targets = pets.iter().collect();
        }
    }
    let snd = match ev.kind {
        "pill" => &state.reminders.sound.pill,
        "water" => &state.reminders.sound.water,
        "todo" => &state.reminders.sound.todo,
        _ => &state.reminders.sound.alarm,
    };
    let group = state.reminders.group_name(&ev.group).map(String::from);
    let now = crate::app::now();
    let mut audio = shared.audio.lock().unwrap();
    for (i, p) in targets.into_iter().enumerate() {
        let sound = if i == 0 && snd.on { Some((snd.kind.as_str(), snd.vol)) } else { None };
        p.lock().unwrap().remind(ev, group.as_deref(), now, &mut audio, sound);
    }
}

// ---------------------------------------------------------------------------
// UI
// ---------------------------------------------------------------------------

pub fn show(ui: &mut Ui, st: &mut Studio, shared: &Arc<Shared>, state: &mut State, pets: &[PetRef]) -> Vec<Action> {
    let mut actions = Vec::new();
    if st.page != Page::Character || st.tab != CharTab::Eyes {
        st.eye_editor.clear_preview();
    }
    st.poll_dialog(ui.ctx(), shared, state, pets, &mut actions);
    st.poll_jobs(ui.ctx(), shared, pets, &mut actions);
    if st.dialog.is_some() {
        ui.disable();
    }
    egui::Panel::left("nav").exact_size(168.0).resizable(false).show(ui, |ui| {
        ui.add_space(10.0);
        ui.heading(RichText::new("Clickling").strong());
        ui.add_space(8.0);
        for (p, label) in [
            (Page::Desktop, "Desktop"),
            (Page::Character, "Character studio"),
            (Page::Reminders, "Reminders"),
            (Page::React, "Music · Typing"),
            (Page::Share, "Share"),
            (Page::About, "About"),
        ] {
            if ui.add_sized([150.0, 28.0], egui::Button::selectable(st.page == p, label)).clicked() {
                st.page = p;
            }
        }
        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
            ui.add_space(8.0);
            if ui.add_sized([150.0, 26.0], egui::Button::new("Quit Clickling")).clicked() {
                actions.push(Action::Quit);
            }
            if ui.add_sized([150.0, 26.0], egui::Button::new("Hide this window")).clicked() {
                actions.push(Action::HideSettings);
            }
        });
    });
    egui::CentralPanel::default().show(ui, |ui| {
        if let Some((m, ok, t)) = &st.msg {
            if crate::app::now() - t < 6.0 {
                ui.colored_label(if *ok { Color32::from_rgb(0x5c, 0xc2, 0x7a) } else { Color32::from_rgb(0xe0, 0x60, 0x60) }, m);
                ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
            }
        }
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| match st.page {
            Page::Desktop => desktop(ui, st, shared, state, pets, &mut actions),
            Page::Character => character(ui, st, shared, state, pets, &mut actions),
            Page::Reminders => reminders(ui, st, state, pets, &mut actions),
            Page::React => react(ui, state, pets, &mut actions),
            Page::Share => share(ui, st, shared, state, &mut actions),
            Page::About => about(ui, state, &mut actions),
        });
    });
    actions
}

fn desktop(ui: &mut Ui, st: &mut Studio, shared: &Arc<Shared>, state: &mut State, pets: &[PetRef], actions: &mut Vec<Action>) {
    ui.heading("Characters on the desktop");
    ui.add_space(4.0);
    let chars = shared.store.list();
    for pet in pets {
        let mut p = pet.lock().unwrap();
        let name = char_name(&p.ch);
        let mut changed = false;
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.strong(if name.is_empty() { p.cfg.char_id.clone() } else { name.clone() });
                ui.weak(&p.cfg.id);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Close").clicked() {
                        actions.push(Action::RemovePet(p.cfg.id.clone()));
                    }
                    let mut cid = p.cfg.char_id.clone();
                    egui::ComboBox::from_id_salt(("char", &p.cfg.id)).selected_text(chars.iter().find(|c| c.0 == cid).map(|c| c.1.clone()).unwrap_or(cid.clone())).show_ui(ui, |ui| {
                        for (id, nm) in &chars {
                            ui.selectable_value(&mut cid, id.clone(), nm);
                        }
                    });
                    if cid != p.cfg.char_id {
                        p.cfg.char_id = cid;
                        p.char_dir = shared.store.dir_of(&p.cfg.char_id);
                        p.reload(&shared.store);
                        changed = true;
                    }
                });
            });
            ui.horizontal(|ui| {
                ui.label("Size");
                let mut size = p.cfg.size;
                for s in [120.0, 160.0, 260.0, 400.0] {
                    if ui.selectable_label((size - s).abs() < 0.5, format!("{s}")).clicked() {
                        size = s;
                    }
                }
                ui.add(egui::DragValue::new(&mut size).range(60.0..=600.0).speed(5.0));
                if (size - p.cfg.size).abs() > 0.5 {
                    p.set_size(size);
                    changed = true;
                }
            });
            ui.horizontal_wrapped(|ui| {
                let c = &mut p.cfg;
                changed |= ui.checkbox(&mut c.flip, "Flip").changed();
                changed |= ui.checkbox(&mut c.lock, "Pin in place").changed();
                changed |= ui.checkbox(&mut c.always_on_top, "Always on top").changed();
                changed |= ui.checkbox(&mut c.click_through, "Clicks pass through empty areas").changed();
                changed |= ui.checkbox(&mut c.mute, "Mute").changed();
                changed |= ui.checkbox(&mut c.music, "Music").changed();
                let typing = ui.checkbox(&mut c.typing, "Typing");
                changed |= match crate::platform::typing_note() {
                    Some(note) => typing.on_hover_text(note),
                    None => typing,
                }
                .changed();
            });
            ui.horizontal(|ui| {
                if ui.button("Bring back on screen").clicked() {
                    p.cfg.x = None;
                    p.cfg.y = None;
                    p.reset_place();
                    changed = true;
                }
                if ui.button("Edit character").clicked() {
                    st.cur = p.cfg.char_id.clone();
                    st.page = Page::Character;
                }
            });
        });
        if changed {
            p.shape_dirty = true;
            p.flip_changed();
            actions.push(Action::Save);
        }
    }
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.label("Add another:");
        for (id, nm) in &chars {
            if ui.button(if nm.is_empty() { id } else { nm }).clicked() {
                actions.push(Action::AddPet(id.clone()));
            }
        }
    });
    ui.add_space(12.0);
    ui.separator();
    ui.heading("Behavior");
    let u = &mut state.prefs.ui;
    let mut ch = false;
    ui.horizontal(|ui| {
        ui.label("Right-click menu");
        ch |= ui.radio_value(&mut u.menu_style, "radial".into(), "Round").changed();
        ch |= ui.radio_value(&mut u.menu_style, "native".into(), "List").changed();
    });
    ui.horizontal(|ui| {
        ui.label("All characters");
        if ui.button("Pin all").clicked() {
            for p in pets {
                p.lock().unwrap().cfg.lock = true;
            }
            ch = true;
        }
        if ui.button("Unpin all").clicked() {
            for p in pets {
                p.lock().unwrap().cfg.lock = false;
            }
            ch = true;
        }
    });
    ch |= ui.checkbox(&mut u.lock_tap, "Double-click unpins a pinned character").changed();
    ch |= ui.checkbox(&mut u.ghost, "Ghost mode: clicks pass through every character").changed();
    ui.add_space(12.0);
    ui.separator();
    ui.heading("Take turns");
    let chars = shared.store.list();
    let r = &mut state.prefs.rotate;
    let mut rch = false;
    rch |= ui.checkbox(&mut r.on, "Characters take turns on the desktop").changed();
    if r.on {
        ui.horizontal(|ui| {
            ui.label("Show");
            for n in 1..=4u8 {
                rch |= ui.selectable_value(&mut r.count, n, n.to_string()).changed();
            }
            ui.label("at a time, switching");
            for (v, l) in [("start", "each start"), ("hour", "hourly"), ("6h", "every 6 h"), ("day", "daily")] {
                rch |= ui.selectable_value(&mut r.every, v.to_string(), l).changed();
            }
        });
        ui.label("Who takes part:");
        let name_of = |id: &str| chars.iter().find(|c| c.0 == id).map(|c| if c.1.is_empty() { c.0.clone() } else { c.1.clone() }).unwrap_or_else(|| id.to_string());
        for (id, _) in &chars {
            ui.horizontal(|ui| {
                let mut inp = r.pool.contains(id);
                if ui.checkbox(&mut inp, name_of(id)).changed() {
                    if inp {
                        r.pool.push(id.clone());
                    } else {
                        r.pool.retain(|x| x != id);
                        r.pairs.retain(|a, b| a != id && b != id);
                    }
                    rch = true;
                }
                if inp && r.pool.len() > 1 {
                    let cur = r.pairs.get(id).cloned().unwrap_or_default();
                    let label = if cur.is_empty() { "—".to_string() } else { name_of(&cur) };
                    ui.weak("always with");
                    egui::ComboBox::from_id_salt(("pair", id)).selected_text(label).show_ui(ui, |ui| {
                        if ui.selectable_label(cur.is_empty(), "—").clicked() {
                            r.pairs.remove(id);
                            rch = true;
                        }
                        for other in r.pool.clone() {
                            if &other != id && ui.selectable_label(cur == other, name_of(&other)).clicked() {
                                r.pairs.insert(id.clone(), other);
                                rch = true;
                            }
                        }
                    });
                }
            });
        }
        if ui.add_enabled(!r.pool.is_empty(), egui::Button::new("Switch now")).clicked() {
            actions.push(Action::RotateNow);
        }
    }
    if rch {
        // Any rotation change re-picks right away.
        actions.push(Action::Save);
        if state.prefs.rotate.on {
            actions.push(Action::RotateNow);
        }
    }
    let u = &mut state.prefs.ui;
    ui.add_space(12.0);
    ui.separator();
    ui.heading("Pictures and GIFs");
    let folder = if u.cap_dir.is_empty() { dirs_pictures() } else { PathBuf::from(&u.cap_dir) };
    ui.horizontal_wrapped(|ui| {
        ui.label("Save to");
        ui.add(egui::Label::new(egui::RichText::new(folder.display().to_string()).monospace()).truncate());
    });
    ui.horizontal(|ui| {
        if ui.button("Change…").clicked() {
            st.ask(Ask::Folder(folder.clone()), |_, _, state, _, d, actions| {
                state.prefs.ui.cap_dir = d.display().to_string();
                actions.push(Action::Save);
            });
        }
        if !u.cap_dir.is_empty() && ui.button("Default").clicked() {
            u.cap_dir.clear();
            ch = true;
        }
        if ui.button("Open").clicked() {
            let _ = std::fs::create_dir_all(&folder);
            open_path(&folder);
        }
    });
    ui.horizontal(|ui| {
        ui.label("GIF length");
        ch |= ui.radio_value(&mut u.gif_len, 3, "3 s").changed();
        ch |= ui.radio_value(&mut u.gif_len, 5, "5 s").changed();
        ui.add_space(12.0);
        ui.label("Background");
        ch |= ui.radio_value(&mut u.gif_bg, "dark".into(), "Dark").changed();
        ch |= ui.radio_value(&mut u.gif_bg, "clear".into(), "Transparent").changed();
    });
    ui.horizontal(|ui| {
        ch |= ui.checkbox(&mut u.gif_square, "Square GIF").changed();
        ch |= ui.checkbox(&mut u.gif_frames, "Also save every frame as PNG").changed();
    });
    ui.horizontal(|ui| {
        let busy = st.capture_busy() || pets.is_empty();
        if ui.add_enabled(!busy, egui::Button::new("Save picture of all")).clicked() {
            st.capture(pets, false, state);
        }
        if ui.add_enabled(!busy, egui::Button::new("Record GIF of all")).clicked() {
            st.capture(pets, true, state);
        }
        if st.capture_busy() {
            ui.spinner();
            ui.weak("Recording…");
        }
    });
    ui.weak("Tip: right-click a character and use the camera button to capture just that one.");
    if ch {
        actions.push(Action::Save);
    }
}

const SLOTS: [(&str, &str); 36] = [
    ("head1", "Head"),
    ("head2", "Head · pressed"),
    ("head3", "Head · blink"),
    ("head4", "Head · petted"),
    ("head5", "Head · lifted"),
    ("body", "Body"),
    ("body2", "Body · lifted"),
    ("back1", "Back hair"),
    ("back2", "Back hair · pressed"),
    ("side1", "Side hair"),
    ("side2", "Side hair · pressed"),
    ("ex1", "Extra 1"),
    ("ex1p", "Extra 1 · pressed"),
    ("ex2", "Extra 2"),
    ("ex2p", "Extra 2 · pressed"),
    ("ex3", "Extra 3"),
    ("ex3p", "Extra 3 · pressed"),
    ("ex4", "Extra 4"),
    ("ex4p", "Extra 4 · pressed"),
    ("partTop", "Doll 1"),
    ("partTopBlink", "Doll 1 · blink"),
    ("partTopSh", "Doll 1 · shadow"),
    ("partTop2", "Doll 2"),
    ("partTop2Blink", "Doll 2 · blink"),
    ("partTop2Sh", "Doll 2 · shadow"),
    ("partTop3", "Doll 3"),
    ("partTop3Blink", "Doll 3 · blink"),
    ("partTop3Sh", "Doll 3 · shadow"),
    ("petImg1", "Pat picture 1"),
    ("petImg2", "Pat picture 2"),
    ("petImg3", "Pat picture 3"),
    ("bbTL", "Corner · top left"),
    ("bbTR", "Corner · top right"),
    ("bbBL", "Corner · bottom left"),
    ("bbBR", "Corner · bottom right"),
    ("bbSkin", "Bubble skin"),
];

/// Picture groups on the Pictures tab: (title, open at first, SLOTS range, columns).
const SLOT_GROUPS: [(&str, bool, usize, usize, usize); 5] = [
    ("Character", true, 0, 7, 4),
    ("Hair and extras", true, 7, 19, 4),
    ("Head-top dolls", false, 19, 28, 3),
    ("Pat pictures", false, 28, 31, 3),
    ("Speech bubble corners and skin", false, 31, 36, 5),
];

fn character(ui: &mut Ui, st: &mut Studio, shared: &Arc<Shared>, state: &mut State, pets: &[PetRef], actions: &mut Vec<Action>) {
    let chars = shared.store.list();
    if st.cur.is_empty() || !chars.iter().any(|c| c.0 == st.cur) {
        st.cur = pets.first().map(|p| p.lock().unwrap().cfg.char_id.clone()).or_else(|| chars.first().map(|c| c.0.clone())).unwrap_or_default();
    }
    ui.horizontal(|ui| {
        ui.heading("Character studio");
        let mut cur = st.cur.clone();
        egui::ComboBox::from_id_salt("studio-char").selected_text(chars.iter().find(|c| c.0 == cur).map(|c| c.1.clone()).unwrap_or_default()).show_ui(ui, |ui| {
            for (id, nm) in &chars {
                ui.selectable_value(&mut cur, id.clone(), nm);
            }
        });
        if cur != st.cur {
            st.flush(shared);
            st.cur = cur;
        }
        if ui.button("New character").clicked() {
            if let Ok(id) = shared.store.create("New character") {
                st.cur = id;
            }
        }
        if ui.button("Open folder").clicked() {
            open_path(&shared.store.dir_of(&st.cur));
        }
    });
    if st.cur.is_empty() {
        return;
    }
    let id = st.cur.clone();
    let c = st.draft(shared, &id).clone();
    let edit_locked = c.get("editLocked") == Some(&Value::Bool(true));
    let protected = c.get("protected") == Some(&Value::Bool(true));
    if edit_locked {
        ui.colored_label(Color32::from_rgb(0xe0, 0xb0, 0x40), "This character is edit-locked by its creator: you can add lines only.");
    } else if protected {
        ui.weak("Received protected character: its pictures stay sealed on this PC.");
    }
    ui.horizontal(|ui| {
        ui.label("Name");
        let mut name = char_name(&c);
        if ui.add_enabled(!edit_locked, egui::TextEdit::singleline(&mut name).desired_width(220.0)).changed() {
            st.set(shared, pets, &id, "name", name.into());
        }
        ui.add_space(12.0);
        // startSize: 0 = none, else 60–600.
        let cur = c.get("startSize").and_then(Value::as_f64).unwrap_or(0.0);
        let mut on = cur > 0.0;
        let r = ui.add_enabled(!edit_locked, egui::Checkbox::new(&mut on, "Start size")).on_hover_text("Size of this character when it's first put on the desktop");
        if r.changed() {
            st.set(shared, pets, &id, "startSize", json!(if on { 200 } else { 0 }));
        }
        if on {
            let mut v = cur.max(60.0);
            if ui.add_enabled(!edit_locked, egui::Slider::new(&mut v, 60.0..=600.0).step_by(10.0)).changed() {
                st.set(shared, pets, &id, "startSize", num_json(v));
            }
        }
    });
    ui.horizontal_wrapped(|ui| {
        for (t, l) in [
            (CharTab::Images, "Pictures"),
            (CharTab::Eyes, "Eyes"),
            (CharTab::Parts, "Parts"),
            (CharTab::Motion, "Motion"),
            (CharTab::Pats, "Pats"),
            (CharTab::Sound, "Sound"),
            (CharTab::Bubble, "Bubble"),
            (CharTab::Lines, "Lines"),
            (CharTab::Credits, "Credits"),
        ] {
            if ui.selectable_label(st.tab == t, l).clicked() {
                st.tab = t;
            }
        }
    });
    ui.separator();
    match st.tab {
        CharTab::Eyes => eyes::tab(ui, st, shared, state, pets, &id, &c, edit_locked, actions),
        CharTab::Images => images_tab(ui, st, shared, pets, &id, &c, edit_locked, actions),
        CharTab::Parts => parts_tab(ui, st, shared, pets, &id, &c, edit_locked, actions),
        CharTab::Motion => sections::motion_tab(ui, st, shared, pets, &id, &c, edit_locked),
        CharTab::Pats => sections::pats_tab(ui, st, shared, pets, &id, &c, edit_locked),
        CharTab::Sound => sound_tab(ui, st, shared, pets, &id, &c, edit_locked),
        CharTab::Bubble => sections::bubble_tab(ui, st, shared, pets, &id, &c, edit_locked, actions),
        CharTab::Lines => lines_tab(ui, st, shared, pets, &id, &c),
        CharTab::Credits => sections::credits_tab(ui, st, shared, pets, &id, &c, edit_locked),
    }
    // Settings baked in when the pictures are prepared: reload once the
    // slider is let go, not on every step.
    if st.reload_after.is_some() && !ui.input(|i| i.pointer.any_down()) {
        let rid = st.reload_after.take().unwrap();
        st.flush(shared);
        actions.push(Action::ReloadChar(rid));
    }
}

#[allow(clippy::too_many_arguments)]
fn images_tab(ui: &mut Ui, st: &mut Studio, shared: &Arc<Shared>, pets: &[PetRef], id: &str, c: &Obj, locked: bool, actions: &mut Vec<Action>) {
    ui.horizontal_wrapped(|ui| {
        ui.label("Pictures are PNG, GIF, WebP, JPEG, or Krita (.kra) and OpenRaster (.ora) files. Draw every picture on the same square canvas so they line up.");
        if ui.add_enabled(!locked && st.layers.is_none(), egui::Button::new("Import layers…")).on_hover_text("Fill several pictures from the layers of one Krita or OpenRaster file").clicked() {
            let id = id.to_string();
            st.ask(Ask::Open(&[("Layered pictures", &["kra", "ora"])]), move |st, _shared, _state, _pets, p, _actions| {
                let file = p.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
                st.spawn(format!("Reading {file}…"), move || -> Apply {
                    let res = std::fs::read(&p).map_err(|e| e.to_string()).and_then(|b| crate::layered::open(&b));
                    Box::new(move |st: &mut Studio, _: &Arc<Shared>, _: &[PetRef], _: &mut Vec<Action>| match res {
                        Ok(doc) => st.layers = Some(LayerImport::new(id, file, doc)),
                        Err(e) => st.flash(format!("Couldn't read {file}: {e}"), false),
                    })
                });
            });
        }
    });
    for j in &st.jobs {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(&j.what);
        });
    }
    if st.layers.as_ref().is_some_and(|l| l.id == id) {
        layer_import_ui(ui, st);
    }
    for (title, open, from, to, cols) in SLOT_GROUPS {
        egui::CollapsingHeader::new(title).default_open(open).show(ui, |ui| {
            if from == 31 {
                ui.weak("Corner pictures sit on the bubble's corners; the skin is stretched around the bubble (nine-slice). Their placement is set on the Bubble tab.");
            } else if from == 19 {
                ui.weak("A doll's shadow picture is used when its shadow shape is Picture (Parts tab).");
            }
            egui::Grid::new(("slots", from)).num_columns(cols).spacing([12.0, 10.0]).show(ui, |ui| {
                for (i, (slot, label)) in SLOTS[from..to].iter().enumerate() {
                    slot_cell(ui, st, shared, id, c, slot, label, locked);
                    if i % cols == cols - 1 {
                        ui.end_row();
                    }
                }
            });
            if from == 0 {
                frames::editor(ui, st, shared, pets, id, c, locked, actions);
            }
        });
    }
    ui.add_space(8.0);
    egui::CollapsingHeader::new("Shadows").default_open(true).show(ui, |ui| form(ui, st, shared, pets, id, c, SHADOWS, locked));
    egui::CollapsingHeader::new("Outline").default_open(true).show(ui, |ui| form(ui, st, shared, pets, id, c, OUTLINE, locked));
    let has_clips = c.get(clickling_core::transitions::KEY).and_then(Value::as_object).is_some_and(|o| !o.is_empty());
    egui::CollapsingHeader::new("Animated clips").default_open(has_clips).show(ui, |ui| transitions_tab(ui, st, shared, pets, id, c, locked, actions));
}

/// One picture slot: its thumbnail with Load and Clear.
#[allow(clippy::too_many_arguments)]
fn slot_cell(ui: &mut Ui, st: &mut Studio, shared: &Arc<Shared>, id: &str, c: &Obj, slot: &str, label: &str, locked: bool) {
    ui.vertical(|ui| {
        ui.set_width(150.0);
        ui.label(label);
        let t = st.thumb(ui.ctx(), shared, id, c, slot);
        let (r, _) = ui.allocate_exact_size(egui::vec2(96.0, 96.0), egui::Sense::hover());
        ui.painter().rect_filled(r, 6.0, ui.visuals().extreme_bg_color);
        if let Some(t) = t {
            let s = t.resolution_vec2();
            let k = (96.0 / s.x.max(s.y)).min(1.0);
            ui.painter().image(t.id(), egui::Rect::from_center_size(r.center(), s * k), egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
        }
        ui.horizontal(|ui| {
            if ui.add_enabled(!locked, egui::Button::new("Load…").small()).clicked() {
                let (id, slot) = (id.to_string(), slot.to_string());
                st.ask(Ask::Open(&[("Pictures", &["png", "gif", "webp", "jpg", "jpeg", "kra", "ora"])]), move |st, shared, _state, _pets, p, actions| {
                    if let Ok(b) = std::fs::read(&p) {
                        if crate::layered::sniff(&b).is_some() {
                            let file = p.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
                            st.spawn(format!("Reading {file}…"), move || -> Apply {
                                let res = crate::layered::picture(&b);
                                Box::new(move |st: &mut Studio, shared: &Arc<Shared>, _: &[PetRef], actions: &mut Vec<Action>| match res {
                                    Ok(png) => {
                                        st.flush(shared);
                                        match shared.store.put_slot_image(&id, &slot, &png, false) {
                                            Ok(_) => {
                                                st.draft = None;
                                                actions.push(Action::ReloadChar(id.clone()));
                                            }
                                            Err(e) => st.flash(format!("Couldn't save the picture: {e}"), false),
                                        }
                                    }
                                    Err(e) => st.flash(format!("Couldn't read {file}: {e}"), false),
                                })
                            });
                            return;
                        }
                    }
                    let (id, slot) = (id.as_str(), slot.as_str());
                    match std::fs::read(&p) {
                        Ok(b) if b.len() <= clickling_core::store::MAX_IMG && clickling_core::store::sniff_mime(&b).starts_with("image/") => {
                            // Dolls, pat pictures and bubble pictures must be PNG or GIF.
                            let mime = clickling_core::store::sniff_mime(&b);
                            let b = if model::png_only_slot(slot) && mime != "image/png" && mime != "image/gif" {
                                match to_png(&b) {
                                    Some(png) => png,
                                    None => {
                                        st.flash("Couldn't convert that picture to PNG.", false);
                                        return;
                                    }
                                }
                            } else {
                                b
                            };
                            st.flush(shared);
                            match shared.store.put_slot_image(id, slot, &b, false) {
                                Ok(_) => {
                                    st.draft = None;
                                    actions.push(Action::ReloadChar(id.to_string()));
                                }
                                Err(e) => st.flash(format!("Couldn't save the picture: {e}"), false),
                            }
                        }
                        Ok(_) => st.flash("That file isn't a supported picture (or is over 8 MB).", false),
                        Err(e) => st.flash(format!("Couldn't read the file: {e}"), false),
                    }
                });
            }
            let has = c.get(slot).and_then(Value::as_str).is_some_and(|s| !s.is_empty());
            if ui.add_enabled(!locked && has, egui::Button::new("Clear").small()).clicked() {
                st.flush(shared);
                if shared.store.clear_slot(id, slot).is_ok() {
                    st.draft = None;
                    st.reload_after = Some(id.to_string());
                }
            }
        });
        frames::button(ui, st, c, slot);
    });
}

/// A JPEG or WebP picture as PNG (the first frame of an animation).
fn to_png(b: &[u8]) -> Option<Vec<u8>> {
    let im = image::load_from_memory(b).ok()?;
    let mut out = std::io::Cursor::new(Vec::new());
    im.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}


#[allow(clippy::too_many_arguments)]
fn parts_tab(ui: &mut Ui, st: &mut Studio, shared: &Arc<Shared>, pets: &[PetRef], id: &str, c: &Obj, locked: bool, _actions: &mut Vec<Action>) {
    let rig = c.get("rig").and_then(Value::as_array).cloned().unwrap_or_default();
    ui.label(format!("{} rig part(s): ears, tails, hair strands, wings and props move with springs.", rig.len()));
    for p in &rig {
        let pid = p["id"].as_str().unwrap_or("");
        let kind = p["kind"].as_str().unwrap_or("");
        let name = p["s"]["name"].as_str().filter(|s| !s.is_empty()).unwrap_or(kind);
        ui.horizontal(|ui| {
            let mut on = p["on"] != Value::Bool(false);
            if ui.add_enabled(!locked, egui::Checkbox::new(&mut on, format!("{name} ({pid})"))).changed() {
                let rig2: Vec<Value> = rig
                    .iter()
                    .map(|q| {
                        let mut q = q.clone();
                        if q["id"] == p["id"] {
                            q["on"] = on.into();
                        }
                        q
                    })
                    .collect();
                st.set(shared, pets, id, "rig", Value::Array(rig2));
                for pp in pets {
                    let mut pp = pp.lock().unwrap();
                    if pp.cfg.char_id == id {
                        let ch = pp.ch.clone();
                        pp.rig_settings(&ch);
                    }
                }
            }
            if p["prot"] == Value::Bool(true) {
                ui.weak("(sealed)");
            }
        });
    }
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        if ui.add_enabled(!locked, egui::Button::new("Add parts from .cvpart…")).clicked() {
            let id = id.to_string();
            st.ask(Ask::Open(&[("Clicker parts", &["cvpart"])]), move |st, shared, _state, pets, path, actions| {
                let id = id.as_str();
                let _ = (&pets, &actions);

                st.flush(shared);
                match bundle::import_part_file(&shared.store, &path, id) {
                    Ok(a) => {
                        st.draft = None;
                        st.flash(format!("Added {} part(s).", a.applied.len()), true);
                        actions.push(Action::ReloadChar(id.to_string()));
                    }
                    Err(e) => st.flash(e.to_string(), false),
                }
            });
        }
        if ui.add_enabled(!rig.is_empty() || c.get("partTop").and_then(Value::as_str).is_some_and(|s| !s.is_empty()), egui::Button::new("Save parts as .cvpart…")).clicked() {
            st.flush(shared);
            let id = id.to_string();
            st.ask(Ask::Save(&[("Clicker parts", &["cvpart"])], format!("{}.cvpart", sanitize(&char_name(c)))), move |st, shared, _state, pets, path, actions| {
                let id = id.as_str();
                let _ = (&pets, &actions);
                match bundle::build_parts(&shared.store, id, None).and_then(|v| bundle::write_parts(&path, &v, false, &shared.store).map_err(Into::into)) {
                    Ok(()) => st.flash("Parts saved.", true),
                    Err(e) => st.flash(e.to_string(), false),
                }
            });
        }
    });
    ui.add_space(8.0);
    sections::parts_sections(ui, st, shared, pets, id, c, locked);
}

fn sound_tab(ui: &mut Ui, st: &mut Studio, shared: &Arc<Shared>, pets: &[PetRef], id: &str, c: &Obj, locked: bool) {
    form(ui, st, shared, pets, id, c, SOUND, locked);
    ui.horizontal(|ui| {
        if ui.button("▶ Try").clicked() {
            let ty = c.get("soundType").and_then(Value::as_str).unwrap_or("click");
            let vol = c.get("volume").and_then(Value::as_f64).unwrap_or(0.45) as f32;
            let pitch = crate::audio::random_pitch(c.get("soundPitch").and_then(Value::as_f64).unwrap_or(0.0));
            let mut a = shared.audio.lock().unwrap();
            if ty == "custom" {
                if let Some(f) = c.get("soundFile").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                    a.file(&shared.store.dir_of(id).join(f), vol, pitch);
                }
            } else {
                a.click(ty, false, vol, pitch);
            }
        }
        if ui.add_enabled(!locked, egui::Button::new("Use a sound file…")).clicked() {
            let id = id.to_string();
            st.ask(Ask::Open(&[("Sound", &["mp3", "wav", "ogg", "m4a"])]), move |st, shared, _state, pets, p, actions| {
                let id = id.as_str();
                let _ = &actions;

                if let Ok(b) = std::fs::read(&p) {
                    if b.len() <= clickling_core::store::MAX_SOUND {
                        let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("mp3").to_ascii_lowercase();
                        let name = format!("sound.{ext}");
                        if std::fs::write(shared.store.dir_of(id).join(&name), &b).is_ok() {
                            st.set(shared, pets, id, "soundFile", name.into());
                            st.set(shared, pets, id, "soundType", "custom".into());
                        }
                    } else {
                        st.flash("Sound files can be up to 2 MB.", false);
                    }
                }
            });
        }
    });
    if c.get("soundType").and_then(Value::as_str) == Some("custom") {
        sections::extra_sounds(ui, st, shared, pets, id, c, locked);
    }
    ui.add_space(8.0);
    ui.strong("Voice lines");
    form(ui, st, shared, pets, id, c, VOICE, locked);
}

use crate::bubble;

const LINE_TABS: [(&str, &str); 11] = [
    ("lines", "When clicked"),
    ("idleLines", "Talking to self"),
    ("patLines", "When petted"),
    ("sp_alarm_before", "Alarm"),
    ("sp_alarm_after", "Alarm · after click"),
    ("sp_pill_before", "Medicine"),
    ("sp_pill_after", "Medicine · taken"),
    ("sp_water_before", "Water"),
    ("sp_water_after", "Water · after"),
    ("sp_todo_before", "To-do"),
    ("sp_todo_after", "To-do · done"),
];

fn lines_tab(ui: &mut Ui, st: &mut Studio, shared: &Arc<Shared>, pets: &[PetRef], id: &str, c: &Obj) {
    if st.line_key.is_empty() {
        st.line_key = "lines".into();
    }
    ui.horizontal_wrapped(|ui| {
        for (k, l) in LINE_TABS {
            let n = c.get(k).and_then(Value::as_array).map(Vec::len).unwrap_or(0);
            if ui.selectable_label(st.line_key == k, format!("{l} ({n})")).clicked() {
                st.line_key = k.into();
            }
        }
    });
    ui.weak("Use // inside a line to show it in parts. {memo} is replaced by the reminder memo.");
    let key = st.line_key.clone();
    let mut list: Vec<String> = c.get(&key).and_then(Value::as_array).map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default();
    let base: Vec<String> = c.get("editBase").and_then(|b| b.get(&key)).and_then(Value::as_array).map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default();
    let edit_locked = c.get("editLocked") == Some(&Value::Bool(true));
    // Per-line metadata lives in parallel arrays keyed like the lines.
    let mut styles: Vec<Value> = c.get("lineStyles").and_then(|o| o.get(&key)).and_then(Value::as_array).cloned().unwrap_or_default();
    let mut sounds: Vec<Value> = c.get("lineSounds").and_then(|o| o.get(&key)).and_then(Value::as_array).cloned().unwrap_or_default();
    styles.resize(list.len(), Value::String(String::new()));
    sounds.resize(list.len(), Value::Null);
    let has_sound = ["lines", "idleLines", "patLines"].contains(&key.as_str());
    let mut style_opts: Vec<(String, String)> = vec![(String::new(), "Default style".into()), ("p_shout".into(), "Shout".into()), ("p_think".into(), "Thought".into()), ("p_recall".into(), "Memory".into())];
    for u in c.get("bubbleStyles").and_then(Value::as_array).into_iter().flatten() {
        if let (Some(i), Some(n)) = (u["id"].as_str(), u["name"].as_str()) {
            style_opts.push((i.to_string(), if n.is_empty() { i.to_string() } else { n.to_string() }));
        }
    }
    {
        let def = c.get("lineStyleDef").and_then(|o| o.get(&key)).and_then(Value::as_str).unwrap_or("").to_string();
        let mut pick = def.clone();
        ui.horizontal(|ui| {
            ui.label("Style for this list");
            let label = style_opts.iter().find(|o| o.0 == pick).map(|o| o.1.clone()).unwrap_or_else(|| "Default style".into());
            egui::ComboBox::from_id_salt(("lsdef", &key)).selected_text(label).show_ui(ui, |ui| {
                for (sid, name) in &style_opts {
                    ui.selectable_value(&mut pick, sid.clone(), name);
                }
            });
        });
        if pick != def {
            let mut m = c.get("lineStyleDef").and_then(Value::as_object).cloned().unwrap_or_default();
            if pick.is_empty() {
                m.shift_remove(&key);
            } else {
                m.insert(key.clone(), pick.into());
            }
            st.set(shared, pets, id, "lineStyleDef", Value::Object(m));
        }
    }
    let mut changed = false;
    let mut meta_changed = false;
    let mut remove = None;
    let mut pick_sound = None;
    let mut play = None;
    for (i, l) in list.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            let fixed = edit_locked && base.contains(l);
            if ui.add_enabled(!fixed, egui::TextEdit::singleline(l).desired_width(360.0)).changed() {
                changed = true;
            }
            let cur = styles[i].as_str().unwrap_or("").to_string();
            let label = if cur.is_empty() { "List style".to_string() } else { style_opts.iter().find(|o| o.0 == cur).map(|o| o.1.clone()).unwrap_or_else(|| "List style".into()) };
            egui::ComboBox::from_id_salt(("lstyle", &key, i)).width(110.0).selected_text(label).show_ui(ui, |ui| {
                for (sid, name) in &style_opts {
                    let name = if sid.is_empty() { "List style" } else { name.as_str() };
                    if ui.selectable_label(&cur == sid, name).clicked() {
                        styles[i] = Value::String(sid.clone());
                        meta_changed = true;
                    }
                }
            });
            if has_sound {
                if let Some(f) = sounds[i].get("f").and_then(Value::as_str) {
                    if ui.small_button("▶").on_hover_text(f).clicked() {
                        play = Some(sounds[i].clone());
                    }
                    if ui.small_button("No voice").clicked() {
                        sounds[i] = Value::Null;
                        meta_changed = true;
                    }
                } else if ui.small_button("Voice…").on_hover_text("Play a sound with this line").clicked() {
                    pick_sound = Some(i);
                }
            }
            if ui.add_enabled(!fixed, egui::Button::new("×").small()).on_hover_text("Remove line").clicked() {
                remove = Some(i);
            }
        });
    }
    if let Some(i) = remove {
        list.remove(i);
        styles.remove(i);
        sounds.remove(i);
        changed = true;
        meta_changed = true;
    }
    ui.horizontal(|ui| {
        let r = ui.add(egui::TextEdit::singleline(&mut st.new_line).hint_text("New line…").desired_width(360.0));
        if (ui.button("Add").clicked() || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))) && !st.new_line.trim().is_empty() {
            list.push(st.new_line.trim().to_string());
            styles.push(Value::String(String::new()));
            sounds.push(Value::Null);
            st.new_line.clear();
            changed = true;
            meta_changed = true;
        }
    });
    if let Some(snd) = play {
        let f = snd["f"].as_str().unwrap_or("");
        let gain = (snd["v"].as_f64().unwrap_or(1.0) * c.get("lineSoundVol").and_then(Value::as_f64).unwrap_or(1.0)).clamp(0.0, 4.0) as f32;
        let path = shared.store.dir_of(id).join(f);
        shared.audio.lock().unwrap().line(&path, snd["a"].as_f64().unwrap_or(0.0), snd["b"].as_f64().unwrap_or(0.0), gain);
    }
    if changed || meta_changed {
        // Blank lines are dropped together with their metadata.
        let keep: Vec<bool> = list.iter().map(|s| !s.trim().is_empty()).collect();
        let pick = |v: &[Value]| Value::Array(v.iter().zip(&keep).filter(|(_, k)| **k).map(|(x, _)| x.clone()).collect());
        let lines = Value::Array(list.iter().filter(|s| !s.trim().is_empty()).cloned().map(Value::String).collect());
        let mut ls = c.get("lineStyles").and_then(Value::as_object).cloned().unwrap_or_default();
        ls.insert(key.clone(), pick(&styles));
        st.set(shared, pets, id, &key, lines);
        st.set(shared, pets, id, "lineStyles", Value::Object(ls));
        if has_sound {
            let mut lsn = c.get("lineSounds").and_then(Value::as_object).cloned().unwrap_or_default();
            lsn.insert(key.clone(), pick(&sounds));
            st.set(shared, pets, id, "lineSounds", Value::Object(lsn));
        }
    }
    if let Some(i) = pick_sound {
        let (id, key) = (id.to_string(), key.clone());
        st.ask(Ask::Open(&[("Sound", &["mp3", "wav", "ogg", "m4a"])]), move |st, shared, _state, pets, p, _actions| {
            let Ok(b) = std::fs::read(&p) else { return };
            if b.len() > clickling_core::store::MAX_SOUND {
                st.flash("Voice files can be up to 2 MB.", false);
                return;
            }
            let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("mp3").to_ascii_lowercase();
            if !["mp3", "wav", "ogg", "m4a"].contains(&ext.as_str()) {
                return;
            }
            let tag: String = (0..10).map(|_| (b'a' + rand::random_range(0..26u8)) as char).collect();
            let name = format!("lsnd_{tag}.{ext}");
            if std::fs::write(shared.store.dir_of(&id).join(&name), &b).is_err() {
                return;
            }
            let c = st.draft(shared, &id).clone();
            let mut lsn = c.get("lineSounds").and_then(Value::as_object).cloned().unwrap_or_default();
            let n = c.get(&key).and_then(Value::as_array).map(Vec::len).unwrap_or(0);
            let mut arr = lsn.get(&key).and_then(Value::as_array).cloned().unwrap_or_default();
            arr.resize(n.max(i + 1), Value::Null);
            arr[i] = serde_json::json!({"f": name, "a": 0, "b": 0, "v": 1});
            lsn.insert(key.clone(), Value::Array(arr));
            st.set(shared, pets, &id, "lineSounds", Value::Object(lsn));
        });
    }
    ui.add_space(8.0);
    form(ui, st, shared, pets, id, c, LINE_OPTS, false);
}

// ---------------------------------------------------------------------------
// generic fields
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
enum F {
    Num(f64, f64, f64),
    /// A number on a logarithmic slider (0 allowed).
    Log(f64, f64),
    Bool,
    Pick(&'static [(&'static str, &'static str)]),
    /// Any of these, at least one (a list of values).
    Many(&'static [(&'static str, &'static str)]),
    /// Any of these, none allowed (a list of values).
    AnyOf(&'static [(&'static str, &'static str)]),
    Color,
    /// One line of text, at most this many characters.
    Text(usize),
}

type Field = (&'static str, &'static str, F);

/// Width of a form's label column, so stacked forms line up.
const LABEL_W: f32 = 230.0;

/// Where a form's keys live.
#[derive(Clone, Copy)]
enum At<'a> {
    /// Top-level keys of character.json.
    Top,
    /// Top-level keys with this prefix (the head-top dolls: `partTop2Size`).
    Prefix(&'a str),
    /// Members of the object under this key (`beatMotion.amp`).
    In(&'a str),
}

/// Keys whose change only shows after the character's pictures are
/// prepared again (the pet reloads once the mouse button is up).
const RELOAD_KEYS: [&str; 4] = ["petCut", "rigCommon", "partOrder", "fontFile"];

/// Hover help for fields whose label can't say it all.
fn tip(k: &str) -> Option<&'static str> {
    Some(match k {
        "petCut" => "Where the head ends for head-only pats, in % of the picture from the top. 0 finds it from the body picture.",
        "petSizeMode" => "Random sizes vary each particle a little around the size.",
        "petLineFollow" => "Draw the edge in each particle's own color.",
        "dragBodyS" => "Body size while held, in %.",
        "dragBodyY" => "Moves the body up (negative) or down while held.",
        "liftShadowY" => "Moves the floor shadow up (negative) or down while held.",
        "headBackSh" => "With the head behind the body, still let the head cast its shadow on the body.",
        "Soft" => "How much the doll squashes and stretches as it lands.",
        "Squish" => "How far the doll squishes when pressed.",
        "When" => "Hop when the mouse button goes down, or when it comes back up.",
        "ShFloat" => "Shrink and fade the shadow while the doll is in the air.",
        "ShShape" => "Picture uses the doll's shadow picture (Pictures → Head-top dolls).",
        "dur" => "Length of one move in ms. 0 follows the beat.",
        "blinkEvery" => "Blink on every Nth beat or key. 0 never.",
        "fast" => "What to do when keys come faster than the gap.",
        "alt" => "Tilt left and right on alternate beats.",
        "lineSoundVol" => "Volume of the voice files attached to lines.",
        "olAlpha" => "Outline opacity.",
        "mesh" => "Mesh detail for bending parts. Higher is smoother and costs more.",
        "joint" => "How smoothly a part bends between its segments.",
        "tex" => "Softens the part's picture edges.",
        _ => return None,
    })
}

const PRESS: &[Field] = &[
    ("depth", "Press depth", F::Num(0.0, 40.0, 1.0)),
    ("hold", "Press hold (ms)", F::Num(30.0, 600.0, 10.0)),
    ("squash", "Squash", F::Num(0.0, 20.0, 1.0)),
    ("shiverBody", "Shiver (body)", F::Num(0.0, 6.0, 0.5)),
    ("shiverHead", "Shiver (head)", F::Num(0.0, 6.0, 0.5)),
    ("headBack", "Head behind body", F::Bool),
    ("headBackSh", "Head shadow on body", F::Bool),
];

const BREATH: &[Field] = &[
    ("breathe", "Breathing", F::Bool),
    ("breathMs", "Breath length (ms)", F::Num(1200.0, 8000.0, 100.0)),
    ("breathAmp", "Breath depth", F::Num(0.0, 40.0, 1.0)),
    ("blinkMs", "Blink every (ms, 0 = never)", F::Num(0.0, 60000.0, 100.0)),
];

const PICKUP: &[Field] = &[
    ("dragOn", "Swing when dragged", F::Bool),
    ("dragSwing", "Swing amount %", F::Num(0.0, 200.0, 5.0)),
    ("dragBodyS", "Body size while held %", F::Num(50.0, 200.0, 1.0)),
    ("dragBodyY", "Body offset while held", F::Num(-120.0, 120.0, 1.0)),
    ("dropSquish", "Landing squish %", F::Num(0.0, 200.0, 5.0)),
    ("dropWobble", "Landing wobble %", F::Num(0.0, 200.0, 5.0)),
    ("liftShadow", "Shadow while lifted", F::Bool),
    ("liftShadowY", "Lifted shadow offset", F::Num(-120.0, 120.0, 1.0)),
];

const REACT_STYLE: &[Field] = &[("style", "Move", F::Pick(&[("nod", "Nod"), ("bob", "Bob"), ("press", "Press"), ("custom", "Custom")]))];
const REACT_AMP: &[Field] = &[("amp", "Strength", F::Num(0.2, 3.0, 0.1))];
const REACT_CUSTOM: &[Field] = &[
    ("dy", "Up / down", F::Num(-16.0, 16.0, 0.2)),
    ("rot", "Tilt", F::Num(0.0, 15.0, 0.2)),
    ("alt", "Alternate sides", F::Bool),
];
const REACT_TIME: &[Field] = &[
    ("dur", "Move length (ms, 0 = auto)", F::Num(0.0, 800.0, 10.0)),
    ("blinkEvery", "Blink every Nth (0 = never)", F::Num(0.0, 10.0, 1.0)),
];
const REACT_FAST: &[Field] = &[("fast", "Fast typing", F::Pick(&[("cap", "Skip extra keys"), ("loop", "Loop while typing"), ("all", "React to every key")]))];
const REACT_GAP: &[Field] = &[("gap", "Minimum gap (ms)", F::Num(60.0, 800.0, 10.0))];

const PATS: &[Field] = &[
    ("petOn", "Head pats", F::Bool),
    ("petArea", "Pat area", F::Pick(&[("all", "Whole character"), ("head", "Head only")])),
];
const PAT_CUT: &[Field] = &[("petCut", "Head ends at (%)", F::Num(0.0, 100.0, 1.0))];
const PAT_HEAD: &[Field] = &[
    ("petSway", "Head follows hand", F::Num(0.0, 10.0, 0.5)),
    ("petTilt", "Head tilt", F::Num(0.0, 10.0, 0.5)),
];
const PARTICLES: &[Field] = &[
    (
        "petKinds",
        "Particle kinds",
        F::Many(&[
            ("heart", "Hearts"),
            ("note", "Notes"),
            ("sparkle", "Sparkles"),
            ("anger", "Anger"),
            ("sweat", "Sweat"),
            ("sleepy", "Sleepy"),
            ("img1", "Picture 1"),
            ("img2", "Picture 2"),
            ("img3", "Picture 3"),
        ]),
    ),
    ("petAmount", "Particles per pat", F::Num(1.0, 10.0, 1.0)),
    ("petSpeed", "Particle time (ms)", F::Num(400.0, 2400.0, 50.0)),
    ("petSizeMode", "Size", F::Pick(&[("random", "Varied"), ("fixed", "Fixed")])),
    ("petSize", "Particle size", F::Num(12.0, 60.0, 1.0)),
];
const PAT_COLOR_MODE: &[Field] = &[("petColorMode", "Colors", F::Pick(&[("one", "One color"), ("each", "Per kind"), ("candy", "Candy"), ("rainbow", "Rainbow")]))];
const PAT_FILL: &[Field] = &[("petFill", "Particle color", F::Color)];
const PAT_EDGE: &[Field] = &[("petEdge", "Edge", F::Pick(&[("glow", "Glow"), ("line", "Line"), ("none", "None")]))];
const PAT_GLOW: &[Field] = &[("petGlowSize", "Glow size", F::Num(1.0, 12.0, 0.5))];
const PAT_LINE: &[Field] = &[("petLineW", "Edge width", F::Num(1.0, 6.0, 0.5))];
const PAT_FOLLOW: &[Field] = &[("petLineFollow", "Edge matches particle", F::Bool)];
const PAT_LINE_COLOR: &[Field] = &[("petLine", "Edge color", F::Color)];

const SHADOWS: &[Field] = &[
    ("neckOn", "Neck shadow", F::Bool),
    ("neckDepth", "Neck shadow depth", F::Num(0.0, 24.0, 1.0)),
    ("neckAlpha", "Neck shadow strength", F::Num(0.0, 1.0, 0.02)),
    ("neckColor", "Neck shadow color", F::Color),
    ("floorOn", "Floor shadow", F::Bool),
    ("floorDepth", "Floor shadow depth", F::Num(0.0, 24.0, 1.0)),
    ("floorAlpha", "Floor shadow strength", F::Num(0.0, 1.0, 0.02)),
    ("floorColor", "Floor shadow color", F::Color),
];

const OUTLINE: &[Field] = &[
    ("olMode", "Outline", F::Pick(&[("none", "None"), ("line", "Line"), ("glow", "Glow")])),
    ("olWidth", "Outline width", F::Num(1.0, 12.0, 0.5)),
    ("olColor", "Outline color", F::Color),
    ("olAlpha", "Outline opacity", F::Num(0.1, 1.0, 0.05)),
];

const DOLL_MAIN: &[Field] = &[
    ("On", "Show this doll", F::Bool),
    ("Name", "Name", F::Text(40)),
    ("Size", "Size %", F::Num(30.0, 200.0, 5.0)),
    ("X", "X", F::Num(-200.0, 200.0, 1.0)),
    ("Y", "Y", F::Num(-150.0, 150.0, 1.0)),
];
const DOLL_HOP: &[Field] = &[
    ("Hop", "Hop height", F::Num(0.0, 60.0, 1.0)),
    ("Soft", "Softness", F::Num(0.0, 60.0, 1.0)),
    ("Squish", "Squish", F::Num(0.0, 50.0, 1.0)),
    ("Every", "Hops by itself every (ms, 0 = never)", F::Num(0.0, 10000.0, 100.0)),
    ("Press", "Hops on clicks", F::Bool),
    ("When", "Hops on", F::Pick(&[("down", "Press"), ("up", "Release")])),
    ("Beat", "Dances to music", F::Bool),
    ("Type", "Hops when typing", F::Bool),
];
const DOLL_SHADOW: &[Field] = &[
    ("ShOn", "Shadow", F::Bool),
    ("ShShape", "Shape", F::Pick(&[("oval", "Oval"), ("dot", "Dot"), ("soft", "Soft"), ("png", "Picture")])),
    ("ShColor", "Color", F::Color),
    ("ShAlpha", "Strength", F::Num(0.0, 1.0, 0.02)),
    ("ShSize", "Size %", F::Num(20.0, 200.0, 5.0)),
    ("ShBlur", "Blur", F::Num(0.0, 20.0, 0.5)),
    ("ShY", "Offset", F::Num(-60.0, 60.0, 1.0)),
    ("ShFloat", "Fade while hopping", F::Bool),
];

const RIG_COMMON: &[Field] = &[
    ("mesh", "Mesh detail", F::Num(6.0, 24.0, 1.0)),
    ("joint", "Joint smoothing", F::Num(0.0, 100.0, 1.0)),
    ("tex", "Edge softness", F::Num(0.0, 2.0, 0.05)),
];

const SOUND: &[Field] = &[
    ("sound", "Click sound", F::Bool),
    (
        "soundType",
        "Sound",
        F::Pick(&[("click", "Click"), ("tock", "Tock"), ("pop", "Pop"), ("beep", "Beep"), ("wood", "Wood"), ("type", "Typewriter"), ("bell", "Bell"), ("blip", "Blip"), ("soft", "Soft"), ("custom", "Custom file")]),
    ),
    ("soundPitch", "Pitch variation (±%)", F::Num(0.0, 30.0, 1.0)),
    ("volume", "Volume", F::Num(0.0, 1.0, 0.01)),
    ("soundIdle", "Sound with idle lines", F::Bool),
];

const VOICE: &[Field] = &[
    ("lineSoundOn", "Voice lines", F::Bool),
    ("lineSoundVol", "Voice volume", F::Num(0.0, 2.0, 0.05)),
];

const BUBBLE_TOP: &[Field] = &[
    ("bubble", "Speech bubbles", F::Bool),
    ("bubbleMs", "Minimum time shown (ms)", F::Num(300.0, 6000.0, 100.0)),
    ("bubbleX", "Bubble X offset", F::Num(-80.0, 80.0, 1.0)),
    ("bubbleY", "Bubble Y offset", F::Num(-60.0, 60.0, 1.0)),
    ("bubbleBehind", "Bubble behind character", F::Bool),
];

const LINE_OPTS: &[Field] = &[
    ("inOrder", "Say lines in order", F::Bool),
    ("noRepeat", "Avoid repeats", F::Bool),
    ("idleMs", "Talk to self every (ms, 0 = never)", F::Log(0.0, 86_400_000.0)),
    ("patLineGap", "Seconds between pat lines", F::Num(3.0, 60.0, 1.0)),
];

const TERMS: &[(&str, &str)] = &[("", "Not stated"), ("yes", "Yes"), ("no", "No")];

const CREDITS: &[Field] = &[
    ("name", "Made by", F::Text(40)),
    ("link", "Link", F::Text(100)),
    ("memo", "Note", F::Text(100)),
    ("stream", "OK to stream or record", F::Pick(TERMS)),
    ("edit", "OK to edit", F::Pick(TERMS)),
    ("redistribute", "OK to share copies", F::Pick(TERMS)),
    ("credit", "Credit required", F::Pick(TERMS)),
    (
        "warn",
        "Content warnings",
        F::AnyOf(&[("blood", "Blood"), ("violence", "Violence"), ("horror", "Horror"), ("nudity", "Nudity"), ("bugs", "Bugs"), ("flash", "Flashing")]),
    ),
    ("warnEtc", "Other warning", F::Text(40)),
];

#[allow(clippy::too_many_arguments)]
fn form(ui: &mut Ui, st: &mut Studio, shared: &Arc<Shared>, pets: &[PetRef], id: &str, c: &Obj, fields: &[Field], locked: bool) {
    form_at(ui, st, shared, pets, id, c, fields, locked, At::Top);
}

#[allow(clippy::too_many_arguments)]
fn form_at(ui: &mut Ui, st: &mut Studio, shared: &Arc<Shared>, pets: &[PetRef], id: &str, c: &Obj, fields: &[Field], locked: bool, at: At) {
    let salt = match at {
        At::Top => String::new(),
        At::Prefix(p) => p.to_string(),
        At::In(o) => format!("{o}."),
    };
    let parent = match at {
        At::In(o) => c.get(o).and_then(Value::as_object).cloned(),
        _ => None,
    };
    egui::Grid::new((fields.as_ptr() as usize, &salt)).num_columns(2).min_col_width(LABEL_W).spacing([16.0, 6.0]).show(ui, |ui| {
        for (k, label, f) in fields {
            let key = match at {
                At::Prefix(p) => format!("{p}{k}"),
                _ => k.to_string(),
            };
            let r = ui.label(*label);
            if let Some(t) = tip(k) {
                r.on_hover_text(t);
            }
            let cur = match at {
                At::In(_) => parent.as_ref().and_then(|o| o.get(*k)).cloned(),
                _ => c.get(&key).cloned(),
            }
            .unwrap_or(Value::Null);
            let mut out: Option<Value> = None;
            ui.add_enabled_ui(!locked, |ui| out = field_ui(ui, (&salt, *k), c, f, &cur));
            if let Some(v) = out {
                match at {
                    At::In(o) => {
                        let mut obj = st.draft(shared, id).get(o).and_then(Value::as_object).cloned().unwrap_or_default();
                        obj.insert(k.to_string(), v);
                        st.set(shared, pets, id, o, Value::Object(obj));
                    }
                    _ => set_field(st, shared, pets, id, &key, v),
                }
            }
            ui.end_row();
        }
    });
}

/// Decimals shown for a slider with this step.
fn decimals(step: f64) -> usize {
    if step >= 1.0 { 0 } else { (-step.log10()).ceil() as usize }
}

/// A slider value as JSON: whole numbers stay integers, others lose float noise.
fn num_json(v: f64) -> Value {
    if v.fract() == 0.0 && v.abs() < 1e15 { json!(v as i64) } else { json!((v * 1e6).round() / 1e6) }
}

/// One field's widget; returns the new value when it changed.
fn field_ui(ui: &mut Ui, salt: impl std::hash::Hash + std::fmt::Debug, c: &Obj, f: &F, cur: &Value) -> Option<Value> {
    let mut out: Option<Value> = None;
    match f {
        F::Num(lo, hi, step) => {
            let mut v = cur.as_f64().unwrap_or(*lo);
            if ui.add(egui::Slider::new(&mut v, *lo..=*hi).step_by(*step).fixed_decimals(decimals(*step))).changed() {
                out = Some(num_json(v));
            }
        }
        F::Log(lo, hi) => {
            let mut v = cur.as_f64().unwrap_or(*lo);
            if ui.add(egui::Slider::new(&mut v, *lo..=*hi).logarithmic(true).integer()).changed() {
                out = Some(num_json(v.round()));
            }
        }
        F::Bool => {
            let mut b = cur.as_bool().unwrap_or(false);
            if ui.checkbox(&mut b, "").changed() {
                out = Some(b.into());
            }
        }
        F::Pick(opts) => {
            let mut s = cur.as_str().unwrap_or(opts[0].0).to_string();
            let text = opts.iter().find(|o| o.0 == s).map(|o| o.1).unwrap_or(opts[0].1);
            egui::ComboBox::from_id_salt(salt).selected_text(text).show_ui(ui, |ui| {
                for (v, l) in *opts {
                    ui.selectable_value(&mut s, v.to_string(), *l);
                }
            });
            if s != cur.as_str().unwrap_or(opts[0].0) {
                out = Some(s.into());
            }
        }
        F::Many(opts) | F::AnyOf(opts) => {
            let at_least_one = matches!(f, F::Many(_));
            let on: Vec<&str> = cur.as_array().map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
            // Rows of six: a wrapping row would spill over the grid's next row.
            ui.vertical(|ui| {
                for row in opts.chunks(6) {
                    ui.horizontal(|ui| {
                        for (v, l) in row {
                            let picked = on.contains(v);
                            // Pat pictures only once the picture is set.
                            let pic = v.strip_prefix("img").map(|n| format!("petImg{n}"));
                            let has = pic.as_ref().is_none_or(|p| c.get(p).and_then(Value::as_str).is_some_and(|s| !s.is_empty()));
                            let r = ui.add_enabled(has || picked, egui::Button::selectable(picked, *l));
                            let r = if has { r } else { r.on_disabled_hover_text("Add this pat picture under Pictures first") };
                            if r.clicked() && !(at_least_one && picked && on.len() == 1) {
                                let next: Vec<&str> = opts.iter().map(|o| o.0).filter(|o| if o == v { !picked } else { on.contains(o) }).collect();
                                out = Some(json!(next));
                            }
                        }
                    });
                }
            });
        }
        F::Color => {
            let mut col = cur.as_str().and_then(bubble::color).unwrap_or(Color32::BLACK);
            if ui.color_edit_button_srgba(&mut col).changed() {
                out = Some(hex6(col).into());
            }
        }
        F::Text(n) => {
            let mut s = cur.as_str().unwrap_or("").to_string();
            if ui.add(egui::TextEdit::singleline(&mut s).char_limit(*n).desired_width(260.0)).changed() {
                out = Some(s.into());
            }
        }
    }
    out
}

fn hex6(c: Color32) -> String {
    format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b())
}

/// Set a top-level field, keeping the fields that go with it in step the
/// way the character loader expects.
fn set_field(st: &mut Studio, shared: &Arc<Shared>, pets: &[PetRef], id: &str, key: &str, v: Value) {
    match key {
        // 1–9 % loads as 10 %.
        "petCut" => {
            let n = v.as_f64().unwrap_or(0.0);
            st.set(shared, pets, id, key, num_json(if n > 0.0 && n < 10.0 { 10.0 } else { n }));
            return;
        }
        // Older editors read the edge from petGlow and petLineW.
        "petEdge" => {
            let e = v.as_str().unwrap_or("glow");
            st.set(shared, pets, id, "petGlow", (e == "glow").into());
            let lw = st.draft(shared, id).get("petLineW").and_then(Value::as_f64).unwrap_or(0.0);
            if e == "line" && lw < 1.0 {
                st.set(shared, pets, id, "petLineW", json!(2));
            } else if e == "none" {
                st.set(shared, pets, id, "petLineW", json!(0));
            }
        }
        _ => {}
    }
    st.set(shared, pets, id, key, v);
}

// ---------------------------------------------------------------------------
// reminders
// ---------------------------------------------------------------------------

fn days_ui(ui: &mut Ui, days: &mut Vec<u8>) -> bool {
    let mut ch = false;
    ui.horizontal(|ui| {
        for (i, d) in ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"].iter().enumerate() {
            let on = days.contains(&(i as u8));
            if ui.selectable_label(on, *d).clicked() {
                if on {
                    days.retain(|x| *x != i as u8);
                } else {
                    days.push(i as u8);
                    days.sort();
                }
                ch = true;
            }
        }
    });
    ch
}

fn time_ui(ui: &mut Ui, t: &mut String) -> bool {
    let (mut h, mut m) = t.split_once(':').map(|(a, b)| (a.parse::<u32>().unwrap_or(9), b.parse::<u32>().unwrap_or(0))).unwrap_or((9, 0));
    let mut ch = false;
    ui.horizontal(|ui| {
        ch |= ui.add(egui::DragValue::new(&mut h).range(0..=23)).changed();
        ui.label(":");
        ch |= ui.add(egui::DragValue::new(&mut m).range(0..=59)).changed();
    });
    if ch {
        *t = format!("{h:02}:{m:02}");
    }
    ch
}

fn reminders(ui: &mut Ui, st: &mut Studio, state: &mut State, pets: &[PetRef], actions: &mut Vec<Action>) {
    let r = &mut state.reminders;
    let mut ch = false;
    ui.heading("Alarms");
    let mut del = None;
    for (i, a) in r.alarms.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            ch |= ui.checkbox(&mut a.on, "").changed();
            let desc = if a.mode == "after" { format!("in {} min{}", a.after_min, if a.repeat { ", repeating" } else { "" }) } else { format!("{} on {} day(s)", a.time, a.days.len()) };
            ui.label(format!("{desc}  {}", a.memo));
            if ui.small_button("Edit").clicked() {
                st.edit_alarm = Some(a.clone());
            }
            if ui.small_button("Delete").clicked() {
                del = Some(i);
            }
        });
    }
    if let Some(i) = del {
        r.alarms.remove(i);
        ch = true;
    }
    if ui.button("New alarm").clicked() {
        st.edit_alarm = Some(Alarm { id: format!("a{}", remind::now_ms()), on: true, mode: "week".into(), days: vec![1, 2, 3, 4, 5], time: "09:00".into(), after_min: 30, ..Default::default() });
    }
    if let Some(mut a) = st.edit_alarm.take() {
        let mut keep = true;
        let a = &mut a;
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.radio_value(&mut a.mode, "week".into(), "Days and time");
                ui.radio_value(&mut a.mode, "after".into(), "After a while");
            });
            if a.mode == "after" {
                ui.horizontal(|ui| {
                    for m in [5, 10, 30, 60] {
                        if ui.selectable_label(a.after_min == m, format!("{m} min")).clicked() {
                            a.after_min = m;
                        }
                    }
                    ui.add(egui::DragValue::new(&mut a.after_min).range(1..=1440).suffix(" min"));
                    ui.checkbox(&mut a.repeat, "Repeat");
                });
            } else {
                days_ui(ui, &mut a.days);
                time_ui(ui, &mut a.time);
            }
            ui.horizontal(|ui| {
                ui.label("Memo");
                ui.add(egui::TextEdit::singleline(&mut a.memo).char_limit(40));
            });
            ui.horizontal(|ui| {
                if ui.button("Save").clicked() {
                    let mut a2 = a.clone();
                    if a2.mode == "after" {
                        a2.start_at = remind::now_ms();
                    }
                    if let Some(x) = r.alarms.iter_mut().find(|x| x.id == a2.id) {
                        *x = a2;
                    } else {
                        r.alarms.push(a2);
                    }
                    ch = true;
                    keep = false;
                } else if ui.button("Test").clicked() {
                    let ev = remind::Event { kind: "alarm", id: a.id.clone(), at: remind::now_ms(), key: "test".into(), memo: a.memo.clone(), slot: a.time.clone(), group: a.group.clone(), left: 0, once: false, target: "all".into(), chars: vec![] };
                    if let Some(p) = pets.first() {
                        let mut audio = Audio::default();
                        p.lock().unwrap().remind(&ev, None, crate::app::now(), &mut audio, None);
                    }
                } else if ui.button("Cancel").clicked() {
                    keep = false;
                }
            });
        });
        if keep {
            st.edit_alarm = Some(a.clone());
        }
    }
    ui.add_space(10.0);
    ui.heading("Medicine");
    let p = &mut r.pill;
    ch |= ui.checkbox(&mut p.on, "Remind me to take medicine").changed();
    if p.on {
        ch |= days_ui(ui, &mut p.days);
        let mut del = None;
        for (i, t) in p.times.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                ch |= time_ui(ui, t);
                if ui.small_button("✕").clicked() {
                    del = Some(i);
                }
            });
        }
        if let Some(i) = del {
            p.times.remove(i);
            ch = true;
        }
        if p.times.len() < 8 && ui.small_button("Add a time").clicked() {
            p.times.push("12:00".into());
            ch = true;
        }
        ui.horizontal(|ui| {
            ui.label("Memo");
            ch |= ui.add(egui::TextEdit::singleline(&mut p.memo).char_limit(40)).changed();
        });
        ch |= ui.checkbox(&mut p.track, "Keep track of what I took today").changed();
    }
    ui.add_space(10.0);
    ui.heading("Water");
    let w = &mut r.water;
    ch |= ui.checkbox(&mut w.on, "Remind me to drink water").changed();
    if w.on {
        ui.horizontal(|ui| {
            ui.label("Every");
            ch |= ui.add(egui::DragValue::new(&mut w.every).range(10..=720).suffix(" min")).changed();
            ui.label("from");
            ch |= time_ui(ui, &mut w.from);
            ui.label("to");
            ch |= time_ui(ui, &mut w.to);
        });
        ch |= days_ui(ui, &mut w.days);
    }
    ui.add_space(10.0);
    ui.heading("To-do");
    let t = &mut r.todo;
    let mut del = None;
    for (i, it) in t.items.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            if ui.checkbox(&mut it.done, &it.text).changed() {
                it.done_at = if it.done { Some(remind::now_ms()) } else { None };
                ch = true;
            }
            if ui.small_button("✕").clicked() {
                del = Some(i);
            }
        });
    }
    if let Some(i) = del {
        t.items.remove(i);
        ch = true;
    }
    ui.horizontal(|ui| {
        ui.add(egui::TextEdit::singleline(&mut st.new_todo).char_limit(60).hint_text("New item"));
        if ui.button("Add").clicked() && !st.new_todo.trim().is_empty() && t.items.len() < 50 {
            t.items.push(remind::TodoItem { id: format!("t{}", remind::now_ms()), text: st.new_todo.trim().into(), done: false, done_at: None });
            st.new_todo.clear();
            ch = true;
        }
    });
    ch |= ui.checkbox(&mut t.win.on, "Remind me about unfinished items").changed();
    if t.win.on {
        ui.horizontal(|ui| {
            ui.label("Every");
            ch |= ui.add(egui::DragValue::new(&mut t.win.every).range(10..=720).suffix(" min")).changed();
        });
    }
    if ch {
        r.normalize();
        actions.push(Action::Save);
    }
}

use crate::audio::Audio;

fn react(ui: &mut Ui, state: &mut State, pets: &[PetRef], actions: &mut Vec<Action>) {
    ui.heading("Music and typing");
    ui.label("Characters can bob to music playing on this computer and react while you type. Nothing is recorded or sent anywhere.");
    let mut ch = false;
    for p in pets {
        let mut p = p.lock().unwrap();
        let name = char_name(&p.ch);
        ui.horizontal(|ui| {
            ui.label(format!("{name} ({})", p.cfg.id));
            ch |= ui.checkbox(&mut p.cfg.music, "Music").changed();
            ch |= ui.checkbox(&mut p.cfg.typing, "Typing").changed();
        });
    }
    let r = &mut state.prefs.react;
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.label("Sensitivity");
        ch |= ui.add(egui::Slider::new(&mut r.sense, 1..=10)).changed();
    });
    ui.horizontal(|ui| {
        ui.label("Beat timing (ms)");
        ch |= ui.add(egui::Slider::new(&mut r.beat_offset, -200..=200).step_by(10.0)).changed();
    });
    ui.horizontal(|ui| {
        ui.label("Gain (0 = auto)");
        ch |= ui.add(egui::Slider::new(&mut r.gain, 0..=100)).changed();
    });
    ui.horizontal(|ui| {
        ui.label("React every");
        ch |= ui.add(egui::Slider::new(&mut r.key_every, 1..=10).suffix(" key(s)")).changed();
    });
    ui.label(crate::react::status());
    if let Some(note) = crate::platform::typing_note() {
        ui.add_space(4.0);
        ui.colored_label(ui.visuals().warn_fg_color, note);
    }
    if ch {
        actions.push(Action::Save);
    }
}

fn share(ui: &mut Ui, st: &mut Studio, shared: &Arc<Shared>, state: &mut State, actions: &mut Vec<Action>) {
    ui.heading("Receive a character");
    ui.horizontal(|ui| {
        if ui.button("Open .cvclk file…").clicked() {
            st.ask(Ask::Open(&[("Clicker characters", &["cvclk", "json"])]), move |st, shared, _state, pets, p, actions| {
                let _ = (&pets, &actions);

                st.peek = Some(bundle::peek_file(&shared.store, &p).map_err(|e| e.to_string()));
                st.import_path = Some(p);
            });
        }
        let bc = clickling_core::store::bug_clicker_data_dir();
        if bc.join("characters").is_dir() && ui.button("Copy characters from a BUG Clicker installation").clicked() {
            match crate::migrate::import_installation(&shared.store, &bc) {
                Ok((n, skipped)) => st.flash(format!("Copied {n} character(s){}.", if skipped > 0 { format!(", {skipped} skipped") } else { String::new() }), true),
                Err(e) => st.flash(e, false),
            }
        }
    });
    match st.peek.clone() {
        Some(Ok(pk)) => {
            egui::Frame::group(ui.style()).show(ui, |ui| {
                for c in &pk.chars {
                    ui.label(format!("{} — {} line(s), {} part(s){}", c.name, c.lines, c.parts, if c.edit_lock { ", edit-locked" } else { "" }));
                }
                if pk.prot {
                    ui.weak(if pk.locked { "Protected: can't be exported again." } else { "Protected file." });
                }
                if pk.owner {
                    ui.horizontal(|ui| {
                        ui.label("Creator password (optional)");
                        ui.add(egui::TextEdit::singleline(&mut st.owner_code).password(true).desired_width(140.0));
                    });
                }
                if ui.button("Add to my characters").clicked() {
                    let path = st.import_path.clone().unwrap();
                    let opts = ImportOptions { owner_code: st.owner_code.clone(), ..Default::default() };
                    match bundle::import_file(&shared.store, &path, &|_| None, &opts) {
                        Ok(r) => {
                            st.flash(format!("Added {} character(s){}.", r.added.len(), if r.owned { " (you own them)" } else { "" }), true);
                            if let Some(id) = r.added.first() {
                                actions.push(Action::AddPet(id.clone()));
                            }
                            st.peek = None;
                        }
                        Err(e) => st.flash(e.to_string(), false),
                    }
                }
            });
        }
        Some(Err(e)) => {
            ui.colored_label(Color32::from_rgb(0xe0, 0x60, 0x60), e);
        }
        None => {}
    }
    ui.add_space(12.0);
    ui.heading("Send characters");
    let ex = &mut st.export;
    if !ex.init {
        let d = ExportOptions::default();
        ex.parts = d.parts;
        ex.deco = d.deco;
        ex.line_sounds = d.line_sounds;
        ex.init = true;
    }
    for (id, name) in shared.store.list() {
        let mut on = st.export_sel.contains(&id);
        if ui.checkbox(&mut on, if name.is_empty() { id.clone() } else { name }).changed() {
            if on {
                st.export_sel.push(id);
            } else {
                st.export_sel.retain(|x| *x != id);
            }
        }
    }
    let ex = &mut st.export;
    ui.horizontal_wrapped(|ui| {
        ui.checkbox(&mut ex.parts, "Include parts");
        ui.checkbox(&mut ex.deco, "Include bubble decorations");
        ui.checkbox(&mut ex.line_sounds, "Include voice lines");
        ui.checkbox(&mut ex.allow_reexport, "Let others export it again");
        ui.checkbox(&mut ex.edit_lock, "Receivers can only add lines");
    });
    ui.horizontal(|ui| {
        ui.label("Creator password (optional, 4+ characters)");
        ui.add(egui::TextEdit::singleline(&mut ex.owner_code).password(true).desired_width(140.0));
    });
    let can = !st.export_sel.is_empty() && (st.export.owner_code.is_empty() || st.export.owner_code.chars().count() >= 4);
    if ui.add_enabled(can, egui::Button::new("Export…")).clicked() {
        st.flush(shared);
        let ids = st.export_sel.clone();
        let name = bundle::suggest_name(&shared.store, &ids);
        let ids = ids.clone();
        st.ask(Ask::Save(&[("Clicker characters", &["cvclk"])], name), move |st, shared, _state, pets, path, actions| {
            let _ = (&pets, &actions);

            let ex = &st.export;
            let o = ExportOptions {
                parts: ex.parts,
                deco: ex.deco,
                line_sounds: ex.line_sounds,
                edit_lock: ex.edit_lock,
                allow_reexport: ex.allow_reexport,
                owner_code: ex.owner_code.clone(),
                ..Default::default()
            };
            match bundle::export_to(&shared.store, &ids, &path, &o) {
                Ok(()) => st.flash("Exported.", true),
                Err(e) => st.flash(e.to_string(), false),
            }
        });
    }
    ui.add_space(12.0);
    ui.heading("Manage");
    let mut del: Option<String> = None;
    for (id, name) in shared.store.list() {
        ui.horizontal(|ui| {
            ui.label(if name.is_empty() { id.clone() } else { name });
            if ui.small_button("Delete…").clicked() {
                del = Some(id.clone());
            }
        });
    }
    if let Some(id) = del {
        let ok = rfd::MessageDialog::new().set_title("Delete character").set_description(format!("Delete \"{id}\" and all its files?")).set_buttons(rfd::MessageButtons::YesNo).show();
        if ok == rfd::MessageDialogResult::Yes {
            let _ = shared.store.remove(&id);
            let _ = state;
        }
    }
}

fn about(ui: &mut Ui, state: &mut State, actions: &mut Vec<Action>) {
    ui.heading("Clickling");
    ui.label(format!("Version {}", env!("CARGO_PKG_VERSION")));
    ui.label("A desktop companion. Free software under the GNU GPL, version 3 or later.");
    ui.label("Reads and writes .cvclk character files and .cvpart part files.");
    ui.add_space(10.0);
    let u = &mut state.prefs.ui;
    let mut ch = false;
    ui.horizontal(|ui| {
        ui.label("Theme");
        for (v, l) in [("dark", "Dark"), ("light", "Light")] {
            if ui.selectable_label(u.theme == v || (v == "dark" && u.theme.is_empty()), l).clicked() {
                u.theme = v.into();
                style(ui.ctx(), v);
                ch = true;
            }
        }
    });
    ui.horizontal(|ui| {
        ui.label("Bubble colors");
        for (v, l) in [("", "Character's own"), ("light", "Light")] {
            ch |= ui.selectable_value(&mut u.bubble_theme, v.into(), l).changed();
        }
    });
    ch |= ui.checkbox(&mut u.lite, "Lighter animation (saves battery)").changed();
    ui.horizontal(|ui| {
        ui.label("Frame rate limit");
        const PRESETS: [u32; 4] = [30, 60, 120, 144];
        // "Custom" stays picked while its value passes through a preset.
        let custom_id = ui.scope_id().with("fps_custom");
        let mut custom = ui.data(|d| d.get_temp(custom_id)).unwrap_or(!u.fps_monitor && u.fps_limit != 0 && !PRESETS.contains(&u.fps_limit));
        for v in PRESETS {
            if ui.selectable_label(!custom && !u.fps_monitor && u.fps_limit == v, v.to_string()).on_hover_text("Frames per second").clicked() {
                (u.fps_monitor, u.fps_limit, custom, ch) = (false, v, false, true);
            }
        }
        let refresh = ui.input(|i| i.viewport().monitor_refresh_rate).map_or(String::new(), |r| format!(" (this one: {} Hz)", r.round()));
        if ui.selectable_label(u.fps_monitor, "Monitor").on_hover_text(format!("Match the refresh rate of the monitor each window is on{refresh}")).clicked() {
            (u.fps_monitor, custom, ch) = (true, false, true);
        }
        if ui.selectable_label(custom && !u.fps_monitor, "Custom").on_hover_text("Your own frames per second").clicked() && !custom {
            if u.fps_limit == 0 || PRESETS.contains(&u.fps_limit) {
                u.fps_limit = 90;
            }
            (u.fps_monitor, custom, ch) = (false, true, true);
        }
        if custom && !u.fps_monitor {
            ch |= ui.add(egui::DragValue::new(&mut u.fps_limit).range(10..=500).suffix(" fps")).changed();
        }
        // Off is heavy: windows redraw as fast as the machine can while the
        // mouse moves over them or drags a pet. Show it in red when picked.
        let off = !custom && !u.fps_monitor && u.fps_limit == 0;
        let picked = ui
            .scope(|ui| {
                let v = ui.visuals_mut();
                v.selection.bg_fill = Color32::from_rgb(0xa8, 0x34, 0x34);
                v.selection.stroke.color = Color32::WHITE;
                ui.selectable_label(off, if off { RichText::new("Off").strong() } else { RichText::new("Off") })
                    .on_hover_text("No limit. Heavy: while the mouse moves over a window or drags a pet, it redraws as fast as the machine can (up to half a CPU core).")
                    .clicked()
            })
            .inner;
        if picked {
            (u.fps_monitor, u.fps_limit, custom, ch) = (false, 0, false, true);
        }
        ui.data_mut(|d| d.insert_temp(custom_id, custom));
    });
    ch |= ui.checkbox(&mut u.reduce_motion, "Reduce motion").changed();
    ch |= ui.checkbox(&mut u.rest_idle, "Pause when I'm away").changed();
    if u.rest_idle {
        ui.horizontal(|ui| {
            ui.label("after");
            for m in [1, 3, 5, 10, 30] {
                ch |= ui.selectable_value(&mut u.rest_min, m, format!("{m} min")).changed();
            }
        });
    }
    ch |= ui.checkbox(&mut u.open_on_start, "Open this window at start").changed();
    ch |= ui.checkbox(&mut u.confirm_quit, "Ask before quitting").changed();
    if ch {
        actions.push(Action::Save);
    }
}

fn open_path(p: &std::path::Path) {
    #[cfg(target_os = "linux")]
    let _ = std::process::Command::new("xdg-open").arg(p).spawn();
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(p).spawn();
    #[cfg(windows)]
    let _ = std::process::Command::new("explorer").arg(p).spawn();
}

/// Frames per second used when building a transition from separate pictures.
const FRAME_RATES: [u16; 5] = [6, 8, 12, 15, 24];

#[allow(clippy::too_many_arguments)]
fn transitions_tab(ui: &mut Ui, st: &mut Studio, shared: &Arc<Shared>, pets: &[PetRef], id: &str, c: &Obj, locked: bool, actions: &mut Vec<Action>) {
    use clickling_core::transitions as tr;
    ui.weak("Whole animations played once when something happens, over the whole character or in place of the head or body. For pictures between a pose and the plain one, use Frames under the pose picture instead. Use an animated PNG, GIF or WebP, a Krita animation (.kra), or pick several PNG frames and Clickling joins them.");
    ui.horizontal(|ui| {
        ui.label("Frames per second for joined frames");
        if st.tr_fps == 0 {
            st.tr_fps = 12;
        }
        for r in FRAME_RATES {
            ui.selectable_value(&mut st.tr_fps, r, r.to_string());
        }
    });
    ui.add_space(4.0);
    let list = tr::parse(c.get(tr::KEY));
    let info = |ev: &str| -> Option<(usize, u32)> {
        let t = list.iter().find(|(e, _)| e == ev)?;
        let b = shared.store.read_file(id, &t.1.file)?;
        let d = crate::img::decode(&b)?;
        Some((d.frames.len(), d.total_ms()))
    };
    egui::Grid::new("transitions").num_columns(2).spacing([12.0, 10.0]).striped(true).show(ui, |ui| {
        for (ev, label, about) in tr::EVENTS {
            ui.vertical(|ui| {
                ui.set_width(150.0);
                ui.strong(label);
                ui.add(egui::Label::new(RichText::new(about).weak()).wrap());
            });
            ui.vertical(|ui| {
                let cur = list.iter().find(|(e, _)| e == ev).map(|x| x.1.clone());
                ui.horizontal(|ui| {
                    if ui.add_enabled(!locked, egui::Button::new("Animated picture…")).clicked() {
                        let (id, ev) = (id.to_string(), ev);
                        st.ask(Ask::Open(&[("Animated pictures", &["png", "gif", "webp", "kra", "ora"])]), move |st, shared, _state, _pets, p, actions| {
                            if let Ok(b) = std::fs::read(&p) {
                                if crate::layered::sniff(&b).is_some() {
                                    let file = p.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
                                    st.spawn(format!("Reading {file}…"), move || -> Apply {
                                        let res = crate::layered::picture(&b);
                                        Box::new(move |st: &mut Studio, shared: &Arc<Shared>, _: &[PetRef], actions: &mut Vec<Action>| {
                                            st.flush(shared);
                                            match res.and_then(|png| tr::put(&shared.store, &id, ev, &png, false, None)) {
                                                Ok(()) => {
                                                    shared.store.invalidate(&id);
                                                    st.draft = None;
                                                    actions.push(Action::ReloadChar(id.clone()));
                                                }
                                                Err(e) => st.flash(format!("Couldn't use {file}: {e}"), false),
                                            }
                                        })
                                    });
                                    return;
                                }
                            }
                            st.flush(shared);
                            match std::fs::read(&p).map_err(|e| e.to_string()).and_then(|b| tr::put(&shared.store, &id, ev, &b, false, None)) {
                                Ok(()) => {
                                    shared.store.invalidate(&id);
                                    st.draft = None;
                                    actions.push(Action::ReloadChar(id.clone()));
                                }
                                Err(e) => st.flash(format!("Couldn't use that picture: {e}"), false),
                            }
                        });
                    }
                    if ui.add_enabled(!locked, egui::Button::new("PNG frames…")).on_hover_text("Pick several pictures; they play in file-name order").clicked() {
                        let (id, ev, fps) = (id.to_string(), ev, st.tr_fps);
                        st.ask_many(Ask::OpenMany(&[("PNG pictures", &["png"])]), move |st, shared, _state, _pets, mut files, actions| {
                            files.sort_by(|a, b| crate::img::natural_cmp(&a.to_string_lossy(), &b.to_string_lossy()));
                            st.flush(shared);
                            let res = (|| -> Result<(), String> {
                                let mut frames = Vec::new();
                                for f in files.iter().take(240) {
                                    frames.push(image::open(f).map_err(|e| format!("{}: {e}", f.display()))?.to_rgba8());
                                }
                                // Shrink until the result fits the 8 MB picture limit.
                                let ms = (1000 / fps.max(1) as u32).max(1);
                                let delays = vec![ms; frames.len()];
                                let bytes = crate::img::encode_apng_fit(frames, &delays, clickling_core::store::MAX_IMG)?;
                                tr::put(&shared.store, &id, ev, &bytes, false, None)
                            })();
                            match res {
                                Ok(()) => {
                                    shared.store.invalidate(&id);
                                    st.draft = None;
                                    st.flash(format!("Joined {} frames.", files.len().min(240)), true);
                                    actions.push(Action::ReloadChar(id.clone()));
                                }
                                Err(e) => st.flash(format!("Couldn't join the frames: {e}"), false),
                            }
                        });
                    }
                    if let Some(t) = &cur {
                        if ui.button("▶ Preview").clicked() {
                            let now = crate::app::now();
                            for p in pets {
                                let mut p = p.lock().unwrap();
                                if p.cfg.char_id == id {
                                    p.transition(ev, now);
                                }
                            }
                        }
                        if ui.add_enabled(!locked, egui::Button::new("Remove")).clicked() {
                            st.flush(shared);
                            if let Err(e) = tr::remove(&shared.store, id, ev) {
                                st.flash(e, false);
                            }
                            shared.store.invalidate(id);
                            st.draft = None;
                            actions.push(Action::ReloadChar(id.to_string()));
                        }
                        let _ = t;
                    }
                });
                if let Some(t) = cur {
                    if let Some((n, ms)) = info(ev) {
                        ui.weak(format!("{n} frame(s), {:.2} s at 100%", ms as f64 / 1000.0));
                    }
                    let (mut target, mut speed, mut hold) = (t.target.clone(), t.speed, t.hold);
                    let mut ch = false;
                    ui.add_enabled_ui(!locked, |ui| {
                        ui.horizontal(|ui| {
                            for (v, l) in tr::TARGETS {
                                ch |= ui.radio_value(&mut target, v.to_string(), l).changed();
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.label("Speed");
                            ch |= ui.add(egui::Slider::new(&mut speed, 25.0..=400.0).suffix("%").step_by(5.0)).changed();
                            if ["pickup", "patStart", "sleep"].contains(&ev) {
                                let what = match ev {
                                    "pickup" => "while held",
                                    "patStart" => "while petted",
                                    _ => "while asleep",
                                };
                                ch |= ui.checkbox(&mut hold, format!("Keep the last frame {what}")).changed();
                            }
                        });
                    });
                    if ch {
                        // Options only: update the draft (and the pets) without reloading pictures.
                        let mut l = list.clone();
                        if let Some((_, x)) = l.iter_mut().find(|(e, _)| e == ev) {
                            x.target = target;
                            x.speed = speed.round();
                            x.hold = hold;
                        }
                        st.set(shared, pets, id, tr::KEY, tr::to_value(&l));
                    }
                }
            });
            ui.end_row();
        }
    });
}

/// The "Import layers" panel: choose which layer becomes which picture.
fn layer_import_ui(ui: &mut Ui, st: &mut Studio) {
    let Some(li) = st.layers.as_mut() else { return };
    let sources = li.sources();
    let (dw, dh) = (li.doc.w as f32, li.doc.h as f32);
    let mut close = false;
    let mut import = false;
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.strong(format!("Import layers from {}", li.file));
            ui.weak(format!("{} file, {}×{}", li.doc.format.name(), li.doc.src_w, li.doc.src_h));
        });
        for n in &li.doc.notes {
            ui.weak(n);
        }
        ui.label("Pick the picture each layer becomes. Layers named like the pictures (head, blink, body…) are matched for you. Every picture keeps the file's canvas, so they line up.");
        let box_ = 56.0;
        let k = box_ / dw.max(dh);
        egui::ScrollArea::vertical().max_height(360.0).id_salt("layer_rows").show(ui, |ui| {
            egui::Grid::new("layer_import").num_columns(3).spacing([10.0, 6.0]).striped(true).show(ui, |ui| {
                for (i, (name, note, img)) in sources.iter().enumerate() {
                    // thumbnail: the layer where it sits on the canvas
                    let (r, _) = ui.allocate_exact_size(egui::vec2(dw * k, dh * k), egui::Sense::hover());
                    ui.painter().rect_filled(r, 3.0, ui.visuals().extreme_bg_color);
                    if let Some(p) = img {
                        if li.thumbs[i].is_none() {
                            let w = ((p.img.width() as f32 * k).ceil() as u32).max(1);
                            let h = ((p.img.height() as f32 * k).ceil() as u32).max(1);
                            let t = image::imageops::resize(&p.img, w, h, image::imageops::FilterType::Triangle);
                            let ci = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], t.as_raw());
                            li.thumbs[i] = Some(ui.ctx().load_texture(format!("layer{i}"), ci, egui::TextureOptions::LINEAR));
                        }
                        if let Some(t) = &li.thumbs[i] {
                            let rr = egui::Rect::from_min_size(r.min + egui::vec2(p.x as f32 * k, p.y as f32 * k), egui::vec2(p.img.width() as f32 * k, p.img.height() as f32 * k));
                            ui.painter().image(t.id(), rr, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
                        }
                    }
                    ui.vertical(|ui| {
                        ui.set_width(220.0);
                        if i < li.extra() {
                            ui.strong(name);
                        } else {
                            ui.label(name);
                        }
                        if !note.is_empty() {
                            ui.weak(note);
                        }
                    });
                    if img.is_some() {
                        let cur = li.pick[i];
                        let label = cur.and_then(|s| SLOTS.iter().find(|x| x.0 == s)).map(|x| x.1).unwrap_or("Don't import");
                        let mut chosen = cur;
                        egui::ComboBox::from_id_salt(("layer_pick", i)).selected_text(label).width(170.0).show_ui(ui, |ui| {
                            ui.selectable_value(&mut chosen, None, "Don't import");
                            for (slot, l) in SLOTS.iter() {
                                ui.selectable_value(&mut chosen, Some(*slot), *l);
                            }
                        });
                        if chosen != cur {
                            // A picture comes from one layer only.
                            if let Some(c) = chosen {
                                for p in li.pick.iter_mut() {
                                    if *p == Some(c) {
                                        *p = None;
                                    }
                                }
                            }
                            li.pick[i] = chosen;
                        }
                    } else {
                        ui.label("");
                    }
                    ui.end_row();
                }
            });
        });
        let n = li.pick.iter().filter(|p| p.is_some()).count();
        ui.horizontal(|ui| {
            if ui.add_enabled(n > 0, egui::Button::new(format!("Import {n} picture{}", if n == 1 { "" } else { "s" }))).clicked() {
                import = true;
            }
            if ui.button("Cancel").clicked() {
                close = true;
            }
        });
    });
    if import {
        let li = st.layers.take().unwrap();
        let mut work: Vec<(&'static str, Vec<image::RgbaImage>, Vec<u32>)> = Vec::new();
        for (i, (_, _, img)) in sources.into_iter().enumerate() {
            let (Some(slot), Some(p)) = (li.pick[i], img) else { continue };
            if i == 1 && li.doc.anim.is_some() {
                let a = li.doc.anim.as_ref().unwrap();
                work.push((slot, a.frames.clone(), a.delays.clone()));
            } else {
                work.push((slot, vec![li.doc.canvas_of(&p)], vec![100]));
            }
        }
        let id = li.id.clone();
        st.spawn(format!("Importing {} picture(s)…", work.len()), move || -> Apply {
            let res: Vec<(&'static str, Result<Vec<u8>, String>)> = work.into_iter().map(|(slot, frames, delays)| (slot, crate::img::encode_apng_fit(frames, &delays, clickling_core::store::MAX_IMG))).collect();
            Box::new(move |st: &mut Studio, shared: &Arc<Shared>, _: &[PetRef], actions: &mut Vec<Action>| {
                st.flush(shared);
                let mut ok = 0;
                for (slot, r) in res {
                    match r.and_then(|png| shared.store.put_slot_image(&id, slot, &png, false).map_err(|e| e.to_string())) {
                        Ok(_) => ok += 1,
                        Err(e) => st.flash(format!("Couldn't save a picture: {e}"), false),
                    }
                }
                st.draft = None;
                st.thumbs.clear();
                actions.push(Action::ReloadChar(id.clone()));
                st.flash(format!("Imported {ok} picture{}.", if ok == 1 { "" } else { "s" }), true);
            })
        });
    } else if close {
        st.layers = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Values a field's control can produce: both slider ends, every choice.
    pub(super) fn samples(f: &F) -> Vec<Value> {
        match f {
            F::Num(lo, hi, _) | F::Log(lo, hi) => vec![num_json(*lo), num_json(*hi)],
            F::Bool => vec![true.into(), false.into()],
            F::Pick(o) => o.iter().map(|x| Value::String(x.0.into())).collect(),
            F::Many(o) | F::AnyOf(o) => vec![json!(o.iter().map(|x| x.0).collect::<Vec<_>>()), json!([o[0].0])],
            F::Color => vec!["#12ab9f".into()],
            F::Text(_) => vec!["Abc".into()],
        }
    }

    fn same(a: &Value, b: &Value) -> bool {
        match (a.as_f64(), b.as_f64()) {
            (Some(x), Some(y)) => (x - y).abs() < 1e-9,
            _ => a == b,
        }
    }

    /// The loader keeps every value the Studio's controls can write, so
    /// characters edited here load the same in the original editor.
    #[test]
    fn controls_stay_in_loader_ranges() {
        let tables: &[&[Field]] = &[
            PRESS, BREATH, PICKUP, PATS, PAT_CUT, PAT_HEAD, PARTICLES, PAT_COLOR_MODE, PAT_FILL, PAT_EDGE, PAT_GLOW, PAT_LINE, PAT_FOLLOW, PAT_LINE_COLOR, SHADOWS, OUTLINE,
            SOUND, VOICE, BUBBLE_TOP, LINE_OPTS,
        ];
        let mut bad = Vec::new();
        let check = |raw: Obj, get: &dyn Fn(&Obj) -> Option<Value>, v: &Value, what: String, bad: &mut Vec<String>| {
            let n = model::normalize(Some(&Value::Object(raw)));
            let got = get(&n).unwrap_or(Value::Null);
            if !same(&got, v) {
                bad.push(format!("{what} = {v} loads as {got}"));
            }
        };
        let base = || {
            let mut c = model::default_char();
            // A custom sound needs its file.
            c.insert("soundFile".into(), "sound.mp3".into());
            c
        };
        for t in tables {
            for (k, _, f) in t.iter() {
                for v in samples(f) {
                    let mut c = base();
                    c.insert(k.to_string(), v.clone());
                    check(c, &|n| n.get(*k).cloned(), &v, k.to_string(), &mut bad);
                }
            }
        }
        for p in ["partTop", "partTop2", "partTop3"] {
            for t in [DOLL_MAIN, DOLL_HOP, DOLL_SHADOW] {
                for (k, _, f) in t.iter() {
                    for v in samples(f) {
                        let mut c = base();
                        let key = format!("{p}{k}");
                        c.insert(key.clone(), v.clone());
                        check(c, &|n| n.get(&key).cloned(), &v, key.clone(), &mut bad);
                    }
                }
            }
        }
        let inside: &[(&str, &[Field])] = &[
            ("beatMotion", REACT_STYLE),
            ("beatMotion", REACT_AMP),
            ("beatMotion", REACT_CUSTOM),
            ("beatMotion", REACT_TIME),
            ("keyMotion", REACT_STYLE),
            ("keyMotion", REACT_AMP),
            ("keyMotion", REACT_CUSTOM),
            ("keyMotion", REACT_TIME),
            ("keyMotion", REACT_FAST),
            ("keyMotion", REACT_GAP),
            ("rigCommon", RIG_COMMON),
            ("author", CREDITS),
        ];
        for (o, t) in inside {
            for (k, _, f) in t.iter() {
                if *k == "link" {
                    continue; // checked below: links are tidied, not kept as typed
                }
                for v in samples(f) {
                    let mut c = base();
                    c.insert(o.to_string(), json!({ *k: v.clone() }));
                    check(c, &|n| n.get(*o).and_then(|x| x.get(*k)).cloned(), &v, format!("{o}.{k}"), &mut bad);
                }
            }
        }
        // Layer placement and offsets (the stacking list).
        for (k, v) in [("ex1Move", json!("fixed")), ("ex1Move", json!("head")), ("ex1X", json!(-400)), ("ex1Y", json!(400))] {
            let mut c = base();
            c.insert("ex1".into(), "ex1.png".into());
            c.insert(k.into(), v.clone());
            check(c, &|n| n.get(k).cloned(), &v, k.into(), &mut bad);
        }
        // Pickup per part.
        for (k, v) in [("liftAmt", json!({"r1": 0})), ("liftAmt", json!({"L:ex1": 100})), ("liftAux", json!({"r1": {"drop": 0, "spd": 100}, "L:back": {"fol": 0}})), ("liftHide", json!(["top"])), ("liftSad", json!(["r1"]))] {
            let mut c = base();
            c.insert(k.into(), v.clone());
            check(c, &|n| n.get(k).cloned(), &v, k.into(), &mut bad);
        }
        // Start size and per-kind colors.
        for (k, v) in [("startSize", json!(60)), ("startSize", json!(600)), ("startSize", json!(0)), ("petKindColors", json!({"heart": "#ff0000", "sleepy": "#00ff00"}))] {
            let mut c = base();
            c.insert(k.into(), v.clone());
            check(c, &|n| n.get(k).cloned(), &v, k.into(), &mut bad);
        }
        assert!(bad.is_empty(), "{}", bad.join("\n"));
    }

    #[test]
    fn click_sound_and_png_only_slots_load() {
        let mut c = model::default_char();
        c.insert("soundType".into(), "custom".into());
        c.insert("soundFile".into(), "sound.wav".into());
        c.insert("soundMore".into(), json!(["csnd_abcdefghij.mp3"]));
        let n = model::normalize(Some(&Value::Object(c)));
        assert_eq!(n["soundType"], "custom");
        assert_eq!(n["soundMore"], json!(["csnd_abcdefghij.mp3"]));
        for (slot, _) in SLOTS.iter().skip(19) {
            assert!(model::png_only_slot(slot), "{slot}");
        }
        assert!(!model::png_only_slot("head1"));
        // A converted picture is PNG.
        let mut jpg = std::io::Cursor::new(Vec::new());
        image::RgbImage::new(4, 4).write_to(&mut jpg, image::ImageFormat::Jpeg).unwrap();
        let png = to_png(jpg.get_ref()).unwrap();
        assert_eq!(clickling_core::store::sniff_mime(&png), "image/png");
    }
}
