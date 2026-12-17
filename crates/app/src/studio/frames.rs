// SPDX-License-Identifier: GPL-3.0-or-later
//! Pose frames on the Pictures tab: pictures shown, each for a set time,
//! between a pose and the plain picture (see `clickling_core::tweens`).
//! Going in and coming back have their own frames, or coming back plays the
//! going-in frames backward.

use super::{Apply, Ask, PetRef, Studio, to_png};
use crate::app::{Action, Shared};
use clickling_core::js::Obj;
use clickling_core::tweens::{self as tw, Frame, Tween};
use egui::{RichText, Ui};
use serde_json::Value;
use std::sync::Arc;

const THUMB: f32 = 72.0;

/// The Frames button under a pose picture.
pub(super) fn button(ui: &mut Ui, st: &mut Studio, c: &Obj, slot: &str) {
    if !tw::is_pose(slot) {
        return;
    }
    let t = tw::of(c, slot);
    let has_pic = c.get(slot).and_then(Value::as_str).is_some_and(|s| !s.is_empty());
    let text = match (t.in_.len(), t.out.len(), t.reverse) {
        (0, 0, false) => "Frames…".to_string(),
        (i, _, true) => format!("Frames: {i} in, reversed"),
        (i, o, false) => format!("Frames: {i} in, {o} out"),
    };
    let open = st.pose_sel.as_deref() == Some(slot);
    let r = ui
        .add_enabled(has_pic || !t.is_empty(), egui::Button::new(text).small().selected(open))
        .on_hover_text("Pictures shown between the plain picture and this pose")
        .on_disabled_hover_text("Load this picture first");
    if r.clicked() {
        st.pose_sel = if open { None } else { Some(slot.to_string()) };
    }
}

enum Op {
    Ms(&'static str, usize, f64),
    Move(&'static str, usize, usize),
    Remove(&'static str, usize),
    Add(&'static str),
    Reverse(bool),
    Clear,
}

/// The panel for the pose whose Frames button is on.
#[allow(clippy::too_many_arguments)]
pub(super) fn editor(ui: &mut Ui, st: &mut Studio, shared: &Arc<Shared>, pets: &[PetRef], id: &str, c: &Obj, locked: bool, actions: &mut Vec<Action>) {
    let Some(slot) = st.pose_sel.clone() else { return };
    let Some(&(_, label, going_in, coming_back)) = tw::POSES.iter().find(|p| p.0 == slot) else { return };
    let plain = if slot.starts_with("head") { "Head" } else { "Body" };
    let t = tw::of(c, &slot);
    let mut ops = Vec::new();
    ui.add_space(6.0);
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.strong(format!("Frames between {plain} and {label}"));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Close").clicked() {
                    st.pose_sel = None;
                }
                if ui.add_enabled(!t.is_empty(), egui::Button::new("▶ Preview")).on_hover_text("Play going in, the pose, then coming back on the desktop").clicked() {
                    let now = crate::app::now();
                    for p in pets {
                        let mut p = p.lock().unwrap();
                        if p.cfg.char_id == id {
                            p.preview_pose(&slot, now);
                        }
                    }
                }
            });
        });
        ui.weak("Each frame shows for its time, then the next; the pose picture follows. Draw them on the same canvas as the pose pictures. The original BUG Clicker ignores them and switches instantly.");
        for (dir, when) in [("in", going_in), ("out", coming_back)] {
            ui.add_space(6.0);
            let list = t.list(dir);
            let shown = if dir == "out" && t.reverse { &t.in_ } else { list };
            let total: f64 = shown.iter().map(|f| f.ms).sum();
            ui.horizontal(|ui| {
                ui.label(RichText::new(if dir == "in" { format!("Going in · {when}") } else { format!("Coming back · {when}") }).strong());
                if !shown.is_empty() {
                    ui.weak(format!("{} frame{}, {total:.0} ms", shown.len(), if shown.len() == 1 { "" } else { "s" }));
                }
                if dir == "in" && slot == "head2" && total > 100.0 {
                    ui.colored_label(egui::Color32::from_rgb(0xe0, 0xb0, 0x40), "⚠ over 100 ms: clicks may feel slow");
                }
                if dir == "out" {
                    let mut rev = t.reverse;
                    let r = ui
                        .add_enabled(!locked && (t.reverse || t.out.is_empty()), egui::Checkbox::new(&mut rev, "Same frames reversed"))
                        .on_disabled_hover_text("Remove the coming-back frames first");
                    if r.changed() {
                        ops.push(Op::Reverse(rev));
                    }
                }
            });
            if dir == "out" && t.reverse {
                continue;
            }
            let dir: &'static str = if dir == "in" { "in" } else { "out" };
            egui::ScrollArea::horizontal().id_salt(("pose-frames", dir)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    for (i, f) in list.iter().enumerate() {
                        frame_cell(ui, st, shared, id, dir, i, list.len(), f, locked, &mut ops);
                    }
                    ui.vertical(|ui| {
                        let full = list.len() >= tw::MAX_FRAMES;
                        let r = ui
                            .add_enabled(!locked && !full, egui::Button::new("+ Frames…").min_size(egui::vec2(THUMB, THUMB)))
                            .on_hover_text("Add pictures, or an animated PNG, GIF, WebP or Krita file split into frames with its own timing")
                            .on_disabled_hover_text(if full { "That's the most frames a direction can have" } else { "This character is locked" });
                        if r.clicked() {
                            ops.push(Op::Add(dir));
                        }
                    });
                });
            });
        }
        if !t.is_empty() {
            ui.add_space(4.0);
            if ui.add_enabled(!locked, egui::Button::new("Remove all frames").small()).clicked() {
                ops.push(Op::Clear);
            }
        }
    });
    for op in ops {
        apply(st, shared, pets, id, c, &slot, &t, op, actions);
    }
}

