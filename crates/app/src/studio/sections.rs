// SPDX-License-Identifier: GPL-3.0-or-later
//! Character studio sections: motion, pats, parts (rig, stacking, dolls),
//! bubble styles, extra click sounds and credits. Every control writes the
//! same keys and value ranges the character loader keeps, so characters
//! stay readable by the original editor.

use super::{
    At, BUBBLE_TOP, BREATH, CREDITS, DOLL_HOP, DOLL_MAIN, DOLL_SHADOW, F, Field, PARTICLES, PAT_COLOR_MODE, PAT_CUT, PAT_EDGE, PAT_FILL, PAT_FOLLOW, PAT_GLOW,
    PAT_HEAD, PAT_LINE, PAT_LINE_COLOR, PATS, PICKUP, PRESS, PetRef, REACT_AMP, REACT_CUSTOM, REACT_FAST, REACT_GAP, REACT_STYLE, REACT_TIME, RIG_COMMON, Studio,
    field_ui, form, form_at, hex6, num_json,
};
use crate::app::{Action, Shared};
use crate::bubble;
use clickling_core::js::Obj;
use clickling_core::model;
use egui::{Color32, Ui};
use serde_json::{Value, json};
use std::sync::Arc;

fn section(ui: &mut Ui, title: &str, open: bool, add: impl FnOnce(&mut Ui)) {
    egui::CollapsingHeader::new(title).default_open(open).show(ui, add);
}

fn s<'a>(c: &'a Obj, k: &str) -> &'a str {
    c.get(k).and_then(Value::as_str).unwrap_or("")
}

fn strs(c: &Obj, k: &str) -> Vec<String> {
    c.get(k).and_then(Value::as_array).map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default()
}

const AMBER: Color32 = Color32::from_rgb(0xe0, 0xb0, 0x40);
const RED: Color32 = Color32::from_rgb(0xe0, 0x60, 0x60);

// ---------------------------------------------------------------------------
// Motion
// ---------------------------------------------------------------------------

pub(super) fn motion_tab(ui: &mut Ui, st: &mut Studio, shared: &Arc<Shared>, pets: &[PetRef], id: &str, c: &Obj, locked: bool) {
    section(ui, "Pressing", true, |ui| form(ui, st, shared, pets, id, c, PRESS, locked));
    section(ui, "Breathing and blinking", true, |ui| form(ui, st, shared, pets, id, c, BREATH, locked));
    section(ui, "Pickup and drop", true, |ui| {
        form(ui, st, shared, pets, id, c, PICKUP, locked);
        ui.add_space(6.0);
        lift_parts(ui, st, shared, pets, id, c, locked);
    });
    section(ui, "Music and typing", false, |ui| {
        ui.weak("How the character moves to music beats and to typing (turned on under Music · Typing).");
        ui.columns(2, |cols| {
            cols[0].strong("Music beat");
            reaction(&mut cols[0], st, shared, pets, id, c, locked, "beatMotion");
            cols[1].strong("Typing");
            reaction(&mut cols[1], st, shared, pets, id, c, locked, "keyMotion");
        });
    });
}

#[allow(clippy::too_many_arguments)]
fn reaction(ui: &mut Ui, st: &mut Studio, shared: &Arc<Shared>, pets: &[PetRef], id: &str, c: &Obj, locked: bool, obj: &str) {
    let key = obj == "keyMotion";
    let m = c.get(obj).and_then(Value::as_object).cloned().unwrap_or_default();
    let style = s(&m, "style");
    let style = if style.is_empty() { if key { "bob" } else { "nod" } } else { style };
    let at = At::In(obj);
    form_at(ui, st, shared, pets, id, c, REACT_STYLE, locked, at);
    form_at(ui, st, shared, pets, id, c, if style == "custom" { REACT_CUSTOM } else { REACT_AMP }, locked, at);
    form_at(ui, st, shared, pets, id, c, REACT_TIME, locked, at);
    if key {
        form_at(ui, st, shared, pets, id, c, REACT_FAST, locked, at);
        if matches!(s(&m, "fast"), "" | "cap") {
            form_at(ui, st, shared, pets, id, c, REACT_GAP, locked, at);
        }
    }
}

/// What a `partOrder` token is.
enum Tok<'a> {
    Rig { kind: &'a str, name: String },
    Layer(&'a str),
    Doll(usize),
    Other,
}

fn tok<'a>(c: &'a Obj, t: &'a str) -> Tok<'a> {
    if let Some(k) = t.strip_prefix("L:") {
        return Tok::Layer(k);
    }
    if let Some(i) = crate::dolls::TOKENS.iter().position(|x| *x == t) {
        return Tok::Doll(i);
    }
    for p in c.get("rig").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]) {
        if p["id"].as_str() == Some(t) {
            let kind = p["kind"].as_str().unwrap_or("");
            let name = p["s"]["name"].as_str().filter(|s| !s.is_empty()).unwrap_or(kind);
            return Tok::Rig { kind, name: format!("{name} ({t})") };
        }
    }
    Tok::Other
}

fn tok_name(c: &Obj, t: &str) -> String {
    match (t, tok(c, t)) {
        ("body", _) => "Body".into(),
        ("head", _) => "Head".into(),
        ("hair", _) => "Hair marker".into(),
        ("front", _) => "Front marker".into(),
        (_, Tok::Rig { name, .. }) => name,
        (_, Tok::Layer(k)) => match k {
            "back" => "Back hair".into(),
            "side" => "Side hair".into(),
            k => format!("Extra {}", k.trim_start_matches("ex")),
        },
        (_, Tok::Doll(i)) => {
            let n = s(c, &format!("{}Name", crate::dolls::PREFIXES[i]));
            if n.is_empty() { format!("Doll {}", i + 1) } else { format!("Doll {} · {n}", i + 1) }
        }
        (t, Tok::Other) => t.into(),
    }
}

