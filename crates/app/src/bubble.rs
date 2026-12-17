// SPDX-License-Identifier: GPL-3.0-or-later
//! Speech bubbles: style resolution, placement, shapes, appear animations
//! and per-character text effects.

use crate::anim::{Ease, noise};
use clickling_core::js::Obj;
use clickling_core::model;
use egui::epaint::{Mesh, PathShape, Vertex};
use egui::{Color32, FontFamily, FontId, Galley, Pos2, Rect, Shape, Stroke, Vec2, pos2, vec2};
use serde_json::Value;
use std::sync::Arc;

// ---------------------------------------------------------------------------
// style
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct Style {
    pub bg: Color32,
    pub fg: Color32,
    pub line: Color32,
    pub radius: f32,
    pub font: f32,
    pub size: f32,
    pub weight: u32,
    pub shadow: bool,
    pub tail: bool,
    pub gap: f32,
    pub align: egui::Align,
    pub family: String,
    pub grad: bool,
    pub bg2: Color32,
    pub gdir: char,
    pub frame: String,
    pub line_w: f32,
    pub line_c: Color32,
    pub c_size: f32,
    pub c_over: String,
    pub c_pop: bool,
    pub c_layer: String,
    pub sk_slice: f32,
    pub sk_w: f32,
    pub sk_round: bool,
    pub c_use: bool,
    pub sk_use: bool,
    pub shape: String,
    pub appear: String,
    pub text_fx: String,
    pub speed_a: f32,
    pub speed_t: f32,
    pub speed_s: f32,
}

pub fn color(s: &str) -> Option<Color32> {
    let h = s.strip_prefix('#')?;
    let p = |i: usize| u8::from_str_radix(h.get(i..i + 2)?, 16).ok();
    match h.len() {
        6 => Some(Color32::from_rgb(p(0)?, p(2)?, p(4)?)),
        8 => Some(Color32::from_rgba_unmultiplied(p(0)?, p(2)?, p(4)?, p(6)?)),
        _ => None,
    }
}

/// Color presets (bg, fg, line).
pub const PRESETS: [(&str, &str, &str, &str); 7] = [
    ("dark", "#212121", "#e8e8e8", "#e8e8e824"),
    ("light", "#ffffff", "#1c1c1c", "#1c1c1c24"),
    ("amber", "#211d18", "#ece4d4", "#dfa74880"),
    ("night", "#1c1e24", "#e6e8ec", "#9bb8ff66"),
    ("paper", "#f3ead6", "#3a2f1f", "#8b3a2a55"),
    ("cool", "#ffffff", "#1e2733", "#41668f66"),
    ("black", "#000000", "#f2f2f2", "#f2f2f233"),
];

/// Built-in style presets.
pub fn builtin_style(id: &str) -> Option<Value> {
    Some(match id {
        "p_shout" => serde_json::json!({"shape":"shout","appear":"pop","textFx":"shake","weight":700}),
        "p_think" => serde_json::json!({"shape":"dream","appear":"fade","textFx":"blur"}),
        "p_recall" => serde_json::json!({"shape":"recall","appear":"fade","textFx":"none"}),
        _ => return None,
    })
}

/// `resolve(CHAR, styleId, theme)`.
pub fn resolve(c: &Obj, style_id: &str, theme: &str, reduce_motion: bool) -> Style {
    let base = match c.get("bubbleStyle") {
        Some(Value::Object(o)) => o.clone(),
        _ => {
            let mut b = model::bubble_default();
            if theme == "light" {
                b.insert("preset".into(), "light".into());
                b.insert("bg".into(), "#ffffff".into());
                b.insert("fg".into(), "#1c1c1c".into());
                b.insert("line".into(), "#1c1c1c24".into());
            }
            b
        }
    };
    let mut o = base;
    let over = builtin_style(style_id).or_else(|| {
        c.get("bubbleStyles")
            .and_then(Value::as_array)
            .and_then(|a| a.iter().find(|s| s["id"].as_str() == Some(style_id)))
            .map(|s| s["o"].clone())
    });
    if let Some(Value::Object(ov)) = over {
        for (k, v) in ov {
            o.insert(k, v);
        }
        // Re-normalize motion fields (speed split etc.).
        let n = model::norm_bubble(Some(&Value::Object(o.clone())));
        if let Value::Object(n) = n {
            for k in ["shape", "appear", "textFx", "speed", "split", "speedA", "speedT", "speedS"] {
                if let Some(v) = n.get(k) {
                    o.insert(k.into(), v.clone());
                }
            }
        }
    }
    let s = |k: &str, d: &str| o.get(k).and_then(Value::as_str).unwrap_or(d).to_string();
    let f = |k: &str, d: f64| o.get(k).and_then(Value::as_f64).unwrap_or(d) as f32;
    let b = |k: &str, d: bool| o.get(k).and_then(Value::as_bool).unwrap_or(d);
    let col = |k: &str, d: &str| color(&s(k, d)).unwrap_or(color(d).unwrap());
    let mut appear = s("appear", "grow");
    let mut text_fx = s("textFx", "none");
    let mut speed_a = f("speedA", 1.0);
    if reduce_motion {
        if appear != "none" {
            appear = "fade".into();
            speed_a = 2.0;
        }
        text_fx = "none".into();
    }
    Style {
        bg: col("bg", "#212121"),
        fg: col("fg", "#e8e8e8"),
        line: col("line", "#e8e8e824"),
        radius: f("radius", 16.0),
        font: f("font", 14.0),
        size: f("size", 100.0),
        weight: f("weight", 500.0) as u32,
        shadow: b("shadow", true),
        tail: b("tail", true),
        gap: f("gap", 12.0),
        align: match s("align", "left").as_str() {
            "center" => egui::Align::Center,
            "right" => egui::Align::RIGHT,
            _ => egui::Align::LEFT,
        },
        family: s("family", ""),
        grad: b("grad", false),
        bg2: col("bg2", "#4a4a4a"),
        gdir: s("gdir", "d").chars().next().unwrap_or('d'),
        frame: s("frame", "default"),
        line_w: f("lineW", 2.0),
        line_c: col("lineC", "#e8e8e8"),
        c_size: f("cSize", 28.0),
        c_over: s("cOver", "half"),
        c_pop: b("cPop", true),
        c_layer: s("cLayer", "front"),
        sk_slice: f("skSlice", 24.0),
        sk_w: f("skW", 16.0),
        sk_round: s("skRep", "stretch") == "round",
        c_use: b("cUse", true),
        sk_use: b("skUse", true),
        shape: s("shape", "box"),
        appear,
        text_fx,
        speed_a,
        speed_t: f("speedT", 1.0),
        speed_s: f("speedS", 1.0),
    }
}