#[allow(clippy::too_many_arguments)]
fn frame_cell(ui: &mut Ui, st: &mut Studio, shared: &Arc<Shared>, id: &str, dir: &'static str, i: usize, n: usize, f: &Frame, locked: bool, ops: &mut Vec<Op>) {
    ui.vertical(|ui| {
        ui.set_width(THUMB + 8.0);
        let tex = thumb(st, ui.ctx(), shared, id, &f.file);
        let (r, _) = ui.allocate_exact_size(egui::vec2(THUMB, THUMB), egui::Sense::hover());
        ui.painter().rect_filled(r, 6.0, ui.visuals().extreme_bg_color);
        if let Some(t) = tex {
            let s = t.resolution_vec2();
            let k = (THUMB / s.x.max(s.y)).min(1.0);
            ui.painter().image(t.id(), egui::Rect::from_center_size(r.center(), s * k), egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
        }
        ui.painter().text(r.left_top() + egui::vec2(4.0, 2.0), egui::Align2::LEFT_TOP, (i + 1).to_string(), egui::FontId::proportional(11.0), ui.visuals().weak_text_color());
        let mut ms = f.ms;
        let r = ui.add_enabled(!locked, egui::DragValue::new(&mut ms).range(tw::MS_MIN..=tw::MS_MAX).speed(1.0).suffix(" ms")).on_hover_text("How long this frame shows");
        if r.changed() {
            ops.push(Op::Ms(dir, i, ms));
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            if ui.add_enabled(!locked && i > 0, egui::Button::new("◀").small()).on_hover_text("Earlier").clicked() {
                ops.push(Op::Move(dir, i, i - 1));
            }
            if ui.add_enabled(!locked && i + 1 < n, egui::Button::new("▶").small()).on_hover_text("Later").clicked() {
                ops.push(Op::Move(dir, i, i + 1));
            }
            if ui.add_enabled(!locked, egui::Button::new("×").small()).on_hover_text("Remove this frame").clicked() {
                ops.push(Op::Remove(dir, i));
            }
        });
    });
}

fn thumb(st: &mut Studio, ctx: &egui::Context, shared: &Shared, id: &str, file: &str) -> Option<egui::TextureHandle> {
    let key = format!("{id}/tw/{file}");
    if let Some(t) = st.thumbs.get(&key) {
        return Some(t.clone());
    }
    let dec = shared.store.read_file(id, file).and_then(|b| crate::img::decode(&b))?;
    let im = image::imageops::thumbnail(dec.first(), THUMB as u32, THUMB as u32);
    let ci = egui::ColorImage::from_rgba_unmultiplied([im.width() as usize, im.height() as usize], im.as_raw());
    let t = ctx.load_texture(key.clone(), ci, egui::TextureOptions::LINEAR);
    st.thumbs.insert(key, t.clone());
    Some(t)
}

/// Frame files and their numbers are reused once removed: drop their thumbnails.
fn forget_thumbs(st: &mut Studio, id: &str) {
    let pre = format!("{id}/tw/");
    st.thumbs.retain(|k, _| !k.starts_with(&pre));
}