fn has_pic(c: &Obj, slot: &str) -> bool {
    !s(c, slot).is_empty()
}

/// Parts that lifting can change: rig parts, layers and dolls with pictures.
fn lift_tokens(c: &Obj) -> Vec<String> {
    let mut v: Vec<String> = c.get("rig").and_then(Value::as_array).map(|a| a.iter().filter_map(|p| p["id"].as_str().map(String::from)).collect()).unwrap_or_default();
    v.extend(clickling_core::rig::layer_keys(c).iter().map(|l| format!("L:{}", l.key)));
    for (i, p) in crate::dolls::PREFIXES.iter().enumerate() {
        if has_pic(c, p) {
            v.push(crate::dolls::TOKENS[i].into());
        }
    }
    v
}

#[allow(clippy::too_many_arguments)]
fn lift_parts(ui: &mut Ui, st: &mut Studio, shared: &Arc<Shared>, pets: &[PetRef], id: &str, c: &Obj, locked: bool) {
    let toks = lift_tokens(c);
    if toks.is_empty() {
        ui.weak("Per-part pickup settings show up here once the character has rig parts, hair or extra layers, or dolls.");
        return;
    }
    if !toks.contains(&st.lift_part) {
        st.lift_part = toks[0].clone();
    }
    let t = st.lift_part.clone();
    ui.horizontal(|ui| {
        ui.strong("Each part while held");
        egui::ComboBox::from_id_salt("lift-part").selected_text(tok_name(c, &t)).show_ui(ui, |ui| {
            for x in &toks {
                ui.selectable_value(&mut st.lift_part, x.clone(), tok_name(c, x));
            }
        });
    });
    let hide = strs(c, "liftHide");
    let only = strs(c, "liftOnly");
    let set_list = |st: &mut Studio, k: &str, on: bool| {
        let mut v = strs(st.draft(shared, id), k);
        v.retain(|x| *x != t);
        if on {
            v.push(t.clone());
        }
        st.set(shared, pets, id, k, json!(v));
    };
    // liftAmt / liftAux values, 0–100 (50 or 100 when unset).
    let amt = c.get("liftAmt").and_then(|m| m.get(&t)).and_then(Value::as_f64);
    let aux = |k: &str| c.get("liftAux").and_then(|m| m.get(&t)).and_then(|x| x.get(k)).and_then(Value::as_f64);
    let kind = tok(c, &t);
    ui.add_enabled_ui(!locked, |ui| {
        egui::Grid::new(("lift", &t)).num_columns(2).min_col_width(super::LABEL_W).spacing([16.0, 6.0]).show(ui, |ui| {
            ui.label("Shown").on_hover_text("Only while held needs Swing when dragged on.");
            let cur = if hide.contains(&t) { 1 } else if only.contains(&t) { 2 } else { 0 };
            let mut pick = cur;
            let names = ["Always", "Hidden while held", "Only while held"];
            egui::ComboBox::from_id_salt(("lift-show", &t)).selected_text(names[cur]).show_ui(ui, |ui| {
                for (i, n) in names.iter().enumerate() {
                    ui.selectable_value(&mut pick, i, *n);
                }
            });
            if pick != cur {
                set_list(st, "liftHide", pick == 1);
                set_list(st, "liftOnly", pick == 2);
            }
            ui.end_row();
            match &kind {
                Tok::Rig { kind, .. } => {
                    ui.label("Keep still");
                    let mut b = strs(c, "liftStill").contains(&t);
                    if ui.checkbox(&mut b, "").changed() {
                        set_list(st, "liftStill", b);
                    }
                    ui.end_row();
                    if *kind == "ear" {
                        ui.label("Droops sadly");
                        let mut b = strs(c, "liftSad").contains(&t);
                        if ui.checkbox(&mut b, "").changed() {
                            set_list(st, "liftSad", b);
                        }
                        ui.end_row();
                    }
                    ui.label("Swing").on_hover_text("How much the part swings while held. 50 is normal.");
                    let mut v = amt.unwrap_or(50.0);
                    if ui.add(egui::Slider::new(&mut v, 0.0..=100.0).step_by(1.0).fixed_decimals(0)).changed() {
                        let mut m = st.draft(shared, id).get("liftAmt").and_then(Value::as_object).cloned().unwrap_or_default();
                        m.insert(t.clone(), num_json(v));
                        st.set(shared, pets, id, "liftAmt", Value::Object(m));
                    }
                    ui.end_row();
                    for (k, label, d, help) in [("drop", "Droop", 50.0, "How far the part hangs down while held. 50 is normal."), ("spd", "Settle speed", 50.0, "How fast the part settles. 50 is normal.")] {
                        ui.label(label).on_hover_text(help);
                        let mut v = aux(k).unwrap_or(d);
                        if ui.add(egui::Slider::new(&mut v, 0.0..=100.0).step_by(1.0).fixed_decimals(0)).changed() {
                            set_aux(st, shared, pets, id, &t, k, v);
                        }
                        ui.end_row();
                    }
                }
                Tok::Layer(_) => {
                    ui.label("Follows the swing %").on_hover_text("100 swings with the body; lower stays more upright.");
                    let mut v = aux("fol").unwrap_or(100.0);
                    if ui.add(egui::Slider::new(&mut v, 0.0..=100.0).step_by(1.0).fixed_decimals(0)).changed() {
                        set_aux(st, shared, pets, id, &t, "fol", v);
                    }
                    ui.end_row();
                }
                _ => {}
            }
        });
    });
}