impl Style {
    pub fn k(&self) -> f32 {
        self.size.clamp(80.0, 160.0) / 100.0
    }
    pub fn font_px(&self) -> f32 {
        (self.font * self.k() * 2.0).round() / 2.0
    }
    /// Padding [left/right, top, bottom] in px.
    pub fn padding(&self) -> (f32, f32, f32) {
        let (h, v) = match self.shape.as_str() {
            "hand" | "focus" | "recall" => (18.0, 6.0),
            "pixel" => (4.0, 2.0),
            "caption" => (2.0, -1.0),
            "dark" => (20.0, 7.0),
            "dream" => (20.0, 9.0),
            "paper" => (10.0, 3.0),
            "shout" => (22.0, 9.0),
            _ => (0.0, 0.0),
        };
        let k = self.k();
        ((13.0 + h) * k, (8.0 + v) * k, (9.0 + v) * k)
    }
    pub fn tail_extra(&self) -> f32 {
        if !self.tail {
            return 0.0;
        }
        match self.shape.as_str() {
            "hand" => 7.0,
            "dream" => 24.0,
            "pixel" => 2.0,
            _ => 0.0,
        }
    }
    fn appear_ms(&self) -> f32 {
        let base = match self.appear.as_str() {
            "none" => 0.0,
            "fade" => 380.0,
            "rise" => 420.0,
            "pop" => 450.0,
            _ => 200.0,
        };
        base / self.speed_a.max(0.3)
    }
}

/// Bubble hold time in ms (pet-spec §3.2).
pub fn hold_ms(text: &str, st: &Style, bubble_ms: f32) -> f32 {
    let n = text.chars().filter(|c| !c.is_whitespace()).count() as f32;
    let fx = match st.text_fx.as_str() {
        "type" => (120.0 + 70.0 * n) / st.speed_t.max(0.3),
        "blur" => (100.0 + 70.0 * n + 280.0) / st.speed_t.max(0.3),
        _ => 0.0,
    };
    let read = (900.0 + 60.0 * n).min(8000.0);
    (bubble_ms.max(1.0).max(st.appear_ms() + fx + read)).min(20000.0).round()
}

pub fn reveal_ms(text: &str, st: &Style) -> f32 {
    let n = text.chars().filter(|c| !c.is_whitespace()).count() as f32;
    st.appear_ms()
        + match st.text_fx.as_str() {
            "type" => (120.0 + 70.0 * n) / st.speed_t.max(0.3),
            "blur" => (100.0 + 70.0 * n + 280.0) / st.speed_t.max(0.3),
            _ => 0.0,
        }
}

// ---------------------------------------------------------------------------
// bubble state
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Side {
    Above,
    Below,
    Left,
    Right,
}

#[derive(Clone, Debug, Default)]
pub struct Remind {
    pub header: String,
    pub footer: String,
    pub kind: String,
    #[allow(dead_code)]
    pub key: String,
    pub slot: String,
    pub icon_only: bool,
}

pub struct Bubble {
    pub segs: Vec<String>,
    pub seg: usize,
    pub style: Style,
    pub start: f64,
    pub until: f64,
    pub bubble_ms: f32,
    pub sound_end: Option<f64>,
    pub remind: Option<Remind>,
    /// key of the line list it came from ("" = system message)
    pub source: String,
    placed: Option<Placed>,
    shadow: Option<BubbleShadow>,
}

#[derive(Clone)]
struct Placed {
    rect: Rect,
    side: Side,
    tail: f32,
    galley: Arc<Galley>,
    head: Option<Arc<Galley>>,
    foot: Option<Arc<Galley>>,
}

/// Images for decorated bubbles.
#[derive(Default, Clone)]
pub struct BbImages {
    pub tl: Option<egui::TextureHandle>,
    pub tr: Option<egui::TextureHandle>,
    pub bl: Option<egui::TextureHandle>,
    pub br: Option<egui::TextureHandle>,
    pub skin: Option<egui::TextureHandle>,
}

impl BbImages {
    fn any_corner(&self) -> bool {
        self.tl.is_some() || self.tr.is_some() || self.bl.is_some() || self.br.is_some()
    }
}

pub struct Env<'a> {
    /// Character box (TALK) in window points, already adjusted by bubbleX/Y.
    pub char_rect: Rect,
    /// Anchor x (head centre).
    pub cx: f32,
    /// Allowed area (window ∩ work area).
    pub area: Rect,
    pub family: FontFamily,
    pub images: &'a BbImages,
}

impl Bubble {
    pub fn new(text: &str, style: Style, now: f64, bubble_ms: f32, source: &str) -> Bubble {
        let segs = crate::lines::split_seq(text);
        let mut b = Bubble { segs, seg: 0, style, start: now, until: now, bubble_ms, sound_end: None, remind: None, source: source.to_string(), placed: None, shadow: None };
        b.until = now + b.seg_ms() as f64 / 1000.0;
        b
    }

    pub fn raw(text: &str, style: Style, now: f64, ms: f32) -> Bubble {
        let mut b = Bubble::new(text, style, now, 1500.0, "");
        b.segs = vec![text.to_string()];
        let h = hold_ms(text, &b.style, 1500.0).max(ms);
        b.until = now + h as f64 / 1000.0;
        b
    }

    pub fn text(&self) -> &str {
        &self.segs[self.seg.min(self.segs.len() - 1)]
    }

    fn seg_ms(&self) -> f32 {
        let t = self.text();
        let h = hold_ms(t, &self.style, self.bubble_ms);
        if self.seg + 1 < self.segs.len() {
            let len = t.chars().count() as f32;
            h.min(900f32.max((600.0 + 90.0 * len).min(2400.0)).max(reveal_ms(t, &self.style) + 700.0))
        } else {
            h
        }
    }

    /// Extend the final segment until a line sound ends (+300 ms).
    pub fn hold_for_sound(&mut self, end: f64) {
        self.sound_end = Some(end);
        if self.seg + 1 >= self.segs.len() {
            self.until = self.until.max(end + 0.3);
        }
    }

    /// Advance segments; returns false once the bubble is finished.
    pub fn tick(&mut self, now: f64) -> bool {
        if self.remind.is_some() {
            return true;
        }
        while now >= self.until {
            if self.seg + 1 < self.segs.len() {
                self.seg += 1;
                self.start = self.until;
                self.placed = None;
                self.until = self.start + self.seg_ms() as f64 / 1000.0;
                if self.seg + 1 >= self.segs.len() {
                    if let Some(e) = self.sound_end {
                        self.until = self.until.max(e + 0.3);
                    }
                }
            } else {
                return false;
            }
        }
        true
    }

    pub fn rect(&self) -> Option<Rect> {
        self.placed.as_ref().map(|p| p.rect)
    }

    pub fn needs_anim(&self, now: f64) -> bool {
        let el = ((now - self.start) * 1000.0) as f32;
        let st = &self.style;
        el < reveal_ms(self.text(), st) + 500.0
            || ["wave", "shake", "glitch", "type"].contains(&st.text_fx.as_str())
            || ["recall", "dream", "shout", "hand"].contains(&st.shape.as_str())
    }

    fn layout(&self, painter: &egui::Painter, text: &str, font: f32, width: f32, env: &Env) -> Arc<Galley> {
        let mut job = egui::text::LayoutJob::single_section(
            text.to_string(),
            egui::TextFormat { font_id: FontId::new(font, env.family.clone()), color: self.style.fg, line_height: Some(font * 1.5), ..Default::default() },
        );
        job.wrap.max_width = width;
        job.halign = self.style.align;
        painter.layout_job(job)
    }

