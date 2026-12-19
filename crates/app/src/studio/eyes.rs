// SPDX-License-Identifier: GPL-3.0-or-later
//! Eye editor. Preview and export use the same artwork coordinates.
use super::*;
use clickling_core::eyes::{self, Eye, Eyes, HEADS, KEY, Pictures, Sprite};
use egui::{DragValue, Rect, pos2, vec2};
use tiny_skia::Pixmap;

const POSES: [&str; 5] = ["Normal", "Pressed", "Blink", "Petted", "Lifted"];
const LAYERS: [&str; 3] = ["Sclera", "Pupil", "Overlay"];

#[derive(Default)]
pub(super) struct Editor {
    id: String,
    selected: usize,
    layer: usize,
    edit_center: bool,
    test: bool,
    gaze: crate::eyes::Gaze,
    separate: bool,
    pose: usize,
    pics: Pictures,
    preview: Option<(Eyes, usize, Vec<[f32; 2]>, egui::TextureHandle)>,
}

fn sprite(e: &mut Eye, i: usize) -> &mut Sprite {
    match i {
        0 => &mut e.mask,
        1 => &mut e.pupil,
        _ => &mut e.overlay,
    }
}

fn number(ui: &mut Ui, label: &str, x: &mut f32, min: f32, max: f32) {
    ui.label(label);
    ui.add(DragValue::new(x).range(min..=max).speed(if max > 2000. { 3. } else { 0.5 }));
}

impl Editor {
    pub(super) fn clear_preview(&mut self) {
        self.pics.clear();
        self.preview = None;
        self.gaze = Default::default();
    }

    fn preview(&mut self, ui: &mut Ui, shared: &Shared, c: &Obj, rig: &mut Eyes, before: &Eyes) {
        let side = ui.available_width().clamp(1., 292.);
        let (rect, response) = ui.allocate_exact_size(vec2(side, side), egui::Sense::drag());
        let scale = side / 600.;
        let idx = self.selected;
        let centering = self.layer == 1 && self.edit_center && rig.eyes[idx].tracking_center.is_some();
        if response.dragged() && !self.test {
            let d = response.drag_delta() / scale;
            let (x, y) = position(&mut rig.eyes[idx], self.layer, centering);
            *x = (*x + d.x).clamp(-600., 1200.);
            *y = (*y + d.y).clamp(-600., 1200.);
            if !self.separate {
                sync_shared(before, rig, idx, self.layer);
            }
        }
        // A 600 px example pet lets the artist test the same range,
        // easing, delay, and inactivity settings as the desktop character.
        let now = crate::app::now();
        self.gaze.cursor = response.hover_pos().map(|p| {
            let q = (p - rect.min) / scale;
            [q.x, q.y]
        });
        self.gaze.step(
            rig,
            now,
            [0.; 2],
            crate::gfx::Affine::IDENTITY,
            !self.test || crate::app::reduce_motion(),
        );
        if self.gaze.moving {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(16));
        } else if self.gaze.deadline.is_finite() {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64((self.gaze.deadline - now).max(0.)));
        }
        if centering && !self.test {
            // Show the neutral points of travel while placing a center.
            for (offset, eye) in self.gaze.offsets.iter_mut().zip(&rig.eyes) {
                *offset = eye.center_offset();
            }
        }
        let offsets = &self.gaze.offsets;
        let head = HEADS[self.pose];
        if self
            .preview
            .as_ref()
            .is_none_or(|(last, pose, d, _)| last != rig || *pose != self.pose || d != offsets)
        {
            let mut out = Pixmap::new(360, 360).unwrap();
            if !self.pics.contains_key(head)
                && let Some(pic) = shared.store.slot_image(&self.id, c, head).and_then(|b| eyes::picture(&b))
            {
                self.pics.retain(|k, _| !HEADS.contains(&k.as_str()));
                self.pics.insert(head.into(), pic);
            }
            if let Some(pic) = self.pics.get(head) {
                let s = 360. / pic.width().max(pic.height()) as f32;
                let x = (360. - pic.width() as f32 * s) / 2.;
                let y = 360. - pic.height() as f32 * s;
                let paint = tiny_skia::PixmapPaint {
                    quality: tiny_skia::FilterQuality::Bilinear,
                    ..Default::default()
                };
                out.draw_pixmap(0, 0, pic.as_ref(), &paint, tiny_skia::Transform::from_row(s, 0., 0., s, x, y), None);
            }
            for file in rig.files() {
                if !self.pics.contains_key(file)
                    && let Some(p) = shared.store.read_file(&self.id, file).and_then(|b| eyes::picture(&b))
                {
                    self.pics.insert(file.into(), p);
                }
            }
            eyes::composite(&mut out, &self.pics, rig, self.pose, offsets);
            let img = egui::ColorImage::from_rgba_premultiplied([360, 360], out.data());
            self.preview = Some((
                rig.clone(),
                self.pose,
                offsets.clone(),
                ui.ctx().load_texture("eye-preview", img, egui::TextureOptions::LINEAR),
            ));
        }
        let paint = ui.painter();
        paint.rect_filled(rect, 6., ui.visuals().extreme_bg_color);
        paint.image(
            self.preview.as_ref().unwrap().3.id(),
            rect,
            Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
            Color32::WHITE,
        );
        let e = &rig.eyes[idx];
        if !self.test && e.poses[self.pose] {
            let [x, y] = e.center();
            let origin = rect.min + vec2(x, y) * scale;
            let tint = Color32::from_rgb(255, 148, 60);
            paint.circle_filled(origin, 2., tint);
            paint.add(egui::epaint::EllipseShape::stroke(
                origin,
                vec2(e.travel[0], e.travel[1]) * scale,
                (1., tint),
            ));
        }
        if !self.pics.contains_key(head) {
            ui.weak("This pose has no head picture.");
        } else if self.test {
            ui.weak("Move here to test a 600 px character.");
        } else if centering {
            ui.weak("Drag to place the tracking center.");
        } else if self.layer == 1 && e.tracking_center.is_some() {
            ui.weak("Drag to set rest. Orange shows pupil travel.");
        } else {
            ui.weak(format!("Drag to place the {}.", LAYERS[self.layer].to_lowercase()));
        }
    }
}