fn set_aux(st: &mut Studio, shared: &Arc<Shared>, pets: &[PetRef], id: &str, t: &str, k: &str, v: f64) {
    let mut m = st.draft(shared, id).get("liftAux").and_then(Value::as_object).cloned().unwrap_or_default();
    let mut e = m.get(t).and_then(Value::as_object).cloned().unwrap_or_default();
    e.insert(k.into(), num_json(v));
    m.insert(t.into(), Value::Object(e));
    st.set(shared, pets, id, "liftAux", Value::Object(m));
}

// ---------------------------------------------------------------------------
// Pats
// ---------------------------------------------------------------------------

const KIND_COLORS: [(&str, &str); 6] = [("heart", "Hearts"), ("note", "Notes"), ("sparkle", "Sparkles"), ("anger", "Anger"), ("sweat", "Sweat"), ("sleepy", "Sleepy")];

pub(super) fn pats_tab(ui: &mut Ui, st: &mut Studio, shared: &Arc<Shared>, pets: &[PetRef], id: &str, c: &Obj, locked: bool) {
    section(ui, "Head pats", true, |ui| {
        form(ui, st, shared, pets, id, c, PATS, locked);
        if s(c, "petArea") == "head" {
            form(ui, st, shared, pets, id, c, PAT_CUT, locked);
        }
        form(ui, st, shared, pets, id, c, PAT_HEAD, locked);
    });
    section(ui, "Particles", true, |ui| {
        form(ui, st, shared, pets, id, c, PARTICLES, locked);
        ui.weak("Pat pictures 1–3 are set under Pictures → Pat pictures.");
    });
    let mode = match s(c, "petColorMode") {
        "" => "one",
        m => m,
    };
    section(ui, "Colors", true, |ui| {
        form(ui, st, shared, pets, id, c, PAT_COLOR_MODE, locked);
        if mode == "one" || mode == "each" {
            form(ui, st, shared, pets, id, c, PAT_FILL, locked);
        }
        if mode == "each" {
            ui.weak("Kinds left unset use the particle color.");
            let kc = c.get("petKindColors").and_then(Value::as_object).cloned().unwrap_or_default();
            let fill = bubble::color(s(c, "petFill")).unwrap_or(Color32::WHITE);
            let mut next: Option<Obj> = None;
            ui.add_enabled_ui(!locked, |ui| {
                egui::Grid::new("kind-colors").num_columns(3).min_col_width(super::LABEL_W).spacing([16.0, 6.0]).show(ui, |ui| {
                    for (k, label) in KIND_COLORS {
                        ui.label(label);
                        let own = kc.get(k).and_then(Value::as_str).and_then(bubble::color);
                        let mut col = own.unwrap_or(fill);
                        if ui.color_edit_button_srgba(&mut col).changed() {
                            let mut m = next.take().unwrap_or_else(|| kc.clone());
                            m.insert(k.into(), hex6(col).into());
                            next = Some(m);
                        }
                        if own.is_some() && ui.small_button("↺").on_hover_text("Use the particle color").clicked() {
                            let mut m = next.take().unwrap_or_else(|| kc.clone());
                            m.shift_remove(k);
                            next = Some(m);
                        }
                        ui.end_row();
                    }
                });
            });
            if let Some(m) = next {
                st.set(shared, pets, id, "petKindColors", Value::Object(m));
            }
        }
    });
    section(ui, "Edge", true, |ui| {
        form(ui, st, shared, pets, id, c, PAT_EDGE, locked);
        match s(c, "petEdge") {
            "line" => {
                form(ui, st, shared, pets, id, c, PAT_LINE, locked);
                if mode != "one" {
                    form(ui, st, shared, pets, id, c, PAT_FOLLOW, locked);
                }
                if mode == "one" || c.get("petLineFollow") != Some(&Value::Bool(true)) {
                    form(ui, st, shared, pets, id, c, PAT_LINE_COLOR, locked);
                }
            }
            "none" => {}
            _ => form(ui, st, shared, pets, id, c, PAT_GLOW, locked),
        }
    });
}

// ---------------------------------------------------------------------------
// Parts: rig settings, stacking, head-top dolls
// ---------------------------------------------------------------------------

pub(super) fn parts_sections(ui: &mut Ui, st: &mut Studio, shared: &Arc<Shared>, pets: &[PetRef], id: &str, c: &Obj, locked: bool) {
    let has_rig = c.get("rig").and_then(Value::as_array).is_some_and(|a| !a.is_empty());
    if has_rig {
        section(ui, "Rig settings", false, |ui| form_at(ui, st, shared, pets, id, c, RIG_COMMON, locked, At::In("rigCommon")));
    }
    section(ui, "Stacking and layer placement", false, |ui| stacking(ui, st, shared, pets, id, c, locked));
    section(ui, "Head-top dolls", true, |ui| dolls(ui, st, shared, pets, id, c, locked));
}