    fn place(&mut self, painter: &egui::Painter, env: &Env) {
        let st = self.style.clone();
        let text = self.text().to_string();
        let (padx, padt, padb) = st.padding();
        let skin_out = if env.images.skin.is_some() && st.sk_use { (st.sk_w - padx.min(padt).min(padb)).max(0.0) } else { 0.0 };
        let gap = st.gap + st.tail_extra() + skin_out;
        let over = if env.images.any_corner() && st.c_use {
            match st.c_over.as_str() {
                "out" => st.c_size,
                "half" => st.c_size / 2.0,
                _ => 0.0,
            }
        } else {
            0.0
        } + skin_out;
        let mut area = env.area.shrink(over);
        if area.width() < 120.0 || area.height() < 80.0 {
            area = env.area;
        }
        let area = area.shrink(8.0);
        let r = env.char_rect;
        let cx = env.cx;
        let f = st.font_px();
        let fonts = [f, (f - 1.0).max(11.0), (f - 2.0).max(11.0)];
        let max_h = (1.5 * f * 7.0 + 18.0).ceil();
        // Regions
        let above = Rect::from_min_max(area.min, pos2(area.max.x, r.min.y - gap));
        let below = Rect::from_min_max(pos2(area.min.x, r.max.y + gap), area.max);
        let right = Rect::from_min_max(pos2(r.max.x + gap, area.min.y), area.max);
        let left = Rect::from_min_max(area.min, pos2(r.min.x - gap, area.max.y));
        let mut order = vec![(Side::Above, above)];
        if right.width() >= left.width() {
            order.push((Side::Right, right));
            order.push((Side::Left, left));
        } else {
            order.push((Side::Left, left));
            order.push((Side::Right, right));
        }
        order.push((Side::Below, below));
        let (head, foot) = match &self.remind {
            Some(rm) => (
                // An icon-only reminder already shows the header as its text.
                (!rm.icon_only).then(|| self.layout(painter, &rm.header, (f - 1.0).max(10.0), 1e4, env)),
                Some(self.layout(painter, &rm.footer, (f - 2.0).max(10.0), 1e4, env)),
            ),
            _ => (None, None),
        };
        let extra_h = head.as_ref().map(|g| g.size().y + 4.0).unwrap_or(0.0) + foot.as_ref().map(|g| g.size().y + 4.0).unwrap_or(0.0);
        let extra_w = head.as_ref().map(|g| g.size().x).unwrap_or(0.0).max(foot.as_ref().map(|g| g.size().x).unwrap_or(0.0));
        let min_w = 2.0 * st.radius * st.k() + 26.0;
        let mut best: Option<(f32, Side, Rect, Arc<Galley>)> = None;
        for (side, reg) in &order {
            if reg.width() < 80.0 || reg.height() < 34.0 {
                continue;
            }
            for &font in &fonts {
                let mut widths: Vec<f32> = [260.0, 360.0, 480.0].into_iter().filter(|w| *w <= reg.width()).collect();
                widths.push(reg.width());
                for w in widths {
                    let inner = (w - 2.0 * padx).max(20.0);
                    let g = self.layout(painter, &text, font, inner, env);
                    let bw = (g.size().x.max(extra_w) + 2.0 * padx).max(min_w).min(reg.width());
                    let bh = g.size().y + extra_h + padt + padb;
                    if bh > reg.height() {
                        continue;
                    }
                    let rect = place_in(*side, *reg, r, cx, bw, bh);
                    if bh <= max_h {
                        self.placed = Some(Placed { rect, side: *side, tail: tail_pos(*side, rect, cx, r), galley: g, head: head.clone(), foot: foot.clone() });
                        return;
                    }
                    if best.as_ref().is_none_or(|b| bh < b.0) {
                        best = Some((bh, *side, rect, g));
                    }
                }
            }
        }
        if let Some((_, side, rect, g)) = best {
            self.placed = Some(Placed { rect, side, tail: tail_pos(side, rect, cx, r), galley: g, head, foot });
            return;
        }
        // Fallback: the largest region, clamped.
        let (side, reg) = order.iter().max_by(|a, b| (a.1.area()).total_cmp(&b.1.area())).cloned().unwrap();
        let w = reg.width().clamp(80.0, 480.0);
        let g = self.layout(painter, &text, fonts[2], (w - 2.0 * padx).max(20.0), env);
        let bh = (g.size().y + extra_h + padt + padb).min(reg.height().max(34.0));
        let rect = place_in(side, reg, r, cx, w, bh);
        self.placed = Some(Placed { rect, side, tail: tail_pos(side, rect, cx, r), galley: g, head, foot });
    }

    /// Paint the bubble. Returns its rect (for click handling).
    pub fn paint(&mut self, painter: &egui::Painter, env: &Env, now: f64) -> Option<Rect> {
        if self.placed.is_none() {
            self.place(painter, env);
        }
        let p = self.placed.clone()?;
        let st = &self.style;
        let el = ((now - self.start) * 1000.0) as f32;
        // Appear animation → opacity, translateY, scale about the tail point.
        let (op, ty, sc) = appear(st, el);
        let origin = tail_point(&p);
        let xf = |q: Pos2| -> Pos2 { origin + (q - origin) * sc + vec2(0.0, ty) };
        let mut shapes: Vec<Shape> = Vec::new();
        let r = p.rect;
        let a = op;
        let t_s = el / 1000.0 * st.speed_s;
        let skin = env.images.skin.as_ref().filter(|_| st.sk_use);
        let corners = st.c_use && env.images.any_corner();
        // Corner images behind
        if corners && st.c_layer == "back" {
            corner_images(&mut shapes, env.images, st, r, el, a);
        }
        if let Some(sk) = skin {
            let (padx, padt, padb) = st.padding();
            let out = (st.sk_w - padx.min(padt).min(padb)).max(0.0);
            nine_slice(&mut shapes, sk, r.expand(out), st.sk_slice, st.sk_w, a);
        } else {
            draw_shape(&mut shapes, st, &p, t_s, a, painter.ctx(), &mut self.shadow);
        }
        if corners && st.c_layer == "mid" {
            corner_images(&mut shapes, env.images, st, r, el, a);
        }
        // Text
        let (padx, padt, _) = st.padding();
        let mut y = r.min.y + padt;
        if let Some(h) = &p.head {
            shapes.push(Shape::galley(pos2(r.min.x + padx, y), h.clone(), st.fg));
            y += h.size().y + 4.0;
        }
        let text_pos = pos2(r.min.x + padx + (r.width() - 2.0 * padx - p.galley.size().x).max(0.0) * align_frac(st.align), y);
        let fg = if st.shape == "dark" { Color32::from_rgb(0xf2, 0xf2, 0xf2) } else { st.fg };
        let [fw, fh] = painter.ctx().fonts(|f| f.font_image_resolution());
        let uvn = vec2(1.0 / fw.max(1) as f32, 1.0 / fh.max(1) as f32);
        text_fx(&mut shapes, &p.galley, uvn, text_pos, st, el, fg, a);
        if st.weight >= 700 {
            // faux bold
            text_fx(&mut shapes, &p.galley, uvn, text_pos + vec2(0.45, 0.0), st, el, fg, a);
        }
        y += p.galley.size().y + 4.0;
        if let Some(f) = &p.foot {
            shapes.push(Shape::galley(pos2(r.max.x - padx - f.size().x, y), f.clone(), st.fg.gamma_multiply(0.7)));
        }
        if corners && st.c_layer == "front" {
            corner_images(&mut shapes, env.images, st, r, el, a);
        }
        // Apply the appear transform.
        if sc != 1.0 || ty != 0.0 {
            for s in &mut shapes {
                transform_shape(s, &xf, sc);
            }
        }
        painter.extend(shapes);
        Some(r)
    }
}