fn position(e: &mut Eye, layer: usize, edit_center: bool) -> (&mut f32, &mut f32) {
    if layer == 1 && edit_center {
        let [x, y] = e.tracking_center.get_or_insert([e.pupil.x, e.pupil.y]);
        return (x, y);
    }
    let s = sprite(e, layer);
    (&mut s.x, &mut s.y)
}

fn set(st: &mut Studio, shared: &Shared, pets: &[PetRef], id: &str, rig: &Eyes) {
    let value = if rig.eyes.is_empty() {
        Value::Null
    } else {
        serde_json::to_value(rig).unwrap()
    };
    st.set(shared, pets, id, KEY, value);
}

// Center a new pupil on the visible part of a full-canvas mask.
fn center(pic: &Pixmap, s: &Sprite) -> [f32; 2] {
    let (w, h) = (pic.width(), pic.height());
    let (mut l, mut t, mut r, mut b) = (w, h, 0, 0);
    for (i, p) in pic.pixels().iter().enumerate() {
        if p.alpha() > 0 {
            let (x, y) = (i as u32 % w, i as u32 / w);
            l = l.min(x);
            t = t.min(y);
            r = r.max(x + 1);
            b = b.max(y + 1);
        }
    }
    crate::gfx::Affine(s.matrix([0.; 2])).apply([(l + r) as f32 / (2. * w as f32), (t + b) as f32 / (2. * h as f32)])
}

// Identical masks (or overlays) on a mirrored pair are one shared
// picture. Keep them aligned while dragging unless the artist opts out.
fn sync_shared(before: &Eyes, rig: &mut Eyes, index: usize, layer: usize) {
    if before.eyes.len() != rig.eyes.len() || index >= rig.eyes.len() || layer == 1 {
        return;
    }
    let old = &before.eyes[index];
    let changed = rig.eyes[index].clone();
    if old == &changed {
        return;
    }
    for (i, e) in rig.eyes.iter_mut().enumerate() {
        if i == index {
            continue;
        }
        if layer == 0 && !old.mask.file.is_empty() && e.mask == old.mask {
            e.mask = changed.mask.clone();
            e.invisible_mask = changed.invisible_mask;
        }
        if layer == 2 && !old.overlay.file.is_empty() && e.overlay == old.overlay {
            e.overlay = changed.overlay.clone();
        }
    }
}

