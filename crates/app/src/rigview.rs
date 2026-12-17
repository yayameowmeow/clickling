// SPDX-License-Identifier: GPL-3.0-or-later
//! Rig parts (ears, tails, hair strands, wings, props): spring physics,
//! bone chains and mesh deformation.

use crate::anim::{smooth, smoother};
use crate::gfx::{Affine, DrawList, Mode, TexId, Textures, Vertex};
use crate::img::Decoded;
use clickling_core::js::Obj;
use egui::Pos2;
use image::RgbaImage;
use serde_json::Value;
use std::collections::HashMap;
use std::f32::consts::{PI, TAU};

const DT: f64 = 1.0 / 240.0;
const DEG: f32 = PI / 180.0;
const MINB: f32 = 20.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Follow {
    Fixed,
    Head,
    NoPet,
}

/// Options for lifting (taken from the character's lift* fields).
#[derive(Clone, Default, Debug)]
pub struct LiftOpts {
    pub still: Vec<String>,
    pub hide: Vec<String>,
    pub only: Vec<String>,
    pub amt: HashMap<String, f32>,
    pub aux: HashMap<String, (Option<f32>, Option<f32>)>,
    pub sad: Vec<String>,
}

impl LiftOpts {
    pub fn from_char(c: &Obj) -> LiftOpts {
        let list = |k: &str| -> Vec<String> { c.get(k).and_then(Value::as_array).map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default() };
        let mut amt = HashMap::new();
        if let Some(m) = c.get("liftAmt").and_then(Value::as_object) {
            for (k, v) in m {
                if let Some(x) = v.as_f64() {
                    amt.insert(k.clone(), x as f32);
                }
            }
        }
        let mut aux = HashMap::new();
        if let Some(m) = c.get("liftAux").and_then(Value::as_object) {
            for (k, v) in m {
                let g = |n: &str| v.get(n).and_then(Value::as_f64).map(|x| x as f32);
                aux.insert(k.clone(), (g("drop"), g("spd")));
            }
        }
        LiftOpts { still: list("liftStill"), hide: list("liftHide"), only: list("liftOnly"), amt, aux, sad: list("liftSad") }
    }
}

#[derive(Clone, Copy, Default, Debug)]
struct Spr {
    a: f32,
    v: f32,
}