fn align_frac(a: egui::Align) -> f32 {
    match a {
        egui::Align::Min => 0.0,
        egui::Align::Center => 0.5,
        egui::Align::Max => 1.0,
    }
}

fn place_in(side: Side, reg: Rect, r: Rect, cx: f32, w: f32, h: f32) -> Rect {
    let clampx = |x: f32| x.clamp(reg.min.x, (reg.max.x - w).max(reg.min.x));
    let clampy = |y: f32| y.clamp(reg.min.y, (reg.max.y - h).max(reg.min.y));
    match side {
        Side::Above => Rect::from_min_size(pos2(clampx(cx - w / 2.0), reg.max.y - h), vec2(w, h)),
        Side::Below => Rect::from_min_size(pos2(clampx(cx - w / 2.0), reg.min.y), vec2(w, h)),
        Side::Right => Rect::from_min_size(pos2(reg.min.x, clampy(r.min.y + (0.3 * r.height()).min(48.0) - h / 2.0)), vec2(w, h)),
        Side::Left => Rect::from_min_size(pos2(reg.max.x - w, clampy(r.min.y + (0.3 * r.height()).min(48.0) - h / 2.0)), vec2(w, h)),
    }
}

fn tail_pos(side: Side, rect: Rect, cx: f32, r: Rect) -> f32 {
    match side {
        Side::Above | Side::Below => {
            let m = 18f32.min(rect.width() / 2.0);
            (cx - rect.min.x).clamp(m, rect.width() - m)
        }
        _ => {
            let m = 18f32.min(rect.height() / 2.0);
            (r.min.y + (0.3 * r.height()).min(48.0) - rect.min.y).clamp(m, rect.height() - m)
        }
    }
}

fn tail_point(p: &Placed) -> Pos2 {
    let r = p.rect;
    match p.side {
        Side::Above => pos2(r.min.x + p.tail, r.max.y),
        Side::Below => pos2(r.min.x + p.tail, r.min.y),
        Side::Right => pos2(r.min.x, r.min.y + p.tail),
        Side::Left => pos2(r.max.x, r.min.y + p.tail),
    }
}

/// (opacity, translateY, scale)
fn appear(st: &Style, el: f32) -> (f32, f32, f32) {
    let sp = st.speed_a.max(0.3);
    match st.appear.as_str() {
        "none" => (1.0, 0.0, 1.0),
        "fade" => ((el * sp / 380.0).clamp(0.0, 1.0), 0.0, 1.0),
        "rise" => {
            let t = (el * sp / 420.0).clamp(0.0, 1.0);
            ((t / 0.6).min(1.0), 14.0 * (1.0 - Ease(0.2, 0.8, 0.3, 1.0).at(t)), 1.0)
        }
        "pop" => {
            let t = (el * sp / 450.0).clamp(0.0, 1.0);
            let keys = [crate::anim::key(0.0, [0.3], Ease::OUT), crate::anim::key(0.55, [1.12], Ease::OUT), crate::anim::key(0.8, [0.96], Ease::OUT), crate::anim::key(1.0, [1.0], Ease::OUT)];
            ((t / 0.25).min(1.0), 0.0, crate::anim::sample_keys(&keys, t)[0])
        }
        _ => {
            let t = (el * sp / 200.0).clamp(0.0, 1.0);
            let keys = [crate::anim::key(0.0, [0.9], Ease::EASE), crate::anim::key(0.6, [1.03], Ease::EASE), crate::anim::key(1.0, [1.0], Ease::EASE)];
            ((el / 120.0).clamp(0.0, 1.0), 0.0, crate::anim::sample_keys(&keys, t)[0])
        }
    }
}

fn transform_shape(s: &mut Shape, xf: &dyn Fn(Pos2) -> Pos2, sc: f32) {
    match s {
        Shape::Mesh(m) => {
            for v in &mut Arc::make_mut(m).vertices {
                v.pos = xf(v.pos);
            }
        }
        Shape::Path(p) => {
            for q in &mut p.points {
                *q = xf(*q);
            }
            p.stroke.width *= sc;
        }
        Shape::Text(g) => {
            // Text can't scale; move it with the origin.
            g.pos = xf(g.pos);
        }
        Shape::Vec(v) => {
            for s in v {
                transform_shape(s, xf, sc);
            }
        }
        _ => {}
    }
}

fn with_alpha(c: Color32, a: f32) -> Color32 {
    c.gamma_multiply(a.clamp(0.0, 1.0))
}

fn polygon_mesh(points: &[Pos2], fill: impl Fn(Pos2) -> Color32) -> Mesh {
    // Fan triangulation around the centroid (shapes here are star-shaped).
    let mut m = Mesh::default();
    if points.len() < 3 {
        return m;
    }
    let c = points.iter().fold(Vec2::ZERO, |a, p| a + p.to_vec2()) / points.len() as f32;
    let c = c.to_pos2();
    m.vertices.push(Vertex { pos: c, uv: egui::epaint::WHITE_UV, color: fill(c) });
    for p in points {
        m.vertices.push(Vertex { pos: *p, uv: egui::epaint::WHITE_UV, color: fill(*p) });
    }
    let n = points.len() as u32;
    for i in 0..n {
        m.indices.extend([0, 1 + i, 1 + (i + 1) % n]);
    }
    m
}