#[allow(clippy::too_many_arguments)]
fn stacking(ui: &mut Ui, st: &mut Studio, shared: &Arc<Shared>, pets: &[PetRef], id: &str, c: &Obj, locked: bool) {
    let mut order = strs(c, "partOrder");
    for (i, t) in crate::dolls::TOKENS.iter().enumerate() {
        if has_pic(c, crate::dolls::PREFIXES[i]) && !order.iter().any(|x| x == t) {
            order.push(t.to_string());
        }
    }
    ui.weak("Drawn from the top of the list down: lower rows cover higher ones. Hair and extra layers can follow the head or stay put, and be nudged.");
    let mut moved: Option<(usize, usize)> = None;
    ui.add_enabled_ui(!locked, |ui| {
        egui::Grid::new("stack").num_columns(3).spacing([12.0, 4.0]).show(ui, |ui| {
            let n = order.len();
            // The loader keeps the head in front of the body.
            let ok = |a: usize, b: usize| !(order[a] == "head" && order[b] == "body" || order[a] == "body" && order[b] == "head");
            for (i, t) in order.iter().enumerate() {
                ui.horizontal(|ui| {
                    if ui.add_enabled(i > 0 && ok(i, i - 1), egui::Button::new("▲").small()).on_hover_text("Further back").clicked() {
                        moved = Some((i, i - 1));
                    }
                    if ui.add_enabled(i + 1 < n && ok(i, i + 1), egui::Button::new("▼").small()).on_hover_text("Further forward").clicked() {
                        moved = Some((i, i + 1));
                    }
                });
                ui.label(tok_name(c, t));
                if let Tok::Layer(k) = tok(c, t) {
                    ui.horizontal(|ui| {
                        let mk = format!("{k}Move");
                        let mv = c.get(&mk).and_then(Value::as_str).unwrap_or(if k == "back" { "fixed" } else { "head" }).to_string();
                        let mut pick = mv.clone();
                        egui::ComboBox::from_id_salt(("move", k)).width(130.0).selected_text(if mv == "head" { "Follows head" } else { "Stays with body" }).show_ui(ui, |ui| {
                            ui.selectable_value(&mut pick, "head".to_string(), "Follows head");
                            ui.selectable_value(&mut pick, "fixed".to_string(), "Stays with body");
                        });
                        if pick != mv {
                            st.set(shared, pets, id, &mk, pick.into());
                        }
                        for r in ["X", "Y"] {
                            let kk = format!("{k}{r}");
                            let mut v = c.get(&kk).and_then(Value::as_f64).unwrap_or(0.0);
                            ui.label(r);
                            if ui.add(egui::DragValue::new(&mut v).range(-400.0..=400.0).speed(1.0)).changed() {
                                st.set(shared, pets, id, &kk, json!(v.round() as i64));
                            }
                        }
                    });
                } else {
                    ui.label("");
                }
                ui.end_row();
            }
        });
    });
    if let Some((a, b)) = moved {
        order.swap(a, b);
        let at = |t: &str| order.iter().position(|x| x == t);
        // The loader keeps the head in front of the body.
        if at("body") < at("head") {
            let (body, head) = (at("body").unwrap_or(0), at("head").unwrap_or(order.len()));
            for (i, t) in order.iter().enumerate() {
                if let Some(k) = t.strip_prefix("L:") {
                    let pos = if i < body { "behindBody" } else if i < head { "behindHead" } else { "front" };
                    if s(c, &format!("{k}Pos")) != pos {
                        st.set(shared, pets, id, &format!("{k}Pos"), pos.into());
                    }
                }
            }
            st.set(shared, pets, id, "partOrder", json!(order));
        } else {
            st.flash("The head has to stay in front of the body.", false);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn dolls(ui: &mut Ui, st: &mut Studio, shared: &Arc<Shared>, pets: &[PetRef], id: &str, c: &Obj, locked: bool) {
    let label = |i: usize| {
        let p = crate::dolls::PREFIXES[i];
        let n = s(c, &format!("{p}Name"));
        let mut l = if n.is_empty() { format!("Doll {}", i + 1) } else { format!("Doll {} · {n}", i + 1) };
        if !has_pic(c, p) {
            l.push_str(" (no picture)");
        }
        l
    };
    st.doll = st.doll.min(2);
    ui.horizontal(|ui| {
        ui.label("Doll");
        egui::ComboBox::from_id_salt("doll-pick").selected_text(label(st.doll)).show_ui(ui, |ui| {
            for i in 0..3 {
                ui.selectable_value(&mut st.doll, i, label(i));
            }
        });
    });
    let p = crate::dolls::PREFIXES[st.doll];
    if !has_pic(c, p) {
        ui.weak("Add this doll's picture under Pictures → Head-top dolls first.");
    }
    let sealed = c.get(&format!("{p}Locked")) == Some(&Value::Bool(true));
    if sealed {
        ui.colored_label(AMBER, "This doll is locked by its creator.");
    }
    let locked = locked || sealed;
    form_at(ui, st, shared, pets, id, c, DOLL_MAIN, locked, At::Prefix(p));
    ui.add_space(4.0);
    ui.strong("Hopping");
    form_at(ui, st, shared, pets, id, c, DOLL_HOP, locked, At::Prefix(p));
    ui.add_space(4.0);
    ui.strong("Shadow");
    form_at(ui, st, shared, pets, id, c, DOLL_SHADOW, locked, At::Prefix(p));
    if s(c, &format!("{p}ShShape")) == "png" && !has_pic(c, &format!("{p}Sh")) {
        ui.colored_label(AMBER, "This doll has no shadow picture yet (Pictures → Head-top dolls).");
    }
}

// ---------------------------------------------------------------------------
// Sound: extra click files
// ---------------------------------------------------------------------------

pub(super) fn extra_sounds(ui: &mut Ui, st: &mut Studio, shared: &Arc<Shared>, pets: &[PetRef], id: &str, c: &Obj, locked: bool) {
    let main = s(c, "soundFile").to_string();
    let more = strs(c, "soundMore");
    let dir = shared.store.dir_of(id);
    let vol = c.get("volume").and_then(Value::as_f64).unwrap_or(0.45) as f32;
    ui.add_space(4.0);
    ui.strong("Sound files").on_hover_text("Each click plays one of these at random.");
    let mut remove = None;
    for (i, f) in std::iter::once(&main).chain(more.iter()).enumerate() {
        if f.is_empty() {
            continue;
        }
        ui.horizontal(|ui| {
            if ui.small_button("▶").clicked() {
                shared.audio.lock().unwrap().file(&dir.join(f), vol, 1.0);
            }
            ui.label(f);
            if i > 0 && ui.add_enabled(!locked, egui::Button::new("×").small()).on_hover_text("Remove this sound").clicked() {
                remove = Some(i - 1);
            }
        });
    }
    if let Some(i) = remove {
        let mut v = more.clone();
        let f = v.remove(i);
        st.set(shared, pets, id, "soundMore", json!(v));
        if model::click_sound_name_ok(&f) {
            let _ = std::fs::remove_file(dir.join(&f));
        }
    }
    if !main.is_empty() && more.len() < 4 && ui.add_enabled(!locked, egui::Button::new("Add another sound…")).clicked() {
        let id = id.to_string();
        st.ask(super::Ask::Open(&[("Sound", &["mp3", "wav", "ogg", "m4a"])]), move |st, shared, _state, pets, p, _actions| {
            let Ok(b) = std::fs::read(&p) else { return };
            if b.len() > clickling_core::store::MAX_SOUND {
                st.flash("Sound files can be up to 2 MB.", false);
                return;
            }
            let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
            if !["mp3", "wav", "ogg", "m4a"].contains(&ext.as_str()) {
                return;
            }
            let tag: String = (0..10).map(|_| (b'a' + rand::random_range(0..26u8)) as char).collect();
            let name = format!("csnd_{tag}.{ext}");
            if std::fs::write(shared.store.dir_of(&id).join(&name), &b).is_err() {
                return;
            }
            let mut v = strs(st.draft(shared, &id), "soundMore");
            v.push(name);
            st.set(shared, pets, &id, "soundMore", json!(v));
        });
    }
}

// ---------------------------------------------------------------------------
// Bubble
// ---------------------------------------------------------------------------

const STYLE_SHAPE: &[Field] = &[
    (
        "shape",
        "Shape",
        F::Pick(&[
            ("box", "Box"),
            ("hand", "Hand-drawn"),
            ("pixel", "Pixel"),
            ("caption", "Caption"),
            ("focus", "Focus"),
            ("recall", "Memory"),
            ("dark", "Dark"),
            ("dream", "Dream"),
            ("paper", "Paper"),
            ("shout", "Shout"),
        ]),
    ),
    ("radius", "Corner radius", F::Num(0.0, 28.0, 1.0)),
    ("size", "Bubble scale %", F::Num(80.0, 160.0, 1.0)),
    ("gap", "Gap", F::Num(0.0, 60.0, 1.0)),
    ("tail", "Tail", F::Bool),
    ("shadow", "Shadow", F::Bool),
];
const STYLE_COLORS: &[Field] = &[
    ("bg", "Background", F::Color),
    ("fg", "Text", F::Color),
    ("line", "Border", F::Color),
    ("grad", "Gradient", F::Bool),
];
const STYLE_GRAD: &[Field] = &[("bg2", "Gradient color", F::Color), ("gdir", "Gradient direction", F::Pick(&[("d", "Diagonal"), ("v", "Vertical"), ("h", "Horizontal")]))];
const STYLE_FRAME: &[Field] = &[("frame", "Frame", F::Pick(&[("default", "Default"), ("solid", "Solid"), ("dashed", "Dashed"), ("double", "Double"), ("none", "None")]))];
const STYLE_FRAME_LINE: &[Field] = &[("lineW", "Frame width", F::Num(1.0, 8.0, 0.5)), ("lineC", "Frame color", F::Color)];
const STYLE_TEXT: &[Field] = &[
    ("font", "Text size", F::Num(11.0, 22.0, 1.0)),
    ("weight", "Weight", F::Pick(&[("400", "Regular"), ("500", "Medium"), ("700", "Bold")])),
    ("align", "Align", F::Pick(&[("left", "Left"), ("center", "Center"), ("right", "Right")])),
];
const STYLE_ANIM: &[Field] = &[
    ("appear", "Appear", F::Pick(&[("grow", "Grow"), ("fade", "Fade"), ("pop", "Pop"), ("rise", "Rise"), ("none", "None")])),
    ("textFx", "Text effect", F::Pick(&[("none", "None"), ("type", "Typewriter"), ("blur", "Blur"), ("wave", "Wave"), ("shake", "Shake"), ("glitch", "Glitch")])),
    ("speed", "Speed", F::Num(0.3, 2.0, 0.1)),
    ("split", "Separate speeds", F::Bool),
];
const STYLE_SPEEDS: &[Field] = &[("speedA", "Appear speed", F::Num(0.3, 2.0, 0.1)), ("speedT", "Text effect speed", F::Num(0.3, 2.0, 0.1)), ("speedS", "Shape motion speed", F::Num(0.3, 2.0, 0.1))];
const STYLE_CORNERS: &[Field] = &[
    ("cUse", "Use corner pictures", F::Bool),
    ("cSize", "Corner size", F::Num(12.0, 80.0, 1.0)),
    ("cOver", "Placement", F::Pick(&[("out", "Outside"), ("half", "Half over"), ("in", "Inside")])),
    ("cPop", "Pop in", F::Bool),
    ("cLayer", "Layer", F::Pick(&[("front", "In front"), ("mid", "Under the text"), ("back", "Behind the bubble")])),
];
const STYLE_SKIN: &[Field] = &[
    ("skUse", "Use the skin picture", F::Bool),
    ("skSlice", "Slice size", F::Num(1.0, 200.0, 1.0)),
    ("skW", "Border width", F::Num(2.0, 80.0, 1.0)),
    ("skRep", "Edges", F::Pick(&[("stretch", "Stretch"), ("round", "Repeat")])),
];

/// Rows of bubble-style fields. With a `base`, `o` holds only overrides:
/// unset fields show the base value and set ones get a reset button.
fn style_rows(ui: &mut Ui, salt: &str, o: &mut Obj, base: Option<&Obj>, fields: &[Field]) -> bool {
    let mut changed = false;
    egui::Grid::new((salt, fields.as_ptr() as usize)).num_columns(3).min_col_width(super::LABEL_W).spacing([16.0, 6.0]).show(ui, |ui| {
        for (k, label, f) in fields {
            // Named styles can't change the gap.
            if base.is_some() && *k == "gap" {
                continue;
            }
            ui.label(*label);
            let own = o.get(*k).cloned();
            let cur = own.clone().or_else(|| base.and_then(|b| b.get(*k)).cloned()).unwrap_or(Value::Null);
            let v = match *k {
                // 6- or 8-digit colors: these three may be see-through.
                "bg" | "fg" | "line" => {
                    let mut col = cur.as_str().and_then(bubble::color).unwrap_or(Color32::WHITE);
                    if ui.color_edit_button_srgba(&mut col).changed() {
                        let u = col.to_srgba_unmultiplied();
                        Some(if u[3] == 255 { hex6(col) } else { format!("#{:02x}{:02x}{:02x}{:02x}", u[0], u[1], u[2], u[3]) }.into())
                    } else {
                        None
                    }
                }
                "weight" => {
                    let w = Value::String(cur.as_f64().map(|x| (x as i64).to_string()).unwrap_or("500".into()));
                    field_ui(ui, (salt, *k), &Obj::new(), f, &w).and_then(|v| v.as_str().and_then(|s| s.parse::<i64>().ok())).map(|n| json!(n))
                }
                _ => field_ui(ui, (salt, *k), &Obj::new(), f, &cur),
            };
            if let Some(v) = v {
                if ["bg", "fg", "line"].contains(k) {
                    o.insert("preset".into(), "custom".into());
                }
                o.insert(k.to_string(), v);
                changed = true;
            }
            if base.is_some() && own.is_some() {
                if ui.small_button("↺").on_hover_text("Use the default style's value").clicked() {
                    o.shift_remove(*k);
                    changed = true;
                }
            } else {
                ui.label("");
            }
            ui.end_row();
        }
    });
    changed
}

/// The whole bubble-style editor. Returns (changed, font family changed).
fn style_editor(ui: &mut Ui, salt: &str, o: &mut Obj, base: Option<&Obj>, has_font: bool) -> (bool, bool) {
    let mut changed = false;
    let get = |o: &Obj, k: &str| o.get(k).or_else(|| base.and_then(|b| b.get(k))).cloned().unwrap_or(Value::Null);
    if base.is_none() {
        ui.horizontal(|ui| {
            ui.label("Color preset");
            for (k, bg, fg, line) in bubble::PRESETS.iter().map(|p| (p.0, p.1, p.2, p.3)) {
                if ui.selectable_label(o.get("preset").and_then(Value::as_str) == Some(k), k).clicked() {
                    o.insert("preset".into(), k.into());
                    o.insert("bg".into(), bg.into());
                    o.insert("fg".into(), fg.into());
                    o.insert("line".into(), line.into());
                    changed = true;
                }
            }
        });
    }
    let sub = |ui: &mut Ui, title: &str, open: bool, add: &mut dyn FnMut(&mut Ui)| {
        egui::CollapsingHeader::new(title).id_salt((salt, title)).default_open(open).show(ui, |ui| add(ui));
    };
    sub(ui, "Colors", true, &mut |ui| {
        changed |= style_rows(ui, salt, o, base, STYLE_COLORS);
        if get(o, "grad") == Value::Bool(true) {
            changed |= style_rows(ui, salt, o, base, STYLE_GRAD);
        }
    });
    sub(ui, "Shape", true, &mut |ui| changed |= style_rows(ui, salt, o, base, STYLE_SHAPE));
    sub(ui, "Frame", false, &mut |ui| {
        changed |= style_rows(ui, salt, o, base, STYLE_FRAME);
        if !matches!(get(o, "frame").as_str(), None | Some("default" | "none")) {
            changed |= style_rows(ui, salt, o, base, STYLE_FRAME_LINE);
        }
    });
    let mut fam_changed = false;
    sub(ui, "Text", false, &mut |ui| {
        changed |= style_rows(ui, salt, o, base, STYLE_TEXT);
        // Font: the bubble default, the character's font file, or a system font.
        let fam = get(o, "family").as_str().unwrap_or("").to_string();
        let kind = if fam.is_empty() { 0 } else if fam == "@file" { 1 } else { 2 };
        let names = ["Default", "Character font file", "System font"];
        ui.horizontal(|ui| {
            // Line up with the grid rows above.
            let r = ui.label("Font");
            ui.add_space((super::LABEL_W + 16.0 - r.rect.width() - ui.spacing().item_spacing.x * 2.0).max(0.0));
            let mut pick = kind;
            egui::ComboBox::from_id_salt((salt, "family")).selected_text(names[kind]).show_ui(ui, |ui| {
                for (i, n) in names.iter().enumerate() {
                    if i != 1 || has_font {
                        ui.selectable_value(&mut pick, i, *n);
                    }
                }
            });
            let mut next = match (pick, kind) {
                (p, k) if p == k => None,
                (0, _) => Some(String::new()),
                (1, _) => Some("@file".to_string()),
                _ => Some("sans-serif".to_string()),
            };
            if pick == 2 {
                let mut t = next.clone().unwrap_or(fam.clone());
                if ui.add(egui::TextEdit::singleline(&mut t).char_limit(80).hint_text("Installed font name").desired_width(180.0)).lost_focus() && t != fam {
                    next = Some(t);
                }
            }
            if let Some(f) = next {
                o.insert("family".into(), f.into());
                changed = true;
                fam_changed = true;
            }
        });
    });
    sub(ui, "Animation", false, &mut |ui| {
        let before = get(o, "speed");
        changed |= style_rows(ui, salt, o, base, STYLE_ANIM);
        if get(o, "split") == Value::Bool(true) {
            changed |= style_rows(ui, salt, o, base, STYLE_SPEEDS);
        } else if get(o, "speed") != before || o.contains_key("speed") && o.get("speedA") != o.get("speed") {
            // One speed for all: keep the three in step, as the loader does.
            if let Some(v) = o.get("speed").cloned() {
                for k in ["speedA", "speedT", "speedS"] {
                    o.insert(k.into(), v.clone());
                }
                changed = true;
            }
        }
    });
    sub(ui, "Corner pictures", false, &mut |ui| changed |= style_rows(ui, salt, o, base, STYLE_CORNERS));
    sub(ui, "Skin picture", false, &mut |ui| changed |= style_rows(ui, salt, o, base, STYLE_SKIN));
    (changed, fam_changed)
}

fn preview(pets: &[PetRef], id: &str, style: &str) {
    for p in pets {
        let mut p = p.lock().unwrap();
        if p.cfg.char_id == id {
            p.say_styled("Hello! This is how I talk.", style, crate::app::now(), 2500.0);
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn bubble_tab(ui: &mut Ui, st: &mut Studio, shared: &Arc<Shared>, pets: &[PetRef], id: &str, c: &Obj, locked: bool, actions: &mut Vec<Action>) {
    form(ui, st, shared, pets, id, c, BUBBLE_TOP, locked);
    let has_font = !s(c, "fontFile").is_empty();
    let base = c.get("bubbleStyle").and_then(Value::as_object).cloned().unwrap_or_else(model::bubble_default);
    ui.add_space(6.0);
    section(ui, "Default style", true, |ui| {
        let mut o = base.clone();
        let mut res = (false, false);
        ui.add_enabled_ui(!locked, |ui| res = style_editor(ui, "bdef", &mut o, None, has_font));
        if res.0 {
            let n = model::norm_bubble(Some(&Value::Object(o)));
            st.set(shared, pets, id, "bubbleStyle", n);
            if res.1 {
                st.reload_after = Some(id.to_string());
            }
        }
        ui.horizontal(|ui| {
            if ui.button("Preview").clicked() {
                preview(pets, id, "");
            }
            if ui.add_enabled(!locked, egui::Button::new("Font file…")).on_hover_text("A TTF or OTF font that travels with the character").clicked() {
                let id = id.to_string();
                st.ask(super::Ask::Open(&[("Fonts", &["ttf", "otf"])]), move |st, shared, _state, pets, p, actions| {
                    let id = id.as_str();
                    if let Ok(b) = std::fs::read(&p) {
                        if b.len() <= clickling_core::store::MAX_FONT && skrifa::FontRef::from_index(&b, 0).is_ok() {
                            let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("ttf").to_ascii_lowercase();
                            let name = format!("font.{ext}");
                            if std::fs::write(shared.store.dir_of(id).join(&name), &b).is_ok() {
                                let shown: String = p.file_stem().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default().chars().take(60).collect();
                                st.set(shared, pets, id, "fontName", shown.into());
                                st.set(shared, pets, id, "fontFile", name.into());
                                st.flush(shared);
                                actions.push(Action::ReloadChar(id.to_string()));
                            }
                        } else {
                            st.flash("That font can't be used (TTF/OTF up to 12 MB).", false);
                        }
                    }
                });
            }
            if has_font {
                let name = s(c, "fontName");
                ui.weak(if name.is_empty() { s(c, "fontFile") } else { name });
                if ui.add_enabled(!locked, egui::Button::new("Remove font").small()).clicked() {
                    let f = s(c, "fontFile").to_string();
                    st.set(shared, pets, id, "fontFile", "".into());
                    st.set(shared, pets, id, "fontName", "".into());
                    if s(&base, "family") == "@file" {
                        let mut o = base.clone();
                        o.insert("family".into(), "".into());
                        st.set(shared, pets, id, "bubbleStyle", Value::Object(o));
                    }
                    st.flush(shared);
                    if f.split_once('.').is_some_and(|(a, _)| a.eq_ignore_ascii_case("font")) {
                        let _ = std::fs::remove_file(shared.store.dir_of(id).join(&f));
                    }
                    actions.push(Action::ReloadChar(id.to_string()));
                }
            }
        });
    });
    section(ui, "Named styles", false, |ui| named_styles(ui, st, shared, pets, id, c, &base, has_font, locked));
}

#[allow(clippy::too_many_arguments)]
fn named_styles(ui: &mut Ui, st: &mut Studio, shared: &Arc<Shared>, pets: &[PetRef], id: &str, c: &Obj, base: &Obj, has_font: bool, locked: bool) {
    ui.weak("Styles that single lines or whole line lists can use (Lines tab). Each changes only what you set; the rest follows the default style.");
    let mut list: Vec<Value> = c.get("bubbleStyles").and_then(Value::as_array).cloned().unwrap_or_default();
    let name_of = |v: &Value| v["name"].as_str().unwrap_or("").to_string();
    if !list.iter().any(|v| v["id"].as_str() == Some(&st.style_sel)) {
        st.style_sel = list.first().and_then(|v| v["id"].as_str()).unwrap_or("").to_string();
    }
    let mut dirty = false;
    ui.horizontal(|ui| {
        let cur = list.iter().find(|v| v["id"].as_str() == Some(&st.style_sel)).map(name_of).unwrap_or_else(|| "No styles yet".into());
        egui::ComboBox::from_id_salt("named-style").selected_text(cur).show_ui(ui, |ui| {
            for v in &list {
                let sid = v["id"].as_str().unwrap_or("").to_string();
                ui.selectable_value(&mut st.style_sel, sid, name_of(v));
            }
        });
        if ui.add_enabled(!locked && list.len() < 24, egui::Button::new("New style")).clicked() {
            let sid: String = std::iter::once("u_".to_string())
                .chain((0..8).map(|_| {
                    let n = rand::random_range(0..36u8);
                    let b = if n < 26 { b'a' + n } else { b'0' + n - 26 };
                    (b as char).to_string()
                }))
                .collect();
            list.push(json!({"id": sid, "name": format!("Style {}", list.len() + 1), "o": {}}));
            st.style_sel = sid;
            dirty = true;
        }
        if ui.add_enabled(!locked && !st.style_sel.is_empty(), egui::Button::new("Delete")).clicked() {
            list.retain(|v| v["id"].as_str() != Some(&st.style_sel));
            dirty = true;
        }
        if !st.style_sel.is_empty() && ui.button("Preview").clicked() {
            preview(pets, id, &st.style_sel);
        }
    });
    if let Some(i) = list.iter().position(|v| v["id"].as_str() == Some(&st.style_sel)) {
        ui.add_enabled_ui(!locked, |ui| {
            ui.horizontal(|ui| {
                ui.label("Name");
                let mut n = name_of(&list[i]);
                if ui.add(egui::TextEdit::singleline(&mut n).char_limit(20).desired_width(180.0)).changed() {
                    list[i]["name"] = n.into();
                    dirty = true;
                }
            });
            let mut o = list[i]["o"].as_object().cloned().unwrap_or_default();
            let sid = st.style_sel.clone();
            let (ch, _) = style_editor(ui, &sid, &mut o, Some(base), has_font);
            if ch {
                list[i]["o"] = Value::Object(o);
                dirty = true;
            }
        });
    }
    if dirty {
        // Blank names are kept while typing; the loader fills them in.
        let keep_names: Vec<String> = list.iter().map(name_of).collect();
        let mut n = model::norm_styles(Some(&Value::Array(list)));
        for (v, name) in n.iter_mut().zip(keep_names) {
            if name.trim().is_empty() {
                v["name"] = "".into();
            }
        }
        st.set(shared, pets, id, "bubbleStyles", Value::Array(n));
    }
}

// ---------------------------------------------------------------------------
// Credits
// ---------------------------------------------------------------------------

pub(super) fn credits_tab(ui: &mut Ui, st: &mut Studio, shared: &Arc<Shared>, pets: &[PetRef], id: &str, c: &Obj, locked: bool) {
    ui.label("Credits travel with the character when you share it, and show when someone imports it.");
    let fixed = c.get("authorLocked") == Some(&Value::Bool(true));
    if fixed {
        ui.colored_label(AMBER, "These credits came with the character and can't be changed.");
    }
    ui.add_space(4.0);
    form_at(ui, st, shared, pets, id, c, CREDITS, locked || fixed, At::In("author"));
    let author = c.get("author");
    let link = author.and_then(|a| a.get("link")).and_then(Value::as_str).unwrap_or("");
    if !link.trim().is_empty() {
        let ok = clickling_core::wordcheck::link_ok(Some(&Value::String(link.into())));
        if ok.is_empty() {
            let sites: Vec<&str> = clickling_core::wordcheck::SITES.iter().map(|s| s.1).filter(|s| !s.is_empty()).collect();
            ui.colored_label(RED, format!("That link won't be kept. Links to {} are, and so are handles like @me@mastodon.social.", sites.join(", ")));
        } else if ok != link {
            ui.weak(format!("Saved as {ok}"));
        }
    }
    let bad = clickling_core::wordcheck::author_bad(author);
    if !fixed && !bad.is_empty() {
        ui.colored_label(RED, format!("Sharing is blocked until these are changed: {}.", bad.join(", ")));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every bubble-style control writes values the loader keeps, both in
    /// the default style and in a named style's overrides.
    #[test]
    fn style_controls_stay_in_loader_ranges() {
        let mut bad = Vec::new();
        for t in [STYLE_SHAPE, STYLE_COLORS, STYLE_GRAD, STYLE_FRAME, STYLE_FRAME_LINE, STYLE_TEXT, STYLE_ANIM, STYLE_SPEEDS, STYLE_CORNERS, STYLE_SKIN] {
            for (k, _, f) in t.iter() {
                for v in super::super::tests::samples(f) {
                    let v = if *k == "weight" { json!(v.as_str().unwrap().parse::<i64>().unwrap()) } else { v };
                    let mut o = model::bubble_default();
                    o.insert(k.to_string(), v.clone());
                    if k.starts_with("speed") && *k != "speed" {
                        o.insert("split".into(), true.into());
                    }
                    let n = model::norm_bubble(Some(&Value::Object(o)));
                    if n.get(*k) != Some(&v) && n.get(*k).and_then(Value::as_f64) != v.as_f64() {
                        bad.push(format!("bubbleStyle.{k} = {v} loads as {:?}", n.get(*k)));
                    }
                    if *k == "gap" {
                        continue;
                    }
                    let named = json!([{"id": "u_test01", "name": "T", "o": { *k: v.clone() }}]);
                    let n = model::norm_styles(Some(&named));
                    let got = n.first().and_then(|s| s["o"].get(*k)).cloned();
                    if got.as_ref() != Some(&v) && got.as_ref().and_then(Value::as_f64) != v.as_f64() {
                        bad.push(format!("named {k} = {v} loads as {got:?}"));
                    }
                }
            }
        }
        for fam in ["", "@file", "Noto Sans"] {
            let mut o = model::bubble_default();
            o.insert("family".into(), fam.into());
            let n = model::norm_bubble(Some(&Value::Object(o)));
            assert_eq!(n["family"], fam);
        }
        assert!(bad.is_empty(), "{}", bad.join("\n"));
    }
}
