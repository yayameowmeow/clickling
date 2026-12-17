// SPDX-License-Identifier: GPL-3.0-or-later
//! Head-pat particles (hearts, notes, anger marks, sweat, sparkles, Zs and
//! the character's own pat images).

use crate::anim::{Ease, Key, key, sample_keys};
use crate::img;
use clickling_core::js::Obj;
use egui::{Color32, Pos2, Rect, Shape, TextureHandle, pos2, vec2};
use serde_json::Value;
use std::collections::HashMap;
use tiny_skia::{FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform};

#[derive(Clone, Copy)]
enum Prim {
    F(&'static str),
    S(&'static str, f32, f32),
    E(f32, f32, f32, f32, f32),
}
use Prim::*;

fn shapes(kind: &str, v: usize) -> Vec<Prim> {
    match kind {
        "note" => match v % 4 {
            0 => vec![S("M58 72 V 12", 7.0, 0.0), E(46.0, 74.0, 16.0, 12.0, -18.0)],
            1 => vec![S("M50 72 V 12 C 54 24 66 28 72 38 C 77 46 74 56 68 62 C 71 52 68 44 58 40", 7.0, 0.0), E(38.0, 74.0, 16.0, 12.0, -18.0)],
            2 => vec![
                S("M36 74 V 24 L 80 15 V 64", 7.0, 0.0),
                F("M36 22 L 80 13 L 80 29 L 36 38 Z"),
                E(26.0, 76.0, 14.0, 11.0, -18.0),
                E(70.0, 67.0, 14.0, 11.0, -18.0),
            ],
            _ => vec![
                S("M30 76 V 26 L 82 17 V 66", 7.0, 0.0),
                F("M30 24 L 82 15 L 82 27 L 30 36 Z M30 40 L 82 31 L 82 43 L 30 52 Z"),
                E(20.0, 78.0, 13.0, 10.0, -18.0),
                E(72.0, 69.0, 13.0, 10.0, -18.0),
            ],
        },
        "anger" => (0..4).map(|i| S("M34 8 Q 34 34 8 34", 13.0, 90.0 * i as f32)).collect(),
        "sweat" => vec![F("M52 8 C 63 28 80 44 80 63 C 80 80 67 92 52 92 C 37 92 24 80 24 63 C 24 44 41 28 52 8 Z")],
        "sparkle" => vec![F("M50 6 C 53 32 58 42 86 50 C 58 58 53 68 50 94 C 47 68 42 58 14 50 C 42 42 47 32 50 6 Z")],
        "sleepy" => vec![S("M28 26 H 72 L 28 74 H 72", 14.0, 0.0)],
        _ => vec![F("M50 86 C 22 66 9 51 9 34 C 9 21 19 11 32 11 C 40 11 46 15 50 22 C 54 15 60 11 68 11 C 81 11 91 21 91 34 C 91 51 78 66 50 86 Z")],
    }
}

fn variants(kind: &str) -> usize {
    if kind == "note" { 4 } else { 1 }
}

/// Parse the small SVG path subset used above (absolute M L H V C Q Z).
fn path(d: &str) -> Option<tiny_skia::Path> {
    let mut pb = PathBuilder::new();
    let toks: Vec<&str> = d.split_whitespace().collect();
    let mut i = 0;
    let (mut x, mut y) = (0.0f32, 0.0f32);
    let mut cmd = 'M';
    let num = |s: &str| s.trim_start_matches(|c: char| c.is_ascii_alphabetic()).parse::<f32>().ok();
    while i < toks.len() {
        let t = toks[i];
        if let Some(c) = t.chars().next().filter(|c| c.is_ascii_alphabetic()) {
            cmd = c;
            if t.len() == 1 {
                i += 1;
                if cmd == 'Z' {
                    pb.close();
                }
                continue;
            }
        }
        let mut take = |n: usize| -> Option<Vec<f32>> {
            let v: Option<Vec<f32>> = (0..n).map(|k| toks.get(i + k).and_then(|s| num(s))).collect();
            i += n;
            v
        };
        match cmd {
            'M' => {
                let v = take(2)?;
                (x, y) = (v[0], v[1]);
                pb.move_to(x, y);
                cmd = 'L';
            }
            'L' => {
                let v = take(2)?;
                (x, y) = (v[0], v[1]);
                pb.line_to(x, y);
            }
            'H' => {
                x = take(1)?[0];
                pb.line_to(x, y);
            }
            'V' => {
                y = take(1)?[0];
                pb.line_to(x, y);
            }
            'C' => {
                let v = take(6)?;
                pb.cubic_to(v[0], v[1], v[2], v[3], v[4], v[5]);
                (x, y) = (v[4], v[5]);
            }
            'Q' => {
                let v = take(4)?;
                pb.quad_to(v[0], v[1], v[2], v[3]);
                (x, y) = (v[2], v[3]);
            }
            'Z' => {
                pb.close();
                i += 1;
            }
            _ => i += 1,
        }
    }
    pb.finish()
}

fn rgba(c: Color32) -> tiny_skia::Color {
    tiny_skia::Color::from_rgba8(c.r(), c.g(), c.b(), c.a())
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct SpriteKey {
    kind: String,
    v: usize,
    fill: [u8; 4],
    line: [u8; 4],
    edge: u8,
    line_w: u32,
    glow: u32,
    px: u32,
}

/// Rasterize a particle glyph. Returns (image, display scale factor).
fn raster(kind: &str, v: usize, fill: Color32, line: Color32, edge: &str, line_w: f32, glow_size: f32, px: u32) -> (image::RgbaImage, f32) {
    let l = if edge == "line" { line_w.max(1.0) } else { 0.0 };
    let glow_pad = if edge == "glow" { (3.2 * glow_size).round() } else { 0.0 };
    let p = 6.0 + l + glow_pad;
    let vb = 100.0 + 2.0 * p;
    let scale_disp = vb / (100.0 + 2.0 * (6.0 + l));
    let res = ((px as f32) * scale_disp).round().max(8.0) as u32;
    let mut pm = Pixmap::new(res, res).unwrap();
    let s = res as f32 / vb;
    let base = Transform::from_translate(p, p).post_scale(s, s);
    let draw = |pm: &mut Pixmap, col: Color32, widen: f32, fill_pass: bool| {
        let mut paint = Paint::default();
        paint.set_color(rgba(col));
        paint.anti_alias = true;
        for prim in shapes(kind, v) {
            match prim {
                F(d) => {
                    if let Some(pa) = path(d) {
                        pm.fill_path(&pa, &paint, FillRule::Winding, base, None);
                        if widen > 0.0 {
                            let st = Stroke { width: widen, line_join: LineJoin::Round, line_cap: LineCap::Round, ..Default::default() };
                            pm.stroke_path(&pa, &paint, &st, base, None);
                        }
                    }
                }
                S(d, w, rot) => {
                    if let Some(pa) = path(d) {
                        let t = base.pre_concat(Transform::from_rotate_at(rot, 50.0, 50.0));
                        let st = Stroke { width: w + widen, line_join: LineJoin::Round, line_cap: LineCap::Round, ..Default::default() };
                        pm.stroke_path(&pa, &paint, &st, t, None);
                    }
                }
                E(cx, cy, rx, ry, rot) => {
                    if let Some(r) = tiny_skia::Rect::from_xywh(cx - rx, cy - ry, 2.0 * rx, 2.0 * ry) {
                        let pa = PathBuilder::from_oval(r).unwrap();
                        let t = base.pre_concat(Transform::from_rotate_at(rot, cx, cy));
                        pm.fill_path(&pa, &paint, FillRule::Winding, t, None);
                        if widen > 0.0 {
                            let st = Stroke { width: widen, line_join: LineJoin::Round, ..Default::default() };
                            pm.stroke_path(&pa, &paint, &st, t, None);
                        }
                    }
                }
            }
            let _ = fill_pass;
        }
    };
    if edge == "line" {
        draw(&mut pm, line, 2.0 * l, false);
    }
    draw(&mut pm, fill, 0.0, true);
    // tiny-skia pixmaps are premultiplied RGBA.
    let mut out = image::RgbaImage::from_raw(res, res, pm.data().to_vec()).unwrap();
    if edge == "glow" {
        let a: Vec<f32> = out.pixels().map(|p| p[3] as f32 / 255.0).collect();
        let g = img::blur(&a, res as usize, res as usize, glow_size * s);
        let op = (0.6 + 0.03 * glow_size).min(0.95);
        let mut glow = image::RgbaImage::new(res, res);
        for (px_, gv) in glow.pixels_mut().zip(&g) {
            let al = (gv * op).clamp(0.0, 1.0);
            *px_ = image::Rgba([(line.r() as f32 * al) as u8, (line.g() as f32 * al) as u8, (line.b() as f32 * al) as u8, (al * 255.0) as u8]);
        }
        // source over glow (premultiplied)
        for (d, s) in glow.pixels_mut().zip(out.pixels()) {
            let sa = s[3] as f32 / 255.0;
            for c in 0..4 {
                d[c] = (s[c] as f32 + d[c] as f32 * (1.0 - sa)).min(255.0) as u8;
            }
        }
        out = glow;
    }
    (out, scale_disp)
}

struct Particle {
    tex: TextureHandle,
    disp: f32,
    keys: Vec<Key<5>>,
    start: f64,
    dur: f64,
    center: Pos2,
}

pub struct Fx {
    parts: Vec<Particle>,
    cache: HashMap<SpriteKey, (TextureHandle, f32)>,
    side: f32,
    side_at: [f64; 2],
    counters: [usize; 2],
    last_kinds: Vec<usize>,
    last_vars: HashMap<String, Vec<usize>>,
    pending: Vec<(f64, String, f32, usize)>,
}

impl Default for Fx {
    fn default() -> Self {
        Fx { parts: Vec::new(), cache: HashMap::new(), side: 1.0, side_at: [-9.0; 2], counters: [0; 2], last_kinds: Vec::new(), last_vars: HashMap::new(), pending: Vec::new() }
    }
}

fn anchors(kind: &str) -> &'static [[f32; 2]] {
    match kind {
        "sparkle" => &[[-0.06, 0.05], [0.02, 0.25], [-0.02, 0.45]],
        "sweat" => &[[0.04, 0.28], [0.07, 0.4]],
        "anger" => &[[0.14, 0.05], [0.19, 0.13]],
        "sleepy" => &[[0.0, 0.04], [0.04, 0.13]],
        _ => &[[0.05, 0.04], [0.11, 0.2], [0.07, 0.36]],
    }
}

fn motion(kind: &str, e: f32, t: f32) -> Vec<Key<5>> {
    let k = |o: f32, v: [f32; 5]| key(o, v, Ease::LINEAR);
    match kind {
        "note" => vec![
            k(0.0, [0.0, 0.0, 0.6, -10.0 * e, 0.0]),
            k(0.14, [4.0 * e * t, -16.0 * t, 1.0, -12.0 * e, 1.0]),
            k(0.3, [8.0 * e * t, -28.0 * t, 1.0, 10.0 * e, 1.0]),
            k(0.48, [12.0 * e * t, -46.0 * t, 1.0, -12.0 * e, 0.95]),
            k(0.64, [16.0 * e * t, -60.0 * t, 1.0, 10.0 * e, 0.7]),
            k(0.82, [20.0 * e * t, -80.0 * t, 0.95, -8.0 * e, 0.35]),
            k(1.0, [23.0 * e * t, -98.0 * t, 0.9, 0.0, 0.0]),
        ],
        "anger" => vec![
            k(0.0, [0.0, 0.0, 0.0, 0.0, 0.0]),
            k(0.1, [0.0, -3.0 * t, 1.3, 0.0, 1.0]),
            k(0.22, [2.0 * e * t, -7.0 * t, 0.88, 0.0, 1.0]),
            k(0.34, [-2.0 * e * t, -11.0 * t, 1.2, 0.0, 1.0]),
            k(0.48, [2.0 * e * t, -15.0 * t, 0.9, 0.0, 0.95]),
            k(0.64, [0.0, -20.0 * t, 1.12, 0.0, 0.7]),
            k(0.82, [0.0, -27.0 * t, 0.95, 0.0, 0.35]),
            k(1.0, [0.0, -34.0 * t, 0.75, 0.0, 0.0]),
        ],
        "sweat" => vec![
            k(0.0, [0.0, -6.0 * t, 0.3, 0.0, 0.0]),
            k(0.14, [0.0, 0.0, 1.0, 0.0, 1.0]),
            k(0.4, [e * t, 12.0 * t, 1.0, 0.0, 1.0]),
            k(0.7, [2.0 * e * t, 28.0 * t, 1.04, 0.0, 0.7]),
            k(1.0, [3.0 * e * t, 46.0 * t, 0.9, 0.0, 0.0]),
        ],
        "sparkle" => vec![
            k(0.0, [0.0, 0.0, 0.3, 0.0, 0.0]),
            k(0.2, [2.0 * e * t, -8.0 * t, 0.75, 0.0, 1.0]),
            k(0.55, [5.0 * e * t, -22.0 * t, 1.0, 0.0, 0.9]),
            k(1.0, [8.0 * e * t, -38.0 * t, 1.3, 0.0, 0.0]),
        ],
        "sleepy" => vec![
            k(0.0, [0.0, 0.0, 0.45, 8.0 * e, 0.0]),
            k(0.16, [6.0 * e * t, -12.0 * t, 0.65, 8.0 * e, 1.0]),
            k(0.42, [22.0 * e * t, -38.0 * t, 0.9, -6.0 * e, 1.0]),
            k(0.7, [14.0 * e * t, -66.0 * t, 1.1, 8.0 * e, 0.6]),
            k(1.0, [30.0 * e * t, -100.0 * t, 1.3, -4.0 * e, 0.0]),
        ],
        _ => vec![
            k(0.0, [0.0, 0.0, 0.6, 0.0, 0.0]),
            k(0.16, [2.0 * e * t, -16.0 * t, 1.0, 3.0 * e, 1.0]),
            k(0.3, [4.0 * e * t, -32.0 * t, 1.12, 6.0 * e, 1.0]),
            k(0.42, [6.0 * e * t, -48.0 * t, 0.96, 3.0 * e, 1.0]),
            k(0.58, [8.0 * e * t, -66.0 * t, 1.0, 0.0, 0.9]),
            k(0.8, [9.0 * e * t, -88.0 * t, 0.95, -3.0 * e, 0.45]),
            k(1.0, [10.0 * e * t, -112.0 * t, 0.85, -5.0 * e, 0.0]),
        ],
    }
}

fn base_ms(kind: &str) -> f32 {
    match kind {
        "anger" => 1000.0,
        "sweat" => 1150.0,
        "sparkle" => 950.0,
        "sleepy" => 1500.0,
        "note" => 1250.0,
        _ => 1200.0,
    }
}

const CANDY: [&str; 7] = ["#ff8fb1", "#ffb36b", "#ffe066", "#8ee6c4", "#7cc8ff", "#b9a2ff", "#ff9ee8"];

fn hsl(h: f32, s: f32, l: f32) -> Color32 {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = h / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r, g, b) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    Color32::from_rgb(((r + m) * 255.0) as u8, ((g + m) * 255.0) as u8, ((b + m) * 255.0) as u8)
}

/// What the pet passes to spawn particles.
pub struct SpawnEnv<'a> {
    pub c: &'a Obj,
    /// Head box (TALK box with h·0.55) in window points.
    pub head: Rect,
    pub size: f32,
    pub ppp: f32,
    pub now: f64,
    /// Pat images (img1..3) as egui textures.
    pub images: [Option<&'a TextureHandle>; 3],
}

impl Fx {
    pub fn active(&self) -> bool {
        !self.parts.is_empty() || !self.pending.is_empty()
    }