fn rounded_rect_path(r: Rect, rad: f32, side: Side, tail: f32, tw: f32, th: f32, with_tail: bool) -> Vec<Pos2> {
    let rad = rad.min(r.width() / 2.0).min(r.height() / 2.0);
    let mut pts = Vec::new();
    let arc = |pts: &mut Vec<Pos2>, c: Pos2, a0: f32, a1: f32| {
        let n = ((rad / 2.0).ceil() as usize).clamp(3, 12);
        for i in 0..=n {
            let a = a0 + (a1 - a0) * i as f32 / n as f32;
            pts.push(c + vec2(a.cos(), a.sin()) * rad);
        }
    };
    use std::f32::consts::PI;
    let tail_on = |s: Side| with_tail && side == s;
    // top edge (left→right)
    arc(&mut pts, pos2(r.min.x + rad, r.min.y + rad), PI, 1.5 * PI);
    if tail_on(Side::Below) {
        let x = r.min.x + tail;
        pts.extend([pos2(x - tw / 2.0, r.min.y), pos2(x, r.min.y - th), pos2(x + tw / 2.0, r.min.y)]);
    }
    arc(&mut pts, pos2(r.max.x - rad, r.min.y + rad), 1.5 * PI, 2.0 * PI);
    if tail_on(Side::Left) {
        let y = r.min.y + tail;
        pts.extend([pos2(r.max.x, y - tw / 2.0), pos2(r.max.x + th, y), pos2(r.max.x, y + tw / 2.0)]);
    }
    arc(&mut pts, pos2(r.max.x - rad, r.max.y - rad), 0.0, 0.5 * PI);
    if tail_on(Side::Above) {
        let x = r.min.x + tail;
        pts.extend([pos2(x + tw / 2.0, r.max.y), pos2(x, r.max.y + th), pos2(x - tw / 2.0, r.max.y)]);
    }
    arc(&mut pts, pos2(r.min.x + rad, r.max.y - rad), 0.5 * PI, PI);
    if tail_on(Side::Right) {
        let y = r.min.y + tail;
        pts.extend([pos2(r.min.x, y + tw / 2.0), pos2(r.min.x - th, y), pos2(r.min.x, y - tw / 2.0)]);
    }
    pts
}

fn ellipse(c: Pos2, rx: f32, ry: f32, n: usize, f: impl Fn(f32, usize) -> f32) -> Vec<Pos2> {
    (0..n)
        .map(|i| {
            let a = i as f32 / n as f32 * std::f32::consts::TAU;
            let d = f(a, i);
            c + vec2(a.cos() * (rx + d), a.sin() * (ry + d))
        })
        .collect()
}

fn stroke_color(st: &Style) -> Color32 {
    if st.frame != "default" {
        return st.line_c;
    }
    if st.line.a() < 0x99 { Color32::from_rgb(st.fg.r(), st.fg.g(), st.fg.b()) } else { st.line }
}

fn fill_fn(st: &Style, r: Rect, a: f32) -> impl Fn(Pos2) -> Color32 + '_ {
    let r = r;
    move |p: Pos2| {
        if !st.grad || st.shape == "dark" {
            return with_alpha(st.bg, a);
        }
        let t = match st.gdir {
            'v' => (p.y - r.min.y) / r.height().max(1.0),
            'h' => (p.x - r.min.x) / r.width().max(1.0),
            _ => ((p.x - r.min.x) / r.width().max(1.0) + (p.y - r.min.y) / r.height().max(1.0)) / 2.0,
        }
        .clamp(0.0, 1.0);
        with_alpha(lerp_color(st.bg, st.bg2, t), a)
    }
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_premultiplied(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()), l(a.a(), b.a()))
}

struct BubbleShadow {
    outline: Vec<Pos2>,
    rect: Rect,
    texture: egui::TextureHandle,
}

/// Blur the actual silhouette, including the tail. At sigma 11 points the
/// mask can be sampled every two points and interpolated by the GPU.
fn shadow_image(pts: &[Pos2]) -> Option<(Rect, egui::ColorImage)> {
    let bounds = Rect::from_points(pts).expand(34.0);
    let w = (bounds.width() * 0.5).ceil() as u32;
    let h = (bounds.height() * 0.5).ceil() as u32;
    if w > 2048 || h > 2048 { return None; }
    let mut path = tiny_skia::PathBuilder::new();
    for (i, p) in pts.iter().enumerate() {
        let q = (*p - bounds.min) * 0.5;
        if i == 0 { path.move_to(q.x, q.y); } else { path.line_to(q.x, q.y); }
    }
    path.close();
    let mut mask = tiny_skia::Mask::new(w, h)?;
    mask.fill_path(&path.finish()?, tiny_skia::FillRule::Winding, true, tiny_skia::Transform::identity());
    let alpha: Vec<_> = mask.data().iter().map(|&v| v as f32).collect();
    let blurred = crate::img::blur(&alpha, w as usize, h as usize, 5.5);
    let pixels = blurred.into_iter().map(|v| Color32::from_black_alpha((v * 0.32).round() as u8)).collect();
    let rect = Rect::from_min_size(bounds.min + vec2(0.0, 8.0), vec2(w as f32, h as f32) * 2.0);
    Some((rect, egui::ColorImage::new([w as usize, h as usize], pixels)))
}

fn outline(shapes: &mut Vec<Shape>, pts: Vec<Pos2>, st: &Style, a: f32) {
    let col = with_alpha(if st.frame == "default" { st.line } else { st.line_c }, a);
    match st.frame.as_str() {
        "none" => {}
        "solid" => shapes.push(Shape::Path(PathShape::closed_line(pts, Stroke::new(st.line_w, col)))),
        "dashed" => {
            let mut closed = pts.clone();
            closed.push(pts[0]);
            shapes.extend(Shape::dashed_line(&closed, Stroke::new(st.line_w, col), 5.0 * st.line_w, 3.0 * st.line_w));
        }
        "double" => {
            let w = (0.6 * st.line_w).max(1.0);
            shapes.push(Shape::Path(PathShape::closed_line(pts.clone(), Stroke::new(w, col))));
            let c = pts.iter().fold(Vec2::ZERO, |s, p| s + p.to_vec2()) / pts.len() as f32;
            let inner: Vec<Pos2> = pts.iter().map(|p| *p - (*p - c.to_pos2()).normalized() * (4.0 + w)).collect();
            shapes.push(Shape::Path(PathShape::closed_line(inner, Stroke::new(w, col))));
        }
        _ => shapes.push(Shape::Path(PathShape::closed_line(pts, Stroke::new(1.0, col)))),
    }
}