fn h(s: &mut Spr, target: f32, k: f32, c: f32) {
    let z = DT as f32;
    s.v += (k * (target - s.a) - c * s.v) * z;
    s.a += s.v * z;
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

struct W {
    k: f32,
    c: f32,
    tk: f32,
    tc: f32,
    follow: f32,
    bend: f32,
}

fn wparams(bounce: f32, soft: f32) -> W {
    let r = bounce / 100.0;
    let i = soft / 100.0;
    let k = lerp(260.0, 50.0, r);
    let c = 2.0 * lerp(0.75, 0.2, r) * k.sqrt();
    let tk = k * lerp(0.9, 0.2, i);
    let tc = 2.0 * lerp(0.75, 0.25, i) * tk.sqrt();
    W { k, c, tk, tc, follow: lerp(1.0, 1.6, i), bend: lerp(0.8, 1.8, i) }
}

fn g(t: f32, k0: f32, k1: f32, z0: f32, z1: f32) -> (f32, f32) {
    let k = lerp(k0, k1, t);
    (k, 2.0 * lerp(z0, z1, t) * k.sqrt())
}

#[derive(Clone, Default)]
struct State {
    press: f32,
    kick: f32,
    ears: [Spr; 2],
    ear_tip: [Spr; 2],
    ew: [Spr; 2],
    ew_t: [Spr; 2],
    tail_base: Spr,
    tail_tip: Spr,
    tw: Spr,
    tw_t: Spr,
    wing: [Spr; 2],
    wing_tip: [Spr; 2],
    w_press: f32,
    w_t0: f32,
    w_sync: Option<f32>,
    w_from: f32,
    w_g: Option<f32>,
    pk: f32,
    lx: f32,
    ly: f32,
    bx: f32,
    bsg: f32,
    bt: f32,
    b_a: f32,
    dip: f32,
    lxs: f32,
    lys: f32,
    kt: f32,
    kw: f32,
    pet_at: f32,
    pl: f32,
    lf: f32,
    lf_t: f32,
    body_a: f32,
    eh: [Spr; 2],
    hg: Spr,
    hg_t: Spr,
    tr: Spr,
    wph: Option<f32>,
    h_t0: Option<f32>,
    la: f32,
    ld: f32,
    lsp: f32,
    lsad: bool,
    tvx: f32,
    pk_dir: f32,
    fs_keep: Option<f32>,
    // props
    t_hop: Option<f32>,
    t_shake: Option<f32>,
    t_bump: Option<f32>,
    pk0: Option<f32>,
}

fn new_state() -> State {
    State { press: -9.0, w_press: -9.0, pk: 1.0, bsg: 1.0, bt: -9.0, kt: -9.0, pet_at: -9.0, la: 1.0, ld: 1.0, lsp: 0.5, pk_dir: f32::NAN, ..Default::default() }
}

fn press_env(st: &State, t: f32) -> f32 {
    let e = t - st.press;
    if !(0.0..=0.34).contains(&e) {
        0.0
    } else if e < 0.1 {
        smooth(e / 0.1)
    } else if e < 0.16 {
        1.0
    } else {
        1.0 - smooth((e - 0.16) / 0.18)
    }
}

/// Typed access to a part's settings object.
#[derive(Clone)]
struct S(Value);

impl S {
    fn f(&self, k: &str) -> f32 {
        self.0.get(k).and_then(Value::as_f64).unwrap_or(0.0) as f32
    }
    fn fo(&self, k: &str) -> Option<f32> {
        self.0.get(k).and_then(Value::as_f64).map(|x| x as f32)
    }
    fn b(&self, k: &str) -> bool {
        self.0.get(k).and_then(Value::as_bool).unwrap_or(false)
    }
    fn s(&self, k: &str) -> &str {
        self.0.get(k).and_then(Value::as_str).unwrap_or("")
    }
    fn pt(&self, k: &str) -> Option<[f32; 2]> {
        let a = self.0.get(k)?.as_array()?;
        Some([a.first()?.as_f64()? as f32, a.get(1)?.as_f64()? as f32])
    }
    fn bones(&self) -> Vec<f32> {
        let v: Vec<f32> = self.0.get("bones").and_then(Value::as_array).map(|a| a.iter().filter_map(|x| x.as_f64()).map(|x| x as f32).collect()).unwrap_or_default();
        if v.is_empty() { vec![1.0] } else { v }
    }
}

struct Mesh {
    /// (uv 0..1, v in 800 space, t)
    verts: Vec<([f32; 2], [f32; 2], f32)>,
    tris: Vec<u32>,
}

struct Pic {
    tex: TexId,
    pin: [f32; 2],
    len: f32,
    dir: f32,
    mesh: Mesh,
}

struct PropPic {
    tex: TexId,
    cx: f32,
    cy: f32,
    w: f32,
    h: f32,
    uv: [f32; 4],
}

struct Part {
    id: String,
    kind: String,
    on: bool,
    s: S,
    st: State,
    pics: [Option<Pic>; 2],
    prop: Option<PropPic>,
    hidden: bool,
    /// last drawn triangles in window physical px (for hit-testing)
    hit: Vec<[f32; 2]>,
}

#[derive(Default)]
pub struct RigView {
    parts: Vec<Part>,
    sim_t: f64,
    t0: f64,
    mesh: f32,
    joint: f32,
    tex: f32,
    ppp: f32,
    order: Vec<String>,
    head_i: usize,
    body_i: usize,
    unit: f32,
}

const PIN_EAR: [[f32; 2]; 2] = [[221.0, 198.0], [579.0, 198.0]];
const PIN_EAR_DROP: [[f32; 2]; 2] = [[196.0, 232.0], [604.0, 232.0]];
const PIN_WING: [[f32; 2]; 2] = [[350.0, 604.0], [450.0, 604.0]];
const PIN_TAIL: [f32; 2] = [400.0, 650.0];

fn two_sided(kind: &str) -> bool {
    kind == "ear" || kind == "wing"
}

fn et(x: f32, n: f32) -> f32 {
    n * (x / n).tanh()
}
fn rt(x: f32, n: f32) -> f32 {
    x / (1.0 + (x / n).powi(2)).sqrt()
}
fn it(x: f32, n: f32) -> f32 {
    let r = x.abs() / n;
    if r < 0.9 { x } else { x.signum() * n * (0.9 + 0.1 * ((r - 0.9) / 0.1).tanh()) }
}

fn wrap(a: f32) -> f32 {
    let mut a = a % TAU;
    if a > PI {
        a -= TAU;
    }
    if a < -PI {
        a += TAU;
    }
    a
}

/// Head outline points in 800 space (alpha>128 boundary, bottom-aligned fit).
fn head_edges(head1: &RgbaImage) -> Vec<[f32; 2]> {
    let (w, h) = (head1.width() as f32, head1.height() as f32);
    let sc = 800.0 / w.max(h);
    let (dw, dh) = (w * sc, h * sc);
    let (ox, oy) = (if w >= h { 0.0 } else { (800.0 - dw) / 2.0 }, 800.0 - dh);
    let step = 4.0;
    let n = (800.0 / step) as i32;
    let solid = |x: i32, y: i32| -> bool {
        let px = ((x as f32 + 0.5) * step - ox) / sc;
        let py = ((y as f32 + 0.5) * step - oy) / sc;
        px >= 0.0 && py >= 0.0 && px < w && py < h && head1.get_pixel(px as u32, py as u32)[3] > 128
    };
    let mut out = Vec::new();
    for y in 0..n {
        for x in 0..n {
            if solid(x, y) && (!solid(x - 1, y) || !solid(x + 1, y) || !solid(x, y - 1) || !solid(x, y + 1)) {
                out.push([(x as f32 + 0.5) * step, (y as f32 + 0.5) * step]);
            }
        }
    }
    out
}

struct Canvas {
    img: RgbaImage,
    /// canvas px per 800-space unit
    x: f32,
}

impl Canvas {
    fn alpha(&self, p: [f32; 2]) -> u8 {
        let (cx, cy) = (p[0] * self.x, p[1] * self.x);
        if cx < 0.0 || cy < 0.0 || cx >= self.img.width() as f32 || cy >= self.img.height() as f32 {
            return 0;
        }
        self.img.get_pixel(cx as u32, cy as u32)[3]
    }
    /// Opaque points (alpha>128) in 800 space at a 2-canvas-px step.
    fn points(&self, step: u32) -> Vec<[f32; 2]> {
        let mut out = Vec::new();
        for y in (0..self.img.height()).step_by(step as usize) {
            for x in (0..self.img.width()).step_by(step as usize) {
                if self.img.get_pixel(x, y)[3] > 128 {
                    out.push([(x as f32 + 0.5) / self.x, (y as f32 + 0.5) / self.x]);
                }
            }
        }
        out
    }
}

fn dist(a: [f32; 2], b: [f32; 2]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

/// Square canvas with the picture centered; optionally mirrored, half cleared.
fn make_canvas(src: &RgbaImage, max_side: u32, side: Option<(usize, bool)>) -> Canvas {
    let (w, h) = (src.width(), src.height());
    let m = w.max(h);
    let u = ((m as f32 * (max_side as f32 / m as f32).min(1.0)).round() as u32).max(8);
    let sc = u as f32 / m as f32;
    let (dw, dh) = ((w as f32 * sc).round().max(1.0) as u32, (h as f32 * sc).round().max(1.0) as u32);
    let scaled = image::imageops::resize(src, dw, dh, image::imageops::FilterType::CatmullRom);
    let mut c = RgbaImage::new(u, u);
    image::imageops::overlay(&mut c, &scaled, ((u - dw) / 2) as i64, ((u - dh) / 2) as i64);
    if let Some((s, flip)) = side {
        if flip {
            image::imageops::flip_horizontal_in_place(&mut c);
        }
        for y in 0..u {
            for x in 0..u {
                let right = x >= u / 2;
                if (s == 0 && right) || (s == 1 && !right) {
                    c.put_pixel(x, y, image::Rgba([0, 0, 0, 0]));
                }
            }
        }
    }
    Canvas { x: u as f32 / 800.0, img: c }
}

fn build_mesh(cv: &Canvas, pin: [f32; 2], dir: f32, len: f32, mesh: f32) -> Mesh {
    let step = (mesh * cv.x).round().max(4.0) as i32;
    let (w, hh) = (cv.img.width() as i32, cv.img.height() as i32);
    // bbox of alpha > 4
    let (mut x0, mut y0, mut x1, mut y1) = (w, hh, -1, -1);
    for y in 0..hh {
        for x in 0..w {
            if cv.img.get_pixel(x as u32, y as u32)[3] > 4 {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x);
                y1 = y1.max(y);
            }
        }
    }
    let mut m = Mesh { verts: Vec::new(), tris: Vec::new() };
    if x1 < 0 {
        return m;
    }
    let (gx0, gy0) = (x0 - step, y0 - step);
    let nx = ((x1 + step - gx0) / step + 1) as usize;
    let ny = ((y1 + step - gy0) / step + 1) as usize;
    let any = |cx: i32, cy: i32| -> bool {
        let mut y = cy - 3;
        while y <= cy + step + 3 {
            let mut x = cx - 3;
            while x <= cx + step + 3 {
                if x >= 0 && y >= 0 && x < w && y < hh && cv.img.get_pixel(x as u32, y as u32)[3] > 4 {
                    return true;
                }
                x += 2;
            }
            y += 2;
        }
        false
    };
    let mut idx: HashMap<(usize, usize), u32> = HashMap::new();
    let du = [dir.cos(), dir.sin()];
    let mut vid = |m: &mut Mesh, i: usize, j: usize| -> u32 {
        *idx.entry((i, j)).or_insert_with(|| {
            let px = (gx0 + i as i32 * step) as f32;
            let py = (gy0 + j as i32 * step) as f32;
            let v = [px / cv.x, py / cv.x];
            let t = ((v[0] - pin[0]) * du[0] + (v[1] - pin[1]) * du[1]) / len;
            m.verts.push(([px / w as f32, py / hh as f32], v, t));
            (m.verts.len() - 1) as u32
        })
    };
    for j in 0..ny - 1 {
        for i in 0..nx - 1 {
            if !any(gx0 + i as i32 * step, gy0 + j as i32 * step) {
                continue;
            }
            let a = vid(&mut m, i, j);
            let b = vid(&mut m, i + 1, j);
            let c = vid(&mut m, i + 1, j + 1);
            let d = vid(&mut m, i, j + 1);
            m.tris.extend([a, b, c, a, c, d]);
        }
    }
    m
}

fn blur_rgba(img: &mut RgbaImage, sigma: f32) {
    if sigma < 0.3 {
        return;
    }
    let (w, hh) = (img.width() as usize, img.height() as usize);
    let mut ch: [Vec<f32>; 4] = Default::default();
    for (c, plane) in ch.iter_mut().enumerate() {
        *plane = img.pixels().map(|p| p[c] as f32 / 255.0).collect();
        *plane = crate::img::blur(plane, w, hh, sigma);
    }
    for (i, p) in img.pixels_mut().enumerate() {
        for c in 0..4 {
            p[c] = (ch[c][i] * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }
}

fn premultiply(img: &mut RgbaImage) {
    crate::img::premultiply(img);
}

fn to_tex(tx: &Textures, mut img: RgbaImage, blur: f32) -> TexId {
    premultiply(&mut img);
    blur_rgba(&mut img, blur);
    tx.add(crate::img::to_pixels(img), true)
}

/// Pin/tip detection for one side (rig-spec §1.10).
fn detect(kind: &str, s: &S, cv: &Canvas, side: usize, n_sides: usize, edges: &[[f32; 2]]) -> ([f32; 2], [f32; 2]) {
    let split = s.b("split");
    let mir = |p: [f32; 2]| if n_sides == 2 && side == 0 { [800.0 - p[0], p[1]] } else { p };
    let (fpin, ftip) = if split && n_sides == 2 && side == 0 {
        (s.pt("pinAtL"), s.pt("tipAtL"))
    } else {
        (s.pt("pinAt").map(mir), s.pt("tipAt").map(mir))
    };
    let pts = cv.points(2);
    let head = kind == "tail" && s.b("head");
    let mut pin = match kind {
        "ear" if s.b("drop") => PIN_EAR_DROP[side],
        "ear" => PIN_EAR[side],
        "wing" => PIN_WING[side],
        _ => PIN_TAIL,
    };
    if let Some(p) = fpin {
        pin = p;
    } else if kind == "ear" {
        // Snap the pin to where the part crosses the head outline.
        let on: Vec<[f32; 2]> = edges.iter().copied().filter(|e| cv.alpha(*e) > 128).collect();
        if on.len() >= 8 {
            let n = on.len() as f32;
            let cen = [on.iter().map(|p| p[0]).sum::<f32>() / n, on.iter().map(|p| p[1]).sum::<f32>() / n];
            let c = *on.iter().max_by(|a, b| dist(**a, cen).total_cmp(&dist(**b, cen))).unwrap();
            let p = *on.iter().max_by(|a, b| dist(**a, c).total_cmp(&dist(**b, c))).unwrap();
            let f = [(c[0] + p[0]) / 2.0, (c[1] + p[1]) / 2.0];
            if dist(f, pin) <= 90.0 && dist(p, c) >= 20.0 {
                pin = [f[0].round(), f[1].round()];
            }
        }
    } else if head && !pts.is_empty() {
        let top = pts.iter().map(|p| p[1]).fold(f32::MAX, f32::min);
        let bottom = pts.iter().map(|p| p[1]).fold(f32::MIN, f32::max);
        let band = (0.06 * (bottom - top)).round().max(4.0 / cv.x);
        let row: Vec<&[f32; 2]> = pts.iter().filter(|p| p[1] >= bottom - band).collect();
        let mx = row.iter().map(|p| p[0]).sum::<f32>() / row.len().max(1) as f32;
        pin = [mx.round(), bottom.round()];
    }
    let mut tip = pts.iter().copied().max_by(|a, b| dist(*a, pin).total_cmp(&dist(*b, pin))).unwrap_or([pin[0], pin[1] - 160.0]);
    if kind == "ear" && !pts.is_empty() {
        let p3 = cv.points(3);
        let n = p3.len().max(1) as f32;
        let cen = [p3.iter().map(|p| p[0]).sum::<f32>() / n, p3.iter().map(|p| p[1]).sum::<f32>() / n];
        let i = (cen[1] - pin[1]).atan2(cen[0] - pin[0]);
        let hc = if edges.len() >= 2 {
            let m = edges.len() as f32;
            Some([edges.iter().map(|p| p[0]).sum::<f32>() / m, edges.iter().map(|p| p[1]).sum::<f32>() / m])
        } else {
            None
        };
        let mut best = f32::MIN;
        for p in &pts {
            let d = dist(*p, pin);
            let a = (p[1] - pin[1]).atan2(p[0] - pin[0]);
            let mut score = d * (0.45 + 0.55 * (a - i).cos());
            if let Some(a_) = hc {
                if dist(*p, a_) < dist(pin, a_) {
                    score *= 0.25;
                }
            }
            if score > best {
                best = score;
                tip = *p;
            }
        }
    }
    if kind == "tail" && s.b("vtip") && ftip.is_none() {
        let up = tip[1] < pin[1];
        let col = pin[0];
        let far = pts
            .iter()
            .filter(|p| (p[0] - col).abs() * cv.x <= 2.5 && if up { p[1] < pin[1] } else { p[1] > pin[1] })
            .map(|p| (p[1] - pin[1]).abs())
            .fold(0.0f32, f32::max);
        if far >= 0.6 * dist(tip, pin) {
            tip = [pin[0], if up { pin[1] - far } else { pin[1] + far }];
        }
    }
    if let Some(t) = ftip {
        tip = t;
    }
    (pin, tip)
}

struct Chain {
    pin: [f32; 2],
    len: f32,
    fr: Vec<f32>,
    angs: Vec<f32>,
    joints: Vec<[f32; 2]>,
    /// ear only: a, b, bend, dirs0
    ear: Option<(f32, f32, f32, f32)>,
}

impl RigView {
    pub fn clear(&mut self, tx: &Textures) {
        for p in &self.parts {
            for pic in p.pics.iter().flatten() {
                tx.free(pic.tex);
            }
            if let Some(pp) = &p.prop {
                tx.free(pp.tex);
            }
        }
        self.parts.clear();
    }

    /// (Re)build parts from the character and its decoded pictures.
    /// Prepare the rig parts from the decoded pictures (`CharAssets::decode`).
    pub fn sync(&mut self, c: &Obj, decoded: &HashMap<String, Decoded>, tx: &Textures, size: f32, ppp: f32) {
        self.clear(tx);
        self.ppp = ppp;
        self.unit = size / 800.0;
        let common = c.get("rigCommon").cloned().unwrap_or(Value::Null);
        let cf = |k: &str, d: f64| common.get(k).and_then(Value::as_f64).unwrap_or(d) as f32;
        self.mesh = cf("mesh", 11.0);
        self.joint = cf("joint", 60.0);
        self.tex = cf("tex", 0.6);
        self.order = c.get("partOrder").and_then(Value::as_array).map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default();
        self.head_i = self.order.iter().position(|t| t == "head").unwrap_or(usize::MAX);
        self.body_i = self.order.iter().position(|t| t == "body").unwrap_or(0);
        let edges = decoded.get("head1").map(|h| head_edges(h.first())).unwrap_or_default();
        let max_side = ((size * ppp * 1.25).round() as u32).clamp(64, 2048);
        for p in c.get("rig").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]) {
            let id = p["id"].as_str().unwrap_or("").to_string();
            let kind = p["kind"].as_str().unwrap_or("").to_string();
            let s = S(p["s"].clone());
            let mut part = Part { id: id.clone(), kind: kind.clone(), on: p["on"] != Value::Bool(false), s, st: new_state(), pics: [None, None], prop: None, hidden: false, hit: Vec::new() };
            if let Some(a) = decoded.get(&format!("rig:{id}")) {
                let src = a.first();
                if kind == "prop" {
                    let cv = make_canvas(src, max_side, None);
                    if let Some([x0, y0, x1, y1]) = crate::img::alpha_bbox(&cv.img, 8) {
                        let (w, hh) = (cv.img.width() as f32, cv.img.height() as f32);
                        let crop = image::imageops::crop_imm(&cv.img, x0, y0, x1 - x0 + 1, y1 - y0 + 1).to_image();
                        let tex = to_tex(tx, crop, 0.0);
                        let _ = (w, hh);
                        part.prop = Some(PropPic {
                            tex,
                            cx: (x0 as f32 + x1 as f32 + 1.0) / 2.0 / cv.x,
                            cy: (y0 as f32 + y1 as f32 + 1.0) / 2.0 / cv.x,
                            w: (x1 - x0 + 1) as f32 / cv.x,
                            h: (y1 - y0 + 1) as f32 / cv.x,
                            uv: [0.0, 0.0, 1.0, 1.0],
                        });
                    }
                } else {
                    let n = if two_sided(&kind) { 2 } else { 1 };
                    for side in 0..n {
                        let sd = if n == 2 { Some((side, side == 0 && !part.s.b("split"))) } else { None };
                        let cv = make_canvas(src, max_side, sd);
                        let (pin, tip) = detect(&kind, &part.s, &cv, side, n, &edges);
                        let len = dist(pin, tip).max(2.0 * MINB);
                        let dir = (tip[1] - pin[1]).atan2(tip[0] - pin[0]);
                        let mesh = build_mesh(&cv, pin, dir, len, self.mesh);
                        let blur = self.tex * cv.x / 2.0 * 800.0 / 800.0;
                        let tex = to_tex(tx, cv.img, blur);
                        part.pics[side] = Some(Pic { tex, pin, len, dir, mesh });
                    }
                }
            }
            self.parts.push(part);
        }
    }

    /// Update on/off flags after a menu toggle.
    pub fn update_settings(&mut self, c: &Obj) {
        for p in c.get("rig").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]) {
            if let Some(part) = self.parts.iter_mut().find(|x| Some(x.id.as_str()) == p["id"].as_str()) {
                part.on = p["on"] != Value::Bool(false);
            }
        }
    }

    pub fn follow(&self, id: &str) -> Follow {
        let Some(p) = self.parts.iter().find(|p| p.id == id) else { return Follow::Fixed };
        match p.kind.as_str() {
            "ear" => Follow::Head,
            "tail" if p.s.b("head") => Follow::Head,
            "prop" => match p.s.s("follow") {
                "head" => Follow::Head,
                "noPet" => Follow::NoPet,
                _ => Follow::Fixed,
            },
            _ => Follow::Fixed,
        }
    }

    pub fn active(&self) -> bool {
        self.parts.iter().any(|p| p.on && !p.hidden && (p.pics[0].is_some() || p.pics[1].is_some() || p.prop.is_some()))
    }

    fn t(&self, now: f64) -> f32 {
        (now - self.t0) as f32
    }

    fn ensure_t0(&mut self, now: f64) {
        if self.t0 == 0.0 {
            self.t0 = now;
            self.sim_t = now;
        }
    }

    pub fn press(&mut self, when: &str, now: f64) {
        self.ensure_t0(now);
        let t = self.t(now);
        for p in &mut self.parts {
            if !p.on || p.s.s("when") != when {
                continue;
            }
            let st = &mut p.st;
            if p.kind == "prop" {
                match p.s.s("anim") {
                    "hop" => st.t_hop = Some(t),
                    "shake" => st.t_shake = Some(t),
                    "float" | "roll" => st.t_bump = Some(t),
                    "peek" => {
                        let wait = p.s.f("pkWait");
                        if st.pk0.is_none_or(|p0| t - p0 < wait) {
                            st.pk0 = Some(t - wait);
                        }
                    }
                    _ => {}
                }
                continue;
            }
            st.pk = 1.0;
            st.press = t;
            st.w_press = t;
            st.w_from = st.w_g.unwrap_or(0.0);
            if p.kind == "tail" {
                st.tw.v -= if p.s.b("rev") { -1.0 } else { 1.0 } * p.s.f("kick") / 100.0 * 6.0;
            }
        }
    }

    pub fn drag(&mut self, vx: f32, vy: f32, now: f64) {
        self.ensure_t0(now);
        for p in &mut self.parts {
            let st = &mut p.st;
            if p.kind == "tail" {
                st.tvx += 0.5 * ((0.32 * vx).clamp(-1.2, 1.2) - st.tvx);
            } else if p.kind == "ear" && p.s.b("onDrag") {
                let s = if st.lf_t > 0.0 { st.la * if st.lsad { 0.2 } else { 1.0 } } else { 1.0 };
                st.lx += 0.5 * ((-0.11 * vx * s).clamp(-0.45, 0.45) - st.lx);
                st.ly += 0.5 * ((0.09 * vy).clamp(-0.35, 0.35) - st.ly);
            }
        }
    }

    pub fn beat(&mut self, strength: f32, now: f64) {
        self.ensure_t0(now);
        let t = self.t(now);
        let o = strength.clamp(0.5, 1.4);
        for p in &mut self.parts {
            if p.kind == "wing" || p.kind == "prop" || !p.s.b("onBeat") {
                continue;
            }
            let st = &mut p.st;
            if p.kind == "tail" || (p.kind == "ear" && p.s.b("beatSway")) {
                st.bsg = -(if st.bsg == 0.0 { 1.0 } else { st.bsg });
                st.bx = 0.2 * st.bsg * o;
            } else {
                st.bt = t;
                st.b_a = 0.15 * o;
            }
        }
    }

    pub fn key(&mut self, now: f64) {
        self.ensure_t0(now);
        let t = self.t(now);
        for p in &mut self.parts {
            if p.kind == "ear" && p.s.b("onKey") {
                p.st.kt = t;
            }
        }
    }

    pub fn pet(&mut self, now: f64) {
        self.ensure_t0(now);
        let t = self.t(now);
        for p in &mut self.parts {
            if p.on && (p.kind == "ear" || p.kind == "tail") && !matches!(p.s.s("onPet"), "none" | "") {
                p.st.pet_at = t;
            }
        }
    }

    pub fn lift(&mut self, amount: f32, body_angle: f32, o: &LiftOpts, now: f64) {
        self.ensure_t0(now);
        for p in &mut self.parts {
            let id = &p.id;
            let hidden = if amount > 0.0 { o.hide.contains(id) } else { o.only.contains(id) };
            if p.hidden && !hidden {
                let keep = (p.st.body_a, p.st.la, p.st.ld, p.st.lsp, p.st.lsad);
                p.st = new_state();
                (p.st.body_a, p.st.la, p.st.ld, p.st.lsp, p.st.lsad) = keep;
            }
            p.hidden = hidden;
            let st = &mut p.st;
            let (drop, spd) = o.aux.get(id).copied().unwrap_or((None, None));
            st.ld = drop.map(|d| d.clamp(0.0, 100.0) / 50.0).unwrap_or(1.0);
            st.lsp = spd.map(|d| d.clamp(0.0, 100.0) / 100.0).unwrap_or(0.5);
            st.lsad = p.kind == "ear" && o.sad.contains(id);
            st.lf_t = if o.still.contains(id) || (amount > 0.0 && o.hide.contains(id)) { 0.0 } else { amount };
            st.la = o.amt.get(id).map(|a| a.clamp(0.0, 100.0) / 50.0).unwrap_or(1.0);
            st.body_a = body_angle;
        }
    }

    /// Advance the simulation to `now` at a fixed 240 Hz.
    pub fn step(&mut self, now: f64) {
        self.ensure_t0(now);
        if now - self.sim_t > 0.5 {
            self.sim_t = now - 0.5;
        }
        // tails: pkDir from the first side's picture direction
        for p in &mut self.parts {
            if p.kind == "tail" {
                if let Some(pic) = &p.pics[0] {
                    p.st.pk_dir = pic.dir;
                }
            }
        }
        while self.sim_t < now {
            self.sim_t += DT;
            let t = (self.sim_t - self.t0) as f32;
            for p in &mut self.parts {
                step_part(p, t);
            }
        }
    }

    fn chain(&self, p: &Part, side: usize, pic: &Pic, rest: bool) -> Chain {
        let s = &p.s;
        let st = &p.st;
        let fr = s.bones();
        let n = fr.len();
        let sc = s.f("scale") / 100.0;
        let len = pic.len * sc;
        let w = wparams(s.f("bounce"), s.f("soft"));
        let lim = s.f("range") * DEG;
        let sd = if side == 1 { 1.0 } else { -1.0 };
        let (pin, dirs, mut a, mut b, ear): ([f32; 2], Vec<f32>, f32, f32, bool);
        match p.kind.as_str() {
            "ear" => {
                let off = s.0.get("off").and_then(Value::as_array).and_then(|a| a.get(side)).and_then(|v| v.as_array()).map(|v| [v[0].as_f64().unwrap_or(0.0) as f32, v[1].as_f64().unwrap_or(0.0) as f32]).unwrap_or([0.0, 0.0]);
                pin = [pic.pin[0] + off[0], pic.pin[1] + off[1]];
                let tl = if side == 1 || s.b("mirror") || s.fo("tiltL").is_none() { s.f("tilt") } else { s.f("tiltL") };
                let base = pic.dir + (if side == 1 { -1.0 } else { 1.0 }) * tl * DEG;
                dirs = vec![base; n];
                let ys = if side == 1 { 1.0 } else { -1.0 };
                let x = ys * (st.dip + (-0.8 * st.lys).clamp(-0.15, 0.3));
                let ww = st.lxs;
                let k = ys * st.kw;
                let af = if s.b("drop") { rt } else { et };
                a = af(st.ears[side].a + st.ew[side].a + x + ww + k, lim);
                b = af(st.ear_tip[side].a + st.ew_t[side].a + 1.15 * x + 1.25 * ww + 1.5 * k, lim);
                a *= 1.0 - s.f("stiff") / 100.0;
                a += 0.7 * st.eh[side].a;
                b += 1.25 * st.eh[side].a;
                ear = true;
            }
            "wing" => {
                let (ox, oy, otilt) = if side == 1 || s.0.get("sym") != Some(&Value::Bool(false)) {
                    (s.f("x"), s.f("y"), s.f("tilt"))
                } else {
                    (s.fo("xL").unwrap_or(s.f("x")), s.fo("yL").unwrap_or(s.f("y")), s.fo("tiltL").unwrap_or(s.f("tilt")))
                };
                pin = [pic.pin[0] + sd * ox, pic.pin[1] + oy];
                let base = pic.dir + (if side == 1 { -1.0 } else { 1.0 }) * otilt * DEG;
                dirs = vec![base; n];
                a = it(st.wing[side].a, lim);
                b = a + et(st.wing_tip[side].a - st.wing[side].a, (0.45 * lim).max(0.12));
                ear = false;
            }
            _ => {
                let rel = s.pt("rel");
                pin = if s.b("head") { rel.map(|r| [pic.pin[0] + r[0], pic.pin[1] + r[1]]).unwrap_or(pic.pin) } else { s.pt("root").unwrap_or(PIN_TAIL) };
                let base = pic.dir + s.f("dir") * DEG;
                let mut cum = 0.0;
                dirs = fr
                    .iter()
                    .map(|f| {
                        let e = cum + f / 2.0;
                        cum += f;
                        base + s.f("curve") * DEG * e
                    })
                    .collect();
                a = et(st.tail_base.a + st.tw.a, lim) + st.hg.a + st.tr.a;
                b = et(st.tail_tip.a + st.tw_t.a, lim) + st.hg_t.a + 1.8 * st.tr.a;
                ear = false;
            }
        }
        if rest {
            a = 0.0;
            b = 0.0;
        }
        let mut joints = vec![pin];
        let mut angs = Vec::with_capacity(n);
        let mut cum = 0.0;
        let mut cur = pin;
        for k in 0..n {
            let e = cum + fr[k] / 2.0;
            let ang = dirs[k] + a + (b - a) * w.bend * e * e;
            cur = [cur[0] + ang.cos() * len * fr[k], cur[1] + ang.sin() * len * fr[k]];
            joints.push(cur);
            angs.push(ang);
            cum += fr[k];
        }
        Chain { pin, len, fr, angs, joints, ear: if ear { Some((a, b, w.bend, dirs[0])) } else { None } }
    }

    /// Draw part `id` with `xf` (stack-local design px → window px).
    pub fn draw(&mut self, id: &str, list: &mut DrawList, xf: &Affine, opacity: f32) {
        let Some(pi) = self.parts.iter().position(|p| p.id == id) else { return };
        let p = &self.parts[pi];
        if !p.on || p.hidden {
            self.parts[pi].hit.clear();
            return;
        }
        let k = self.unit;
        let mut hit = Vec::new();
        if p.kind == "prop" {
            if let Some(pp) = &p.prop {
                let t = self.t(self.sim_t);
                let (x, y, rot, sx, sy, bottom) = prop_state(&p.s, &p.st, pp, t);
                let sc = p.s.f("scale") / 100.0;
                let (w, hh) = (pp.w * sc, pp.h * sc);
                let (ax, ay) = if bottom { (x, y + hh / 2.0) } else { (x, y) };
                let m = Affine::scale(k, k)
                    .then_apply(&Affine::translate(ax, ay))
                    .then_apply(&Affine::rotate(rot))
                    .then_apply(&Affine::scale(sx, sy))
                    .then_apply(&Affine::translate(-w / 2.0, if bottom { -hh } else { -hh / 2.0 }));
                let xf2 = xf.then_apply(&m);
                list.quad(pp.tex, Mode::Image, [0.0, 0.0, w, hh], pp.uv, &xf2, [opacity; 4], None);
                for c in [[0.0, 0.0], [w, 0.0], [w, hh], [0.0, 0.0], [w, hh], [0.0, hh]] {
                    hit.push(xf2.apply(c));
                }
            }
            self.parts[pi].hit = hit;
            return;
        }
        let fade = p.s.f("fade") / 100.0;
        let jf = self.joint / 100.0;
        let mut fs_keep = p.st.fs_keep;
        for side in 0..2 {
            let Some(pic) = &p.pics[side] else { continue };
            let ch = self.chain(p, side, pic, false);
            let sc = p.s.f("scale") / 100.0;
            let n = ch.fr.len();
            let mut cum = vec![0.0f32];
            for f in &ch.fr {
                cum.push(cum.last().unwrap() + f);
            }
            let dk: Vec<f32> = (0..n).map(|k| if k == 0 { (0.5 * ch.fr[0]).min(0.03 + 0.12 * jf) } else { 0.5 * ch.fr[k - 1].min(ch.fr[k]) * jf }).collect();
            let y = |k: usize, t: f32| -> f32 {
                if k >= n {
                    0.0
                } else {
                    let (e0, e1) = (cum[k] - dk[k], cum[k] + dk[k]);
                    if e1 <= e0 { if t >= cum[k] { 1.0 } else { 0.0 } } else { smoothstep(e0, e1, t) }
                }
            };
            let du = [pic.dir.cos(), pic.dir.sin()];
            // tail flip
            let mut perp_scale = 1.0;
            if p.kind == "tail" && p.s.b("flip") {
                let m = ((n as f32 - 1.0) / 3.0).round().max(1.0) as usize;
                let j = ch.joints[m.min(n)];
                let ang = wrap((j[1] - ch.joints[0][1]).atan2(j[0] - ch.joints[0][0]) + PI / 2.0);
                let o = ((ang / (7.0 * DEG)).clamp(-1.0, 1.0) * PI / 2.0).sin();
                let mut mm = if p.s.s("fur") == "R" { o } else { -o };
                if p.st.lf > 0.02 {
                    mm = fs_keep.unwrap_or(mm);
                } else {
                    fs_keep = Some(mm);
                }
                perp_scale = mm;
            }
            // Ear curve samples
            let curve = ch.ear.map(|(a, b, bend, d0)| {
                let segs = 48;
                let mut pts = vec![ch.pin];
                let mut angs = Vec::new();
                for i in 0..segs {
                    let u = (i as f32 + 0.5) / segs as f32;
                    let ang = d0 + a + (b - a) * bend * u * u;
                    let last = *pts.last().unwrap();
                    pts.push([last[0] + ang.cos() * ch.len / segs as f32, last[1] + ang.sin() * ch.len / segs as f32]);
                    angs.push(ang);
                }
                (pts, angs, a, d0)
            });
            // Each bone's anchor and rotation are the same for every vertex.
            let bones: Vec<([f32; 2], f32, f32)> = (0..n)
                .map(|kk| {
                    let (s_, c_) = (ch.angs[kk] - pic.dir).sin_cos();
                    ([ch.pin[0] + du[0] * ch.len * cum[kk], ch.pin[1] + du[1] * ch.len * cum[kk]], s_, c_)
                })
                .collect();
            let deform = |v: [f32; 2], t: f32| -> [f32; 2] {
                let d = [v[0] - pic.pin[0], v[1] - pic.pin[1]];
                let along = d[0] * du[0] + d[1] * du[1];
                let mut perp = -d[0] * du[1] + d[1] * du[0];
                perp *= perp_scale;
                let d = [along * du[0] - perp * du[1], along * du[1] + perp * du[0]];
                let rigid0 = [ch.pin[0] + d[0] * sc, ch.pin[1] + d[1] * sc];
                if let Some((pts, angs, _a, d0)) = &curve {
                    let rot = |q: [f32; 2], c: [f32; 2], r: f32| {
                        let (s_, c_) = r.sin_cos();
                        let x = q[0] - c[0];
                        let y = q[1] - c[1];
                        [c[0] + x * c_ - y * s_, c[1] + x * s_ + y * c_]
                    };
                    let rr = rot(rigid0, ch.pin, d0 - pic.dir);
                    let segs = angs.len();
                    let u = t * segs as f32;
                    let (pt, ang) = if u <= 0.0 {
                        let a0 = angs[0];
                        ([ch.pin[0] + a0.cos() * u * ch.len / segs as f32, ch.pin[1] + a0.sin() * u * ch.len / segs as f32], a0)
                    } else if u >= segs as f32 {
                        let al = angs[segs - 1];
                        let e = pts[segs];
                        let over = (u - segs as f32) * ch.len / segs as f32;
                        ([e[0] + al.cos() * over, e[1] + al.sin() * over], al)
                    } else {
                        let i = u.floor() as usize;
                        let f = u - i as f32;
                        let a_ = pts[i];
                        let ang = angs[i];
                        ([a_[0] + ang.cos() * f * ch.len / segs as f32, a_[1] + ang.sin() * f * ch.len / segs as f32], ang)
                    };
                    let nrm = [-ang.sin(), ang.cos()];
                    let cp = [pt[0] + nrm[0] * perp * sc, pt[1] + nrm[1] * perp * sc];
                    let wgt = y(0, t);
                    return [rr[0] + (cp[0] - rr[0]) * wgt, rr[1] + (cp[1] - rr[1]) * wgt];
                }
                let y0 = y(0, t);
                let mut out = [rigid0[0] * (1.0 - y0), rigid0[1] * (1.0 - y0)];
                let mut yk = y0;
                for kk in 0..n {
                    let yn = y(kk + 1, t);
                    let wgt = yk - yn;
                    yk = yn;
                    if wgt.abs() < 1e-6 {
                        continue;
                    }
                    let (anchor, s_, c_) = bones[kk];
                    let x = rigid0[0] - anchor[0];
                    let yy = rigid0[1] - anchor[1];
                    let q = [ch.joints[kk][0] + x * c_ - yy * s_, ch.joints[kk][1] + x * s_ + yy * c_];
                    out[0] += q[0] * wgt;
                    out[1] += q[1] * wgt;
                }
                out
            };
            let dv: Vec<([f32; 2], [f32; 2], f32)> = pic
                .mesh
                .verts
                .iter()
                .map(|(uv, v, t)| {
                    let q = deform(*v, *t);
                    let wp = xf.apply([q[0] * k, q[1] * k]);
                    let al = if fade <= 0.0 { 1.0 } else { smoother((t / fade).clamp(0.0, 1.0)) } * opacity;
                    (wp, *uv, al)
                })
                .collect();
            let mut side_verts = Vec::with_capacity(pic.mesh.tris.len());
            for &i in &pic.mesh.tris {
                let (pos, uv, al) = dv[i as usize];
                side_verts.push(Vertex { pos, uv, muv: [0.5, 0.5], color: [al; 4] });
                hit.push(pos);
            }
            list.triangles(pic.tex, Mode::Image, &side_verts, crate::gfx::WHITE);
        }
        let p = &mut self.parts[pi];
        p.st.fs_keep = fs_keep;
        p.hit = hit;
    }

    /// Is the point (window points) over a drawn rig triangle?
    pub fn solid_at(&self, p: Pos2) -> bool {
        let q = [p.x * self.ppp, p.y * self.ppp];
        self.parts.iter().filter(|x| x.on && !x.hidden).any(|part| part.hit.chunks(3).any(|t| t.len() == 3 && in_tri(q, t[0], t[1], t[2])))
    }

    /// How far (window px) the drawn rig points moved since `prev`, which
    /// then holds them. Infinite when the set of points changed.
    pub fn shift_since(&self, prev: &mut Vec<[f32; 2]>) -> f32 {
        let mut moved = 0.0f32;
        let mut n = 0;
        for q in self.parts.iter().filter(|p| p.on && !p.hidden).flat_map(|p| &p.hit) {
            if let Some(o) = prev.get_mut(n) {
                moved = moved.max((q[0] - o[0]).hypot(q[1] - o[1]));
                *o = *q;
            } else {
                moved = f32::INFINITY;
                prev.push(*q);
            }
            n += 1;
        }
        if n != prev.len() {
            prev.truncate(n);
            moved = f32::INFINITY;
        }
        moved
    }

    /// Bounding rects (window physical px) of drawn parts, for the input region.
    pub fn bounds_px(&self) -> Vec<[f32; 4]> {
        self.parts
            .iter()
            .filter(|p| p.on && !p.hidden && !p.hit.is_empty())
            .map(|p| {
                let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
                for q in &p.hit {
                    x0 = x0.min(q[0]);
                    y0 = y0.min(q[1]);
                    x1 = x1.max(q[0]);
                    y1 = y1.max(q[1]);
                }
                [x0, y0, x1 - x0, y1 - y0]
            })
            .collect()
    }

}