    fn pick_no_three(last: &mut Vec<usize>, n: usize) -> usize {
        let banned = if last.len() >= 2 && last[last.len() - 1] == last[last.len() - 2] { Some(last[last.len() - 1]) } else { None };
        let choices: Vec<usize> = (0..n).filter(|i| Some(*i) != banned || n == 1).collect();
        let i = choices[rand::random_range(0..choices.len())];
        last.push(i);
        if last.len() > 4 {
            last.remove(0);
        }
        i
    }

    /// Spawn one particle (auto = from rubbing).
    pub fn spawn(&mut self, ctx: &egui::Context, env: &SpawnEnv, auto: bool) {
        if self.parts.len() >= 24 {
            return;
        }
        let kinds: Vec<String> = env
            .c
            .get("petKinds")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|k| k.as_str().map(String::from)).collect())
            .unwrap_or_else(|| vec!["heart".into()])
            .into_iter()
            .filter(|k| match k.strip_prefix("img") {
                Some(n) => n.parse::<usize>().ok().is_some_and(|i| (1..=3).contains(&i) && env.images[i - 1].is_some()),
                None => true,
            })
            .collect();
        if kinds.is_empty() {
            return;
        }
        // Alternate sides; skip a side used within 420 ms for auto spawns.
        self.side = -self.side;
        let si = if self.side < 0.0 { 0 } else { 1 };
        if auto && env.now - self.side_at[si] < 0.42 {
            self.side = -self.side;
        }
        let si = if self.side < 0.0 { 0 } else { 1 };
        self.side_at[si] = env.now;
        let ki = Self::pick_no_three(&mut self.last_kinds, kinds.len());
        let kind = kinds[ki].clone();
        self.spawn_kind(ctx, env, &kind, self.side, None);
        if kind == "note" {
            self.pending.push((env.now + 0.26, kind, self.side, 1));
        }
    }

    fn spawn_kind(&mut self, ctx: &egui::Context, env: &SpawnEnv, kind: &str, side: f32, extra: Option<usize>) {
        let c = env.c;
        let g = |k: &str, d: f64| c.get(k).and_then(Value::as_f64).unwrap_or(d) as f32;
        let s = |k: &str, d: &str| c.get(k).and_then(Value::as_str).unwrap_or(d).to_string();
        let t = (env.size / 200.0).max(0.3);
        let mut kpx = g("petSize", 26.0) * (env.size / 200.0).max(0.3);
        if s("petSizeMode", "random") != "fixed" {
            kpx *= 0.7 + 0.6 * rand::random::<f32>();
        }
        let motion_kind = if kind.starts_with("img") { "heart" } else { kind };
        let si = if side < 0.0 { 0 } else { 1 };
        let anchors = anchors(motion_kind);
        let v = extra.map(|e| self.counters[si] + e).unwrap_or_else(|| {
            let v = self.counters[si];
            self.counters[si] += 1;
            v
        });
        let [mut fx, mut fy] = anchors[v % anchors.len()];
        fx += 0.03 * rand::random::<f32>();
        fy += 0.05 * rand::random::<f32>();
        let h = env.head;
        let x = if side < 0.0 { h.min.x + h.width() * fx } else { h.min.x + h.width() * (1.0 - fx) };
        let y = h.min.y + h.height() * fy;
        let dur = base_ms(motion_kind) * (g("petSpeed", 1100.0).max(400.0) / 1100.0) * (0.9 + 0.2 * rand::random::<f32>());
        let edge = s("petEdge", "glow");
        let line_w = g("petLineW", 0.0);
        let glow_size = g("petGlowSize", 5.0);
        let (tex, disp) = if let Some(n) = kind.strip_prefix("img").and_then(|n| n.parse::<usize>().ok()) {
            let Some(t) = env.images[n - 1] else { return };
            (t.clone(), 1.0)
        } else {
            let mode = s("petColorMode", "one");
            let fill_s = s("petFill", "#ffffff");
            let fill = match mode.as_str() {
                "each" => c.get("petKindColors").and_then(|m| m.get(kind)).and_then(Value::as_str).map(String::from).unwrap_or(fill_s),
                "candy" => CANDY[rand::random_range(0..CANDY.len())].to_string(),
                _ => fill_s,
            };
            let fill = if mode == "rainbow" { hsl(rand::random::<f32>() * 360.0, 0.88, 0.62) } else { crate::bubble::color(&fill).unwrap_or(Color32::WHITE) };
            let follow = c.get("petLineFollow") == Some(&Value::Bool(true)) && mode != "one";
            let line = if follow { fill } else { crate::bubble::color(&s("petLine", "#ffffff")).unwrap_or(Color32::WHITE) };
            let nv = variants(kind);
            let var = {
                let last = self.last_vars.entry(kind.to_string()).or_default();
                Self::pick_no_three(last, nv)
            };
            let px = ((kpx * env.ppp / 8.0).ceil() * 8.0) as u32;
            let lw = if edge == "line" { line_w.max(1.0) } else { 0.0 };
            let key = SpriteKey {
                kind: kind.to_string(),
                v: var,
                fill: fill.to_array(),
                line: line.to_array(),
                edge: match edge.as_str() {
                    "glow" => 1,
                    "line" => 2,
                    _ => 0,
                },
                line_w: (lw * 10.0) as u32,
                glow: (glow_size * 10.0) as u32,
                px,
            };
            if let Some(t) = self.cache.get(&key) {
                t.clone()
            } else {
                let (im, disp) = raster(kind, var, fill, line, &edge, lw, glow_size, px);
                let ci = egui::ColorImage::from_rgba_premultiplied([im.width() as usize, im.height() as usize], im.as_raw());
                let tex = ctx.load_texture(format!("fx-{kind}-{var}-{px}"), ci, egui::TextureOptions::LINEAR);
                self.cache.insert(key, (tex.clone(), disp));
                if self.cache.len() > 64 {
                    // Simple bound on cached sprites.
                    let k = self.cache.keys().next().cloned().unwrap();
                    self.cache.remove(&k);
                }
                (tex, disp)
            }
        };
        self.parts.push(Particle { tex, disp: kpx * disp, keys: motion(motion_kind, side, t), start: env.now, dur: dur as f64 / 1000.0, center: pos2(x, y) });
    }

    pub fn paint(&mut self, ctx: &egui::Context, painter: &egui::Painter, env: &SpawnEnv) {
        let now = env.now;
        let due: Vec<(f64, String, f32, usize)> = self.pending.iter().filter(|p| p.0 <= now).cloned().collect();
        self.pending.retain(|p| p.0 > now);
        for (_, kind, side, extra) in due {
            self.spawn_kind(ctx, env, &kind, side, if extra > 0 { Some(extra) } else { None });
        }
        self.parts.retain(|p| now < p.start + p.dur);
        for p in &self.parts {
            let t = (((now - p.start) / p.dur) as f32).clamp(0.0, 1.0);
            let [dx, dy, sc, rot, op] = sample_keys(&p.keys, t);
            let half = p.disp * sc / 2.0;
            let c = p.center + vec2(dx, dy);
            let (s, co) = rot.to_radians().sin_cos();
            let corner = |x: f32, y: f32| c + vec2(x * co - y * s, x * s + y * co);
            let mut m = egui::epaint::Mesh::with_texture(p.tex.id());
            let col = Color32::WHITE.gamma_multiply(op.clamp(0.0, 1.0));
            let pts = [corner(-half, -half), corner(half, -half), corner(half, half), corner(-half, half)];
            let uvs = [pos2(0.0, 0.0), pos2(1.0, 0.0), pos2(1.0, 1.0), pos2(0.0, 1.0)];
            for i in 0..4 {
                m.vertices.push(egui::epaint::Vertex { pos: pts[i], uv: uvs[i], color: col });
            }
            m.indices.extend([0, 1, 2, 0, 2, 3]);
            painter.add(Shape::mesh(m));
        }
    }
}