fn draw_shape(shapes: &mut Vec<Shape>, st: &Style, p: &Placed, t: f32, a: f32, ctx: &egui::Context, shadow: &mut Option<BubbleShadow>) {
    // Appear/fade transforms apply to the quad, so only a changed outline
    // (e.g. an animated shout) needs a new mask.
    let mut soft_shadow = |shapes: &mut Vec<Shape>, pts: &[Pos2]| {
        if shadow.as_ref().is_none_or(|s| s.outline != pts) {
            let Some((rect, image)) = shadow_image(pts) else { return };
            let texture = ctx.load_texture("bubble-shadow", image, egui::TextureOptions::LINEAR);
            *shadow = Some(BubbleShadow { outline: pts.to_vec(), rect, texture });
        }
        if let Some(s) = shadow {
            shapes.push(image_mesh(&s.texture, s.rect, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), a));
        }
    };
    let r = p.rect;
    let k = st.k();
    let sw = if ["solid", "dashed", "double"].contains(&st.frame.as_str()) { (st.line_w / 1.6).max(1.0) } else { 1.0 };
    let sc = with_alpha(stroke_color(st), a);
    let fill = fill_fn(st, r, a);
    let b = |period: f32, n: u32| ((t / period).floor() as u32) % n;
    match st.shape.as_str() {
        "caption" => {
            let pts = rounded_rect_path(r, 7.0, p.side, 0.0, 0.0, 0.0, false);
            if st.shadow {
                soft_shadow(shapes, &pts);
            }
            shapes.push(Shape::Mesh(Arc::new(polygon_mesh(&pts, |q| fill(q).gamma_multiply(0.9)))));
        }
        "hand" => {
            let seed = b(0.18, 4) as f32;
            let c = r.center();
            let pts = ellipse(c, r.width() / 2.0 + 4.0, r.height() / 2.0 + 4.0, 72, |a, i| 1.8 * (noise(i as f32 * 0.37 + seed) - 0.5) + 0.8 * (3.0 * a).sin());
            if st.shadow {
                soft_shadow(shapes, &pts);
            }
            shapes.push(Shape::Mesh(Arc::new(polygon_mesh(&pts, &fill))));
            shapes.push(Shape::Path(PathShape::closed_line(pts.clone(), Stroke::new(sw, sc))));
            let inner = ellipse(c, r.width() / 2.0 + 1.0, r.height() / 2.0 + 1.0, 72, |_, i| 1.2 * (noise(i as f32 * 0.71 + seed + 3.0) - 0.5));
            shapes.push(Shape::Path(PathShape::closed_line(inner, Stroke::new(sw, sc.gamma_multiply(0.4)))));
            if st.tail {
                let tp = tail_point(p);
                let dir = (tp - c).normalized();
                let base = c + dir * ((r.width() / 2.0).min(r.height() / 2.0));
                shapes.push(Shape::line(vec![base, tp + dir * 6.0, tp + dir * 13.0 + vec2(dir.y, -dir.x) * 4.0], Stroke::new(sw, sc)));
            }
        }
        "pixel" => {
            let s = 4.0;
            let (x0, y0, x1, y1) = (r.min.x, r.min.y, r.max.x, r.max.y);
            let pts = vec![
                pos2(x0 + 2.0 * s, y0),
                pos2(x1 - 2.0 * s, y0),
                pos2(x1 - 2.0 * s, y0 + s),
                pos2(x1 - s, y0 + s),
                pos2(x1 - s, y0 + 2.0 * s),
                pos2(x1, y0 + 2.0 * s),
                pos2(x1, y1 - 2.0 * s),
                pos2(x1 - s, y1 - 2.0 * s),
                pos2(x1 - s, y1 - s),
                pos2(x1 - 2.0 * s, y1 - s),
                pos2(x1 - 2.0 * s, y1),
                pos2(x0 + 2.0 * s, y1),
                pos2(x0 + 2.0 * s, y1 - s),
                pos2(x0 + s, y1 - s),
                pos2(x0 + s, y1 - 2.0 * s),
                pos2(x0, y1 - 2.0 * s),
                pos2(x0, y0 + 2.0 * s),
                pos2(x0 + s, y0 + 2.0 * s),
                pos2(x0 + s, y0 + s),
                pos2(x0 + 2.0 * s, y0 + s),
            ];
            shapes.push(Shape::Mesh(Arc::new(polygon_mesh(&pts, &fill))));
            shapes.push(Shape::Path(PathShape::closed_line(pts, Stroke::new(2.0, sc))));
            if st.tail && p.side == Side::Above {
                let x = r.min.x + p.tail;
                for i in 0..3 {
                    let q = Rect::from_min_size(pos2(x - s * (1.5 - i as f32 * 0.5), r.max.y + i as f32 * s), vec2(s * (3.0 - i as f32), s));
                    shapes.push(Shape::rect_filled(q, 0.0, fill(q.center())));
                }
            }
        }
        "focus" | "recall" | "dark" | "dream" => {
            let c = r.center();
            let (rx, ry) = (r.width() / 2.0 + 6.0 * k, r.height() / 2.0 + 6.0 * k);
            let pts = if st.shape == "dream" {
                let n = (std::f32::consts::PI * (rx + ry) / 14.0).max(8.0) as usize;
                ellipse(c, rx, ry, n * 8, |a, _| 4.0 * ((n as f32 * a).sin().abs() - 0.5))
            } else {
                ellipse(c, rx, ry, 64, |_, _| 0.0)
            };
            if st.shadow && st.shape != "dark" {
                soft_shadow(shapes, &pts);
            }
            if st.shape == "dark" {
                let seed = b(0.12, 6) as f32;
                let outer = ellipse(c, rx + 3.0, ry + 3.0, 64, |_, i| 2.5 * (noise(i as f32 * 0.31 + seed) - 0.5));
                let oc = if st.frame != "default" { st.line_c } else { Color32::from_rgba_unmultiplied(0x3a, 0x3a, 0x3a, 204) };
                shapes.push(Shape::Mesh(Arc::new(polygon_mesh(&outer, |_| with_alpha(oc, a)))));
                let inner = ellipse(c, rx, ry, 64, |_, i| 1.5 * (noise(i as f32 * 0.53 + seed + 9.0) - 0.5));
                shapes.push(Shape::Mesh(Arc::new(polygon_mesh(&inner, |_| with_alpha(Color32::from_rgb(5, 5, 5), a)))));
            } else {
                shapes.push(Shape::Mesh(Arc::new(polygon_mesh(&pts, &fill))));
                shapes.push(Shape::Path(PathShape::closed_line(pts.clone(), Stroke::new(sw, sc))));
            }
            if st.shape == "focus" {
                let n = (std::f32::consts::PI * (rx + ry) / 2.4).round() as usize;
                let seed = b(0.1, 5) as f32;
                for i in 0..n {
                    let ang = i as f32 / n as f32 * std::f32::consts::TAU;
                    let d = vec2(ang.cos(), ang.sin());
                    let start = 2.0 + 2.5 * noise(i as f32 + seed);
                    let len = 4.0 + 6.0 * noise(i as f32 * 1.7 + seed + 2.0);
                    let o = 0.3 + 0.5 * noise(i as f32 * 2.3 + seed);
                    let p0 = c + vec2(d.x * (rx + start), d.y * (ry + start));
                    let p1 = p0 + d * len;
                    shapes.push(Shape::line_segment([p0, p1], Stroke::new(1.0, sc.gamma_multiply(o))));
                }
            }
            if st.shape == "recall" {
                let rot = t / 2.4 * std::f32::consts::TAU * 0.05;
                for i in 0..12 {
                    let a0 = i as f32 / 12.0 * std::f32::consts::TAU + rot;
                    let span = 0.35 + 0.2 * noise(i as f32);
                    let off = 3.0 + 4.0 * noise(i as f32 * 3.1);
                    let arc: Vec<Pos2> = (0..=8).map(|j| a0 + span * j as f32 / 8.0).map(|aa| c + vec2(aa.cos() * (rx + off), aa.sin() * (ry + off))).collect();
                    shapes.push(Shape::line(arc, Stroke::new(1.0, sc.gamma_multiply(0.6))));
                }
            }
            if st.shape == "dream" && st.tail {
                let tp = tail_point(p);
                let dir = (tp - c).normalized();
                let bob = 1.6 * (t * 3.0).sin();
                for (dist, ex, ey) in [(11.8, 6.5, 4.8), (25.4, 3.8, 2.8)] {
                    let q = tp + dir * (dist - 6.0) + vec2(0.0, bob);
                    let e = ellipse(q, ex, ey, 20, |_, _| 0.0);
                    shapes.push(Shape::Mesh(Arc::new(polygon_mesh(&e, &fill))));
                    shapes.push(Shape::Path(PathShape::closed_line(e, Stroke::new(sw, sc))));
                }
            } else if st.tail && st.shape != "dream" {
                let tp = tail_point(p);
                let dir = (tp - c).normalized();
                let perp = vec2(-dir.y, dir.x);
                let base = c + vec2(dir.x * rx * 0.92, dir.y * ry * 0.92);
                let tri = vec![base + perp * 7.0, tp + dir * 4.0, base - perp * 7.0];
                let col = if st.shape == "dark" { with_alpha(Color32::from_rgb(5, 5, 5), a) } else { fill(tp) };
                shapes.push(Shape::convex_polygon(tri.clone(), col, Stroke::NONE));
                if st.shape != "dark" {
                    shapes.push(Shape::line(tri, Stroke::new(sw, sc)));
                }
            }
        }
        "paper" => {
            let seed = b(0.5, 3) as f32;
            let mut pts = Vec::new();
            let n = ((r.width() + r.height()) / 3.0) as usize;
            let per = 2.0 * (r.width() + r.height());
            for i in 0..n {
                let d = i as f32 / n as f32 * per;
                let base = if d < r.width() {
                    pos2(r.min.x + d, r.min.y)
                } else if d < r.width() + r.height() {
                    pos2(r.max.x, r.min.y + d - r.width())
                } else if d < 2.0 * r.width() + r.height() {
                    pos2(r.max.x - (d - r.width() - r.height()), r.max.y)
                } else {
                    pos2(r.min.x, r.max.y - (d - 2.0 * r.width() - r.height()))
                };
                let j = 4.5 * (noise(i as f32 * 0.91 + seed) - 0.5);
                pts.push(base + vec2(j * 0.5, j * 0.5));
            }
            if st.shadow {
                soft_shadow(shapes, &pts);
            }
            shapes.push(Shape::Mesh(Arc::new(polygon_mesh(&pts, &fill))));
            shapes.push(Shape::Path(PathShape::closed_line(pts, Stroke::new(sw, sc.gamma_multiply(0.7)))));
        }
        "shout" => {
            let c = r.center();
            let (rx, ry) = (r.width() / 2.0 + 10.0, r.height() / 2.0 + 10.0);
            let per = std::f32::consts::PI * (rx + ry);
            let n = 2 * ((per / 16.0).round() as usize).max(12);
            let seed = b(0.08, 8) as f32;
            let pts: Vec<Pos2> = (0..n)
                .map(|i| {
                    let ang = i as f32 / n as f32 * std::f32::consts::TAU;
                    let spike = if i % 2 == 0 { 9.0 + 5.0 * noise(i as f32 * 1.3) } else { 0.0 };
                    let j = 1.1 * (noise(i as f32 + seed * 7.0) - 0.5) * 2.0;
                    c + vec2(ang.cos() * (rx + spike + j), ang.sin() * (ry + spike + j))
                })
                .collect();
            if st.shadow {
                soft_shadow(shapes, &pts);
            }
            shapes.push(Shape::Mesh(Arc::new(polygon_mesh(&pts, &fill))));
            shapes.push(Shape::Path(PathShape::closed_line(pts.clone(), Stroke::new(sw + 1.0, sc))));
            let inner: Vec<Pos2> = pts.iter().map(|q| c + (*q - c) * 0.94).collect();
            shapes.push(Shape::Path(PathShape::closed_line(inner, Stroke::new(sw, sc.gamma_multiply(0.5)))));
        }
        _ => {
            // box
            let rad = (st.radius * k).round();
            let (tw, th) = (if st.shape == "box" && !st.grad && st.frame == "default" { 15.5 } else { 18.0 }, 9.0);
            let pts = rounded_rect_path(r, rad, p.side, p.tail, tw, th, st.tail);
            if st.shadow {
                soft_shadow(shapes, &pts);
            }
            shapes.push(Shape::Mesh(Arc::new(polygon_mesh(&pts, &fill))));
            outline(shapes, pts, st, a);
        }
    }
}