fn in_tri(p: [f32; 2], a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> bool {
    let s = |p1: [f32; 2], p2: [f32; 2], p3: [f32; 2]| (p1[0] - p3[0]) * (p2[1] - p3[1]) - (p2[0] - p3[0]) * (p1[1] - p3[1]);
    let d1 = s(p, a, b);
    let d2 = s(p, b, c);
    let d3 = s(p, c, a);
    let neg = d1 < 0.0 || d2 < 0.0 || d3 < 0.0;
    let pos = d1 > 0.0 || d2 > 0.0 || d3 > 0.0;
    !(neg && pos)
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn step_part(p: &mut Part, t: f32) {
    let z = DT as f32;
    let s = &p.s;
    let st = &mut p.st;
    let snap = |v: &mut f32| {
        if v.abs() < 1e-4 {
            *v = 0.0;
        }
    };
    st.lx *= (-5.0 * z).exp();
    st.ly *= (-5.0 * z).exp();
    st.bx *= (-3.0 * z).exp();
    st.tvx *= (-4.0 * z).exp();
    snap(&mut st.lx);
    snap(&mut st.ly);
    snap(&mut st.bx);
    snap(&mut st.tvx);
    st.lf += (st.lf_t - st.lf) * (1.0 - (-z / 0.12).exp());
    match p.kind.as_str() {
        "ear" => {
            let w = wparams(s.f("bounce"), s.f("soft"));
            let n = (TAU * t / s.f("period").max(0.1)).sin() * s.f("range") * DEG * s.f("amp") / 100.0;
            let opp = s.b("opp");
            for r in 0..2 {
                let tgt = if opp && r == 1 { -1.0 } else { 1.0 } * n + st.bx;
                h(&mut st.ears[r], tgt, w.k, w.c);
                let a = st.ears[r].a;
                h(&mut st.ear_tip[r], a * w.follow, w.tk, w.tc);
            }
            let q = s.f("wobble") / 100.0;
            let drop = s.b("drop");
            let (l, c) = if drop { g(q, 130.0, 70.0, 0.42, 0.2) } else { g(q, 320.0, 150.0, 0.6, 0.2) };
            let (pp, f) = if drop { g(q, 95.0, 50.0, 0.45, 0.22) } else { g(q, 240.0, 110.0, 0.6, 0.22) };
            let d = press_env(st, t) * s.f("kick") / 100.0 * if drop { 0.3 } else { 0.75 } * st.pk;
            let hh = t - st.bt;
            st.dip = if (0.0..0.32).contains(&hh) { st.b_a * if hh < 0.06 { smooth(hh / 0.06) } else { 1.0 - smooth((hh - 0.06) / 0.26) } } else { 0.0 };
            let u = 1.0 - (-z / 0.14).exp();
            st.lxs += (st.lx - st.lxs) * u;
            st.lys += (st.ly - st.lys) * u;
            let m = t - st.kt;
            st.kw = if (0.0..0.7).contains(&m) { 0.11 * (-6.0 * m).exp() * (TAU * m / 0.34).sin() } else { 0.0 };
            let gg = t - st.pet_at < 0.35;
            st.pl += (if gg { 1.0 } else { 0.0 } - st.pl) * (1.0 - (-z / if gg { 0.18 } else { 0.4 }).exp());
            let pa = s.f("petAmt") / 100.0;
            let b = match s.s("onPet") {
                "droop" => 0.55 * st.pl * pa,
                "bounce" => 0.16 * st.pl * pa * (0.5 + 0.5 * (TAU * t / 0.36).sin()),
                _ => 0.0,
            };
            for n in 0..2 {
                let sg = if n == 1 { 1.0 } else { -1.0 };
                h(&mut st.ew[n], sg * (d + b), l, c);
                let a = st.ew[n].a;
                h(&mut st.ew_t[n], 1.3 * a, pp, f);
            }
            let mm = if st.lsad { 0.7 } else if drop { 0.12 } else { 0.26 };
            for n in 0..2 {
                let kk = if st.lsad { 20.0 } else { 34.0 };
                let sg = if n == 1 { 1.0 } else { -1.0 };
                h(&mut st.eh[n], sg * st.lf * mm * st.ld, kk, 1.7 * f32::sqrt(kk));
            }
        }
        "tail" => {
            let w = wparams(s.f("bounce"), s.f("soft"));
            let sgn = if s.b("rev") { -1.0 } else { 1.0 };
            let period = s.f("period").max(0.1);
            let mut ph = t / period;
            let mut sm = 1.0;
            if s.s("onPet") == "wag" {
                let gg = t - st.pet_at < 0.35;
                st.pl += (if gg { 1.0 } else { 0.0 } - st.pl) * (1.0 - (-z / if gg { 0.25 } else { 0.7 }).exp());
                let pa = s.f("petAmt") / 100.0;
                let wph = st.wph.get_or_insert(ph);
                *wph += (z / period) * (1.0 + 3.0 * st.pl * pa);
                ph = *wph;
                sm = 1.0 + 0.2 * st.pl * pa;
            } else {
                st.wph = None;
            }
            let l = sgn * (TAU * ph).sin() * s.f("range") * DEG * s.f("amp") / 100.0 * sm * (1.0 - 0.75 * st.lf);
            let tgt = l + st.kick + st.lx + sgn * st.bx * 1.6;
            h(&mut st.tail_base, tgt, 0.3 * w.k, 0.45 * w.c);
            let a = st.tail_base.a;
            h(&mut st.tail_tip, a, 0.3 * w.tk, 0.5 * w.tc);
            let q = s.f("wobble") / 100.0;
            let (pp, f) = g(q, 120.0, 45.0, 0.4, 0.09);
            let (d, hh) = g(q, 90.0, 35.0, 0.4, 0.1);
            h(&mut st.tw, 0.0, pp, f);
            let a = st.tw.a;
            h(&mut st.tw_t, 1.3 * a, d, hh);
            st.kick *= (-9.0 * z).exp();
            let u = st.la;
            let m = st.ld;
            let gdir = (if st.pk_dir.is_finite() { st.pk_dir } else { -PI / 2.0 }) + s.f("dir") * DEG + s.f("curve") * DEG * 0.5;
            let mut b = wrap(PI / 2.0 - gdir);
            if b.abs() > PI - 0.12 {
                b = PI * sgn;
            }
            let mm = (st.lf * b - st.body_a * st.lf) * (0.4 + 0.6 * m.min(1.0));
            let tv = st.tvx * st.lf * u;
            h(&mut st.tr, tv, 18.0, 1.2 * 18f32.sqrt());
            let yy = st.lf_t > 0.0;
            let x = if yy { 10.0 } else { 28.0 };
            h(&mut st.hg, mm, x, 2.0 * if yy { 0.62 } else { 0.8 } * f32::sqrt(x));
            let a = st.hg.a;
            h(&mut st.hg_t, a, 0.7 * x, 2.0 * if yy { 0.5 } else { 0.75 } * f32::sqrt(0.7 * x));
        }
        "wing" => {
            let r = s.f("range") * DEG;
            let warp = |n: f32, e: f32| n + (2.0 * (0.5 - e) * PI / (1.0 - (TAU * e).cos()).max(0.001)).clamp(-0.95, 0.95) * (1.0 - (TAU * n).cos()) / TAU;
            let c = 0.5 - 0.5 * (0.5 - s.f("down") / 100.0);
            let period = s.f("period").max(0.1);
            let frac = |x: f32| x - x.floor();
            let amp = s.f("amp") / 100.0;
            let ph = frac((t - st.w_t0) / period);
            let fl = (TAU * warp(ph, c)).cos() * amp;
            let d_t = s.f("flapT");
            let nn = s.f("flaps");
            let u = t - st.w_press;
            let m = 0.85;
            let gg = -0.85 * s.f("depth") / 100.0;
            let b = 0.18;
            let mm = 0.6;
            let y = b + nn * d_t;
            let mut x = m;
            let mut w = 0.0;
            if (0.0..y + mm).contains(&u) {
                w = if u < b {
                    smoother(u / b)
                } else if u < y {
                    1.0
                } else {
                    1.0 - smoother((u - y) / mm)
                };
                if (b..y).contains(&u) {
                    if st.w_sync != Some(st.w_press) {
                        st.w_t0 = st.w_press + y;
                        st.w_sync = Some(st.w_press);
                    }
                    let tt = ((u - b) / d_t.max(0.01)) % 1.0;
                    x = gg + (m - gg) * ((TAU * tt).cos() + 1.0) / 2.0;
                }
            }
            let kph = frac((t - st.w_t0) / period);
            let aa = if (b..y + mm).contains(&u) { (TAU * warp(kph, c)).cos() * amp } else { fl };
            let mut v = (if (0.0..b).contains(&u) { st.w_from } else { aa }) * (1.0 - w) + x * w;
            let pl = st.lf.clamp(0.0, 1.0);
            if pl > 0.01 {
                let h0 = *st.h_t0.get_or_insert(t);
                let tt = 1.5 / (0.5 + st.lsp);
                let n = ((t - h0) % tt) / tt;
                let hv = if n < 0.27 {
                    m + (gg - m) * smoother(n / 0.27)
                } else if n < 0.73 {
                    gg + (m - gg) * smoother((n - 0.27) / 0.46)
                } else {
                    m
                };
                v = v * (1.0 - pl) + (m + (hv - m) * st.la) * pl;
            } else {
                st.h_t0 = None;
            }
            st.w_g = Some(v);
            let tq = v * r;
            let e = s.f("soft") / 100.0;
            let o = lerp(1.0, 0.6, s.f("bounce") / 100.0);
            let ss = lerp(900.0, 500.0, if w < 0.5 { e } else { 0.0 });
            let lc = 2.0 * o.max(0.85) * ss.sqrt();
            let rk = lerp(500.0, 45.0, e);
            let ii = 2.0 * o * rk.sqrt();
            for n in 0..2 {
                let sg = if n == 1 { -1.0 } else { 1.0 };
                h(&mut st.wing[n], sg * tq, ss, lc);
                let a = st.wing[n].a;
                h(&mut st.wing_tip[n], a + sg * st.ly, rk, ii);
            }
        }
        "prop" => {
            if s.s("anim") == "peek" && st.pk0.is_none_or(|p0| p0 > t) {
                st.pk0 = Some(t - 0.5 * s.f("pkWait"));
            }
        }
        _ => {}
    }
}

/// Prop pose → (x, y, rot, sx, sy, bottom-anchored) in 800 space.
fn prop_state(s: &S, st: &State, pp: &PropPic, t: f32) -> (f32, f32, f32, f32, f32, bool) {
    let pos = s.pt("pos").unwrap_or([0.0, 0.0]);
    let c = pp.cx + pos[0];
    let p = pp.cy + pos[1];
    let w = pp.w * s.f("scale") / 100.0;
    let (mut x, mut y, mut rot, mut sx, mut sy) = (c, p, 0.0, 1.0, 1.0);
    match s.s("anim") {
        "hop" => {
            let ev = s.f("hopEvery");
            let ph = (t % if ev > 0.0 { ev } else { 1e9 }) / 0.55;
            let pa = st.t_hop.map(|th| (t - th) / 0.55).unwrap_or(9.0);
            let o = if (0.0..1.2).contains(&pa) { pa } else { ph };
            y = p - if o < 1.0 { 4.0 * o * (1.0 - o) * s.f("hopH") } else { 0.0 };
            let l = s.f("hopSquash") / 100.0;
            if (1.0..1.18).contains(&o) {
                let q = (PI * (o - 1.0) / 0.18).sin();
                sy = 1.0 - 0.5 * l * q;
                sx = 1.0 + 0.35 * l * q;
            } else if o < 0.08 {
                let q = (PI * o / 0.08).sin();
                sy = 1.0 - 0.3 * l * q;
                sx = 1.0 + 0.2 * l * q;
            }
            return (x, y, rot, sx, sy, true);
        }
        "float" => {
            let r = if s.f("flPeriod") > 0.0 { s.f("flPeriod") } else { 4.0 };
            let a = st.t_bump.map(|b| t - b).unwrap_or(9.0);
            let bump = if (0.0..1.5).contains(&a) { (PI * a / 0.6).sin() * (-2.5 * a).exp() * 18.0 } else { 0.0 };
            x += s.f("flRx") * (TAU * t / r).sin();
            y += s.f("flRy") * (TAU * t / (1.37 * r) + 1.0).sin() - bump;
            rot = 6.0 * DEG * (s.f("flRx") / 40.0).min(1.0) * (TAU * t / r).cos();
        }
        "shake" => {
            let dur = if s.f("shDur") > 0.0 { s.f("shDur") } else { 0.6 };
            let ev = s.f("shEvery");
            let mut o = (t % if ev > 0.0 { ev } else { 1e9 }) / dur;
            if let Some(ts) = st.t_shake {
                if (0.0..dur).contains(&(t - ts)) {
                    o = (t - ts) / dur;
                }
            }
            if o < 1.0 {
                let n = (1.0 - o).powi(2);
                x += s.f("shAmp") * (TAU * 9.0 * o).sin() * n;
                rot = s.f("shDeg") * DEG * (TAU * 7.0 * o + 1.0).sin() * n;
            }
        }
        "roll" => {
            let e = c + s.f("rlX1");
            let r = c + s.f("rlX2");
            let span = { let d = (r - e).abs(); if d == 0.0 { 1.0 } else { d } };
            let a = span / s.f("rlSpeed").max(10.0);
            let o = s.f("rlPause");
            let l = 2.0 * (a + o);
            let q = ((t % l) + l) % l;
            let u = if q < o {
                0.0
            } else if q < o + a {
                smooth((q - o) / a)
            } else if q < 2.0 * o + a {
                1.0
            } else {
                1.0 - smooth((q - 2.0 * o - a) / a)
            };
            x = e + (r - e) * u;
            rot = (x - e) / (w / 2.0).max(1.0);
            let m = st.t_bump.map(|b| (t - b) / 0.45).unwrap_or(9.0);
            y = p - if (0.0..1.0).contains(&m) { 4.0 * m * (1.0 - m) * 24.0 } else { 0.0 };
        }
        "peek" => {
            let (wt, sy_) = (s.f("pkWait"), s.f("pkStay"));
            let (out, back) = (0.38, 0.32);
            let l = wt + out + sy_ + back;
            let mut p0 = st.pk0.unwrap_or(t - 0.5 * wt);
            if p0 > t {
                p0 = t - 0.5 * wt;
            }
            while t - p0 > l {
                p0 += l;
            }
            let cc = t - p0;
            let be = |x: f32| 1.0 + 2.6 * (x - 1.0).powi(3) + 1.6 * (x - 1.0).powi(2);
            let q = if cc < wt {
                0.0
            } else if cc < wt + out {
                be((cc - wt) / out)
            } else if cc < wt + out + sy_ {
                1.0
            } else {
                1.0 - ((cc - wt - out - sy_) / back).powi(3)
            };
            x += s.f("pkDx") * q;
            y += s.f("pkDy") * q;
            rot = 10.0 * DEG * if s.f("pkDx") >= 0.0 { 1.0 } else { -1.0 } * q;
        }
        _ => {}
    }
    (x, y, rot, sx, sy, false)
}