fn load(st: &mut Studio, id: String, index: usize, layer: usize) {
    st.ask(
        Ask::Open(&[("PNG pictures", &["png"])]),
        move |st, shared, _, pets, path, actions| {
            let c = st.draft(shared, &id);
            let Some(mut rig) = Eyes::parse(c) else { return };
            if c.get("editLocked") == Some(&Value::Bool(true)) {
                return;
            }
            let before = rig.clone();
            let Some(e) = rig.eyes.get_mut(index) else { return };
            if std::fs::metadata(&path).is_ok_and(|m| m.len() > clickling_core::store::MAX_IMG as u64) {
                st.flash("Choose a PNG up to 8 MB.", false);
                return;
            }
            let Ok(b) = std::fs::read(&path) else {
                st.flash("Couldn't read the picture.", false);
                return;
            };
            let Some(pic) = eyes::picture(&b).filter(|_| clickling_core::store::sniff_mime(&b) == "image/png") else {
                st.flash("Choose a PNG up to 4096 × 4096 and 8 MB.", false);
                return;
            };
            let sealed = c.get("protected") == Some(&Value::Bool(true));
            let file = match eyes::save_picture(&shared.store, &id, &b, sealed) {
                Ok(name) => name,
                Err(err) => {
                    st.flash(format!("Couldn't save the picture. {err}"), false);
                    return;
                }
            };
            let s = sprite(e, layer);
            if s.file.is_empty() {
                let k = 600. / (pic.width().max(pic.height()) as f32).max(600.);
                s.w = pic.width() as f32 * k;
                s.h = pic.height() as f32 * k;
                if pic.width() == pic.height() && pic.width() >= 600 {
                    s.x = 300.;
                    s.y = 300.;
                }
            }
            s.file = file;
            if layer == 0 && e.pupil.file.is_empty() {
                [e.pupil.x, e.pupil.y] = center(&pic, &e.mask);
            }
            if !st.eye_editor.separate {
                sync_shared(&before, &mut rig, index, layer);
            }
            set(st, shared, pets, &id, &rig);
            st.flush(shared);
            st.eye_editor.clear_preview();
            actions.push(Action::ReloadChar(id));
        },
    );
}