fn image_mesh(tex: &egui::TextureHandle, r: Rect, uv: Rect, a: f32) -> Shape {
    let mut m = Mesh::with_texture(tex.id());
    m.add_rect_with_uv(r, uv, Color32::WHITE.gamma_multiply(a));
    Shape::mesh(m)
}

fn corner_images(shapes: &mut Vec<Shape>, im: &BbImages, st: &Style, r: Rect, el: f32, a: f32) {
    let cs = st.c_size;
    let n = match st.c_over.as_str() {
        "out" => -cs,
        "in" => 0.0,
        _ => -cs / 2.0,
    };
    let pop = if st.c_pop {
        let t = (el / 340.0).clamp(0.0, 1.0);
        Ease(0.3, 1.6, 0.5, 1.0).at(t)
    } else {
        1.0
    };
    let full = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    for (img, corner) in [(&im.tl, 0), (&im.tr, 1), (&im.bl, 2), (&im.br, 3)] {
        let Some(t) = img else { continue };
        let x = if corner % 2 == 0 { r.min.x + n } else { r.max.x - n - cs };
        let y = if corner < 2 { r.min.y + n } else { r.max.y - n - cs };
        let q = Rect::from_min_size(pos2(x, y), vec2(cs, cs));
        let q = Rect::from_center_size(q.center(), q.size() * pop);
        shapes.push(image_mesh(t, q, full, a));
    }
}

fn nine_slice(shapes: &mut Vec<Shape>, tex: &egui::TextureHandle, r: Rect, slice: f32, w: f32, a: f32) {
    let [tw, th] = tex.resolution();
    let (tw, th) = (tw as f32, th as f32);
    let su = (slice / tw).min(0.49);
    let sv = (slice / th).min(0.49);
    let xs = [r.min.x, r.min.x + w, r.max.x - w, r.max.x];
    let ys = [r.min.y, r.min.y + w, r.max.y - w, r.max.y];
    let us = [0.0, su, 1.0 - su, 1.0];
    let vs = [0.0, sv, 1.0 - sv, 1.0];
    let mut m = Mesh::with_texture(tex.id());
    for j in 0..3 {
        for i in 0..3 {
            let q = Rect::from_min_max(pos2(xs[i], ys[j]), pos2(xs[i + 1], ys[j + 1]));
            if q.width() <= 0.0 || q.height() <= 0.0 {
                continue;
            }
            let uv = Rect::from_min_max(pos2(us[i], vs[j]), pos2(us[i + 1], vs[j + 1]));
            m.add_rect_with_uv(q, uv, Color32::WHITE.gamma_multiply(a));
        }
    }
    shapes.push(Shape::mesh(m));
}