/// Pictures from the chosen files, one frame each, or one per frame of an
/// animation with its own timing.
fn read_frames(files: &[std::path::PathBuf]) -> Result<Vec<(Vec<u8>, f64)>, String> {
    let mut out = Vec::new();
    for p in files {
        if out.len() >= tw::MAX_FRAMES {
            break;
        }
        let name = p.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
        let b = std::fs::read(p).map_err(|e| format!("{name}: {e}"))?;
        let b = if crate::layered::sniff(&b).is_some() { crate::layered::picture(&b).map_err(|e| format!("{name}: {e}"))? } else { b };
        let dec = crate::img::decode(&b).ok_or_else(|| format!("{name} isn't a supported picture"))?;
        if dec.frames.len() > 1 {
            for (f, d) in dec.frames.iter().zip(&dec.delays) {
                let mut png = std::io::Cursor::new(Vec::new());
                f.write_to(&mut png, image::ImageFormat::Png).map_err(|e| e.to_string())?;
                out.push((png.into_inner(), if *d > 0 { *d as f64 } else { tw::MS_DEFAULT }));
            }
        } else {
            let mime = clickling_core::store::sniff_mime(&b);
            let b = if mime == "image/png" || mime == "image/gif" { b } else { to_png(&b).ok_or_else(|| format!("couldn't convert {name} to PNG"))? };
            out.push((b, tw::MS_DEFAULT));
        }
    }
    out.truncate(tw::MAX_FRAMES);
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn apply(st: &mut Studio, shared: &Arc<Shared>, pets: &[PetRef], id: &str, c: &Obj, slot: &str, t: &Tween, op: Op, actions: &mut Vec<Action>) {
    // Times, order and the reverse switch only change character.json: the
    // pets already have every frame (they're keyed by file).
    let set = |st: &mut Studio, nt: Tween| {
        let list = tw::with(tw::parse(c.get(tw::KEY)), slot, nt);
        st.set(shared, pets, id, tw::KEY, tw::to_value(&list));
    };
    let mut nt = t.clone();
    match op {
        Op::Ms(dir, i, ms) => {
            nt.list_mut(dir)[i].ms = tw::clamp_ms(ms);
            set(st, nt);
        }
        Op::Move(dir, i, j) => {
            nt.list_mut(dir).swap(i, j);
            set(st, nt);
        }
        Op::Reverse(on) => {
            nt.reverse = on;
            set(st, nt);
        }
        Op::Remove(dir, i) => {
            st.flush(shared);
            if let Err(e) = tw::remove_frame(&shared.store, id, slot, dir, i) {
                st.flash(e, false);
            }
            reloaded(st, shared, id, actions);
        }
        Op::Clear => {
            st.flush(shared);
            if let Err(e) = tw::clear(&shared.store, id, slot) {
                st.flash(e, false);
            }
            reloaded(st, shared, id, actions);
        }
        Op::Add(dir) => {
            let (id, slot) = (id.to_string(), slot.to_string());
            st.ask_many(Ask::OpenMany(&[("Pictures", &["png", "gif", "webp", "jpg", "jpeg", "kra", "ora"])]), move |st, _shared, _state, _pets, mut files, _actions| {
                files.sort_by(|a, b| crate::img::natural_cmp(&a.to_string_lossy(), &b.to_string_lossy()));
                st.spawn("Reading frames…", move || -> Apply {
                    let res = read_frames(&files);
                    Box::new(move |st: &mut Studio, shared: &Arc<Shared>, _: &[PetRef], actions: &mut Vec<Action>| {
                        st.flush(shared);
                        match res.and_then(|pics| tw::add(&shared.store, &id, &slot, dir, &pics, false)) {
                            Ok(n) => st.flash(format!("Added {n} frame{}.", if n == 1 { "" } else { "s" }), true),
                            Err(e) => st.flash(format!("Couldn't add the frames: {e}"), false),
                        }
                        reloaded(st, shared, &id, actions);
                    })
                });
            });
        }
    }
}

/// After frame files changed: fresh thumbnails, draft and pictures.
fn reloaded(st: &mut Studio, shared: &Arc<Shared>, id: &str, actions: &mut Vec<Action>) {
    forget_thumbs(st, id);
    shared.store.invalidate(id);
    st.draft = None;
    actions.push(Action::ReloadChar(id.to_string()));
}