#[allow(clippy::too_many_arguments)]
pub(super) fn tab(ui: &mut Ui, st: &mut Studio, shared: &Arc<Shared>, state: &mut State, pets: &[PetRef], id: &str, c: &Obj, locked: bool, actions: &mut Vec<Action>) {
    if crate::platform::wayland_session() {
        ui.label("On Wayland, cursor tracking requires KDE Plasma 6 and the optional Clickling Eyes KWin script. Install and enable it manually.");
        ui.weak("In the Clickling repository, see packaging/linux/clickling-eyes. In System Settings, open KWin Scripts and choose Install from File.");
        #[cfg(target_os = "linux")]
        if let Some(err) = &shared.gaze.lock().unwrap().error {
            ui.colored_label(ui.visuals().warn_fg_color, err);
        }
    }
    if state.prefs.ui.reduce_motion {
        ui.weak("Reduce motion keeps eyes at rest.");
    }
    let mut rig = Eyes::parse(c).unwrap_or_default();
    let before = rig.clone();
    if rig.eyes.is_empty() {
        ui.label("Start with a head without painted eyes. Add a sclera to clip a moving pupil, then choose which expressions show it.");
        if !state.sproutling_eyes.as_deref().is_some_and(|id| shared.store.exists(id))
            && ui.button("Restore Sproutling (eyes)").clicked()
        {
            st.flush(shared);
            match crate::defaults::add_eyes(&shared.store) {
                Ok(new) => {
                    state.sproutling_eyes = Some(new.clone());
                    actions.push(Action::Save);
                    st.cur = new;
                    st.flash("Choose Sproutling (eyes) on the Desktop tab.", true);
                }
                Err(err) => st.flash(err.to_string(), false),
            }
            return;
        }
    }
    let ed = &mut st.eye_editor;
    if ed.id != id {
        *ed = Editor {
            id: id.into(),
            ..Default::default()
        };
    }
    let mut choose = false;
    let mut link = None;
    ui.add_enabled_ui(!locked, |ui| {
        ui.horizontal_wrapped(|ui| {
            for i in 0..rig.eyes.len() {
                ui.selectable_value(&mut ed.selected, i, format!("Eye {}", i + 1));
            }
            if rig.eyes.len() < 64 && ui.button("+ Add eye").clicked() {
                ed.selected = rig.eyes.len();
                ed.layer = 0;
                rig.eyes.push(Eye::default());
            }
            if !rig.eyes.is_empty() {
                ed.selected = ed.selected.min(rig.eyes.len() - 1);
                if rig.eyes.len() < 64 && ui.button("Mirror").on_hover_text("Copy and mirror all three layers").clicked() {
                    rig.eyes.push(rig.eyes[ed.selected].mirrored(false));
                    ed.selected = rig.eyes.len() - 1;
                }
                if rig.eyes.len() < 64
                    && ui
                        .button("Mirror pupil")
                        .on_hover_text("Reuse one sclera and overlay for both eyes")
                        .clicked()
                {
                    rig.eyes.push(rig.eyes[ed.selected].mirrored(true));
                    ed.selected = rig.eyes.len() - 1;
                }
                if ui.button("Remove eye").clicked() {
                    rig.eyes.remove(ed.selected);
                    ed.selected = ed.selected.saturating_sub(1);
                    ed.clear_preview();
                }
            }
        });
        if rig.eyes.is_empty() {
            return;
        }
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            ui.horizontal_wrapped(|ui| {
                egui::ComboBox::from_id_salt("eye-pose")
                    .selected_text(POSES[ed.pose])
                    .show_ui(ui, |ui| {
                        for (i, label) in POSES.iter().enumerate() {
                            ui.selectable_value(&mut ed.pose, i, *label);
                        }
                    });
                if ui.checkbox(&mut ed.test, "Test gaze").changed() {
                    ed.gaze = Default::default();
                }
            });
            ed.preview(ui, shared, c, &mut rig, &before);
            let ui = &mut cols[1];
            let selected = &rig.eyes[ed.selected];
            let shared_sclera = !selected.mask.file.is_empty() && rig.eyes.iter().filter(|e| e.mask == selected.mask).count() > 1;
            let shared_overlay = !selected.overlay.file.is_empty() && rig.eyes.iter().filter(|e| e.overlay == selected.overlay).count() > 1;
            let e = &mut rig.eyes[ed.selected];
            ui.horizontal_wrapped(|ui| {
                for (i, label) in LAYERS.iter().enumerate() {
                    ui.selectable_value(&mut ed.layer, i, *label);
                }
            });
            if ed.layer == 0 && shared_sclera || ed.layer == 2 && shared_overlay {
                ui.checkbox(&mut ed.separate, "Edit this eye separately");
            }
            if !ed.separate {
                link = Some((ed.selected, ed.layer));
            }
            let mut cleared = false;
            let s = sprite(e, ed.layer);
            ui.horizontal_wrapped(|ui| {
                choose = ui.button(if s.file.is_empty() { "Choose PNG…" } else { "Replace PNG…" }).clicked();
                if !s.file.is_empty() {
                    if ui.button("Match canvas").clicked() {
                        *s = Sprite {
                            file: s.file.clone(),
                            ..Default::default()
                        };
                    }
                    if ui.button("Clear").clicked() {
                        *s = Sprite::default();
                        cleared = true;
                    }
                }
            });
            let has_image = !s.file.is_empty();
            if cleared && ed.layer == 1 {
                e.tracking_center = None;
            }
            if has_image {
                if ed.layer == 1 {
                    let mut independent = e.tracking_center.is_some();
                    if ui.checkbox(&mut independent, "Separate tracking center")
                        .on_hover_text("Keep a different resting expression when the cursor leaves the tracking radius.")
                        .changed()
                    {
                        e.tracking_center = independent.then_some([e.pupil.x, e.pupil.y]);
                        ed.edit_center = independent;
                    }
                    if independent {
                        ui.horizontal_wrapped(|ui| {
                            ui.selectable_value(&mut ed.edit_center, false, "Rest");
                            ui.selectable_value(&mut ed.edit_center, true, "Tracking center");
                        });
                    }
                }
                let centering = ed.edit_center && e.tracking_center.is_some();
                let (x, y) = position(e, ed.layer, centering);
                ui.horizontal_wrapped(|ui| {
                    number(ui, "X", x, -600., 1200.);
                    number(ui, "Y", y, -600., 1200.);
                });
                let s = sprite(e, ed.layer);
                ui.horizontal_wrapped(|ui| {
                    number(ui, "Width", &mut s.w, 0.1, 1800.);
                    number(ui, "Height", &mut s.h, 0.1, 1800.);
                });
                ui.horizontal_wrapped(|ui| {
                    number(ui, "Angle °", &mut s.angle, -360., 360.);
                    ui.checkbox(&mut s.flip, "Flip");
                });
            }
            if ed.layer == 0 {
                ui.checkbox(&mut e.invisible_mask, "Use only as a mask");
            }
            ui.separator();
            ui.strong("Pupil travel");
            ui.horizontal_wrapped(|ui| {
                number(ui, "Horizontal", &mut e.travel[0], 0., 600.);
                number(ui, "Vertical", &mut e.travel[1], 0., 600.);
            });
            ui.strong("Show on");
            ui.horizontal_wrapped(|ui| {
                for (v, name) in e.poses.iter_mut().zip(POSES) {
                    ui.checkbox(v, name);
                }
            });
            if e.pupil.file.is_empty() {
                ui.weak("Choose a pupil to enable tracking.");
            }
        });
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut rig.follow, "Follow the cursor");
            ui.add_enabled(
                rig.follow,
                egui::Slider::new(&mut rig.convergence, 0.0..=100.0)
                    .step_by(1.)
                    .suffix("%")
                    .text("Convergence strength"),
            )
            .on_hover_text("How far the pupils turn inward when the cursor is between the eyes. Applies to all eyes.");
        });
        ui.add_enabled_ui(rig.follow, |ui| {
            ui.horizontal_wrapped(|ui| {
                number(ui, "Radius (px)", &mut rig.radius, 0., 100000.);
                ui.weak("0 = unlimited");
                number(ui, "Full travel at (px)", &mut rig.full_travel, 1., 100000.);
            });
            ui.horizontal_wrapped(|ui| {
                number(ui, "Follow (ms)", &mut rig.follow_ms, 0., 5000.);
                number(ui, "Return delay (ms)", &mut rig.delay_ms, 0., 60000.);
                number(ui, "Return (ms)", &mut rig.return_ms, 0., 5000.);
            });
            ui.horizontal_wrapped(|ui| {
                number(ui, "Rest after inactivity (ms)", &mut rig.idle_ms, 0., 600000.);
                ui.weak("0 = stay focused").on_hover_text("After inactivity, move the cursor 32 px from where it stopped to wake the eyes.");
            });
        });
    });
    if choose {
        let (i, l) = (ed.selected, ed.layer);
        load(st, id.into(), i, l);
    }
    if let Some((i, l)) = link {
        sync_shared(&before, &mut rig, i, l);
    }
    if before != rig {
        ui.ctx().request_repaint();
        set(st, shared, pets, id, &rig);
        for p in pets {
            let p = p.lock().unwrap();
            if p.cfg.char_id == id {
                ui.ctx().request_repaint_of(p.vid);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editing_the_center_does_not_move_the_resting_pupil_or_shared_mask() {
        let mut eye = Eye::default();
        eye.tracking_center = Some([262., 240.]);
        let (x, y) = position(&mut eye, 1, true);
        *x += 3.;
        *y -= 2.;
        assert_eq!(eye.center(), [265., 238.]);
        assert_eq!(eye.pupil, Sprite::default());
        let (x, _) = position(&mut eye, 1, false);
        *x = 268.;
        assert_eq!(eye.center(), [265., 238.]);
        assert_eq!(eye.pupil.x, 268.);
        assert_eq!(eye.mask, Sprite::default());
    }

    #[test]
    fn shared_sclera_tracks_edits_without_moving_pupils() {
        let mut left = Eye::default();
        left.mask.file = "eye_mask.png".into();
        left.pupil.x = 262.;
        let before = Eyes {
            eyes: vec![left.clone(), left.mirrored(true)],
            ..Default::default()
        };
        let mut after = before.clone();
        after.eyes[0].mask.y = 240.;
        sync_shared(&before, &mut after, 0, 0);
        assert_eq!(after.eyes[0].mask, after.eyes[1].mask);
        assert_eq!(after.eyes[1].pupil.x, 338.);
        let mut separate = before.clone();
        separate.eyes[1].mask.x = 400.;
        separate.eyes[0].mask.y = 240.;
        sync_shared(&before, &mut separate, 0, 0);
        assert_eq!(separate.eyes[1].mask.y, 300.);
    }

    #[test]
    fn trimmed_mask_and_canvas_share_a_rest_point() {
        let mut full = Pixmap::new(600, 600).unwrap();
        full.fill_rect(
            tiny_skia::Rect::from_xywh(240., 208., 120., 64.).unwrap(),
            &Default::default(),
            tiny_skia::Transform::identity(),
            None,
        );
        let mut cropped = Pixmap::new(120, 64).unwrap();
        cropped.fill(tiny_skia::Color::WHITE);
        let s = Sprite {
            w: 120.,
            h: 64.,
            y: 240.,
            ..Default::default()
        };
        assert_eq!(center(&full, &Sprite::default()), [300., 240.]);
        assert_eq!(center(&cropped, &s), [300., 240.]);
    }
}