/// Draw the text galley with the style's text effect.
fn text_fx(shapes: &mut Vec<Shape>, g: &Arc<Galley>, uvn: Vec2, pos: Pos2, st: &Style, el: f32, fg: Color32, a: f32) {
    let r = el * st.speed_t.max(0.3) - st.appear_ms() * 0.0;
    let fx = st.text_fx.as_str();
    if fx == "none" || fx == "glitch" {
        let mut base = a;
        if fx == "glitch" {
            let e = (r / 40.0).floor();
            let t = 9.0 * (1.0 - r / 700.0).max(0.0) + if (e as i64) % 20 < 3 && r > 900.0 { 6.0 } else { 0.0 };
            if t > 0.0 {
                base *= 0.45;
                let o = (55.0 * noise(e + 9.0)).floor();
                let aa = (100.0 - o - 25.0 - (25.0 * noise(e + 19.0)).floor()).max(0.0);
                let h = g.size().y;
                shapes.push(colored_galley(g, uvn, pos + vec2((noise(e) - 0.5) * t, 0.0), Color32::from_rgb(0x7a, 0x7a, 0x7a), a, None));
                shapes.push(colored_galley(g, uvn, pos + vec2((noise(e + 50.0) - 0.5) * t, 0.0), fg, a, Some((0.0, h * o / 100.0))));
                shapes.push(colored_galley(g, uvn, pos + vec2((noise(e + 70.0) - 0.5) * 1.2 * t, 0.0), fg, a, Some((h * o / 100.0, h * (1.0 - aa / 100.0)))));
            }
        }
        shapes.push(colored_galley(g, uvn, pos, fg, base, None));
        return;
    }
    // Per-glyph effects: rebuild the meshes with per-quad offsets/alpha.
    let mut idx = 0usize;
    let mut cursor: Option<Pos2> = None;
    let visible = if fx == "type" { ((r - 120.0).max(0.0) / 70.0).floor() as usize } else { usize::MAX };
    let mut mesh = Mesh::default();
    for row in &g.rows {
        let vis = &row.row.visuals;
        let verts = &vis.mesh.vertices;
        let range = vis.glyph_vertex_range.clone();
        let glyphs: Vec<&egui::epaint::text::Glyph> = row.row.glyphs.iter().collect();
        // Each glyph owns the vertices from its first_vertex to the next glyph's.
        let mut gi_quad: Vec<(usize, usize)> = Vec::new();
        for (gi, gl) in glyphs.iter().enumerate() {
            let start = gl.first_vertex as usize;
            let end = glyphs.get(gi + 1).map(|n| n.first_vertex as usize).unwrap_or(range.end).min(range.end);
            let mut q = start.max(range.start);
            while q + 4 <= end {
                gi_quad.push((gi, q));
                q += 4;
            }
        }
        for (gi, q) in gi_quad {
            let i = idx + gi;
            let (mut dx, mut dy, mut al) = (0.0f32, 0.0f32, 1.0f32);
            match fx {
                "type" => {
                    if i >= visible {
                        continue;
                    }
                }
                "blur" => {
                    let t = ((r - 100.0 - 70.0 * i as f32) / 280.0).clamp(0.0, 1.0);
                    al = t;
                    dy = 1.5 * (1.0 - t);
                }
                "wave" => dy = 2.4 * (std::f32::consts::TAU * r / 1200.0 - 0.55 * i as f32).sin(),
                "shake" => {
                    let e = (r / 50.0).floor();
                    dx = 2.4 * (noise(13.0 * e + i as f32) - 0.5);
                    dy = 2.4 * (noise(17.0 * e + i as f32 + 5.0) - 0.5);
                }
                _ => {}
            }
            let base = mesh.vertices.len() as u32;
            for v in &verts[q..q + 4] {
                let mut v = *v;
                v.pos = pos + row.pos.to_vec2() + v.pos.to_vec2() + vec2(dx, dy);
                v.uv = pos2(v.uv.x * uvn.x, v.uv.y * uvn.y);
                v.color = with_alpha(fg, a * al);
                mesh.vertices.push(v);
            }
            mesh.indices.extend([base, base + 1, base + 2, base + 2, base + 1, base + 3]);
            if fx == "type" {
                let gl = glyphs[gi];
                cursor = Some(pos + row.pos.to_vec2() + vec2(gl.pos.x + gl.advance_width, gl.pos.y - gl.font_ascent));
            }
        }
        idx += row.row.glyphs.len();
    }
    if !mesh.vertices.is_empty() {
        mesh.texture_id = egui::TextureId::default();
        shapes.push(Shape::mesh(mesh));
    }
    if fx == "type" {
        let total = idx;
        let done = visible >= total;
        let blink_on = !done || ((r / 450.0) as i64) % 2 == 0;
        let c = cursor.unwrap_or(pos + vec2(0.0, 0.0));
        if blink_on {
            let h = st.font_px() * 1.05;
            shapes.push(Shape::rect_filled(Rect::from_min_size(c + vec2(1.0, 0.0), vec2(1.5, h)), 0.0, with_alpha(fg, a)));
        }
    }
}

fn colored_galley(g: &Arc<Galley>, uvn: Vec2, pos: Pos2, color: Color32, a: f32, clip_y: Option<(f32, f32)>) -> Shape {
    let mut mesh = Mesh::default();
    for row in &g.rows {
        let vis = &row.row.visuals;
        for tri in vis.mesh.indices.chunks(3) {
            let vs: Vec<Vertex> = tri.iter().map(|&i| vis.mesh.vertices[i as usize]).collect();
            if let Some((y0, y1)) = clip_y {
                let cy = row.pos.y + (vs[0].pos.y + vs[1].pos.y + vs[2].pos.y) / 3.0;
                if cy < y0 || cy > y1 {
                    continue;
                }
            }
            let base = mesh.vertices.len() as u32;
            for mut v in vs {
                v.pos = pos + row.pos.to_vec2() + v.pos.to_vec2();
                v.uv = pos2(v.uv.x * uvn.x, v.uv.y * uvn.y);
                v.color = with_alpha(color, a);
                mesh.vertices.push(v);
            }
            mesh.indices.extend([base, base + 1, base + 2]);
        }
    }
    Shape::mesh(mesh)
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shadow_fades_continuously_below_the_box() {
        let r = Rect::from_min_size(Pos2::ZERO, vec2(120.0, 44.0));
        let pts = rounded_rect_path(r, 12.0, Side::Above, 60.0, 16.0, 9.0, false);
        let (rect, image) = shadow_image(&pts).unwrap();
        let first = ((r.bottom() - rect.top()) / 2.0) as usize;
        let column: Vec<_> = image.pixels().chunks_exact(image.width()).skip(first).map(|row| row[row.len() / 2].a()).collect();
        assert!(column[0] > 40 && column.last() == Some(&0));
        assert!(column.windows(2).all(|v| v[0] >= v[1] && v[0] - v[1] <= 8));
        assert!(column.windows(2).filter(|v| v[0] != v[1]).count() >= 12);
    }
}
