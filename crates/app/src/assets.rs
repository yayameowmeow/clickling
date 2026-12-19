// SPDX-License-Identifier: GPL-3.0-or-later
//! A character's pictures, prepared for drawing at the current pet size:
//! display-resolution textures plus derived silhouettes (shadows, outline),
//! and the alpha analyses used for layout, bubbles and hit-testing.

use crate::gfx::{TexId, Textures};
use crate::img::{self, Decoded};
use clickling_core::js::Obj;
use clickling_core::store::Store;
use image::RgbaImage;
use serde_json::Value;
use std::collections::HashMap;

/// A silhouette texture (white, premultiplied) derived from an image.
#[derive(Clone, Copy, Debug)]
pub struct Sil {
    pub tex: TexId,
    /// Padding added around the image, in texture pixels.
    pub pad: f32,
}

pub struct ImgAsset {
    pub src: Src,
    /// One texture per frame, premultiplied, padded by `PAD` px.
    pub frames: Vec<TexId>,
    /// Texture size without padding.
    pub tw: u32,
    pub th: u32,
    pub floor: Option<Sil>,
    pub neck: Option<Sil>,
    pub outline: Option<Sil>,
}

pub const PAD: u32 = 2;

/// What is kept of a source picture once its textures are built (the
/// decoded frames are dropped): its size, frame timing and, for
/// hit-testing, the first frame's alpha at texture size.
pub struct Src {
    w: u32,
    h: u32,
    delays: Vec<u32>,
    /// `aw`×`ah`; empty for pictures prepared elsewhere (rig, bubble, pat).
    alpha: Vec<u8>,
    aw: u32,
    ah: u32,
}

impl Src {
    fn new(dec: &Decoded, first: Option<&RgbaImage>) -> Src {
        let (alpha, aw, ah) = match first {
            Some(f) => (f.pixels().map(|p| p[3]).collect(), f.width(), f.height()),
            None => (Vec::new(), 0, 0),
        };
        Src { w: dec.w(), h: dec.h(), delays: dec.delays.clone(), alpha, aw, ah }
    }
    pub fn w(&self) -> u32 {
        self.w
    }
    pub fn h(&self) -> u32 {
        self.h
    }
    pub fn animated(&self) -> bool {
        self.delays.len() > 1
    }
    pub fn total_ms(&self) -> u32 {
        img::total_ms(&self.delays)
    }
    /// Alpha of the first frame, fitted into the unit square, at (fx, fy).
    pub fn alpha_at(&self, fx: f32, fy: f32) -> u8 {
        let fb = img::fit_box(self.w, self.h);
        let u = (fx - fb[0]) / fb[2];
        let v = (fy - fb[1]) / fb[3];
        if self.alpha.is_empty() || !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) {
            return 0;
        }
        let x = ((u * self.aw as f32) as u32).min(self.aw - 1);
        let y = ((v * self.ah as f32) as u32).min(self.ah - 1);
        self.alpha[(y * self.aw + x) as usize]
    }
}

impl ImgAsset {
    pub fn tex_at(&self, ms: f64) -> TexId {
        self.frames[img::frame_at(&self.src.delays, ms).min(self.frames.len() - 1)]
    }
    /// The image's rect inside a `size` square (contain, bottom-centered).
    pub fn fit_rect(&self, x: f32, y: f32, size: f32) -> [f32; 4] {
        let fb = img::fit_box(self.src.w, self.src.h);
        [x + fb[0] * size, y + fb[1] * size, fb[2] * size, fb[3] * size]
    }
    /// Expand a drawn rect to cover the texture's padding of `pad` texture px.
    pub fn expand(&self, r: [f32; 4], pad: f32) -> [f32; 4] {
        let sx = r[2] / self.tw.max(1) as f32;
        let sy = r[3] / self.th.max(1) as f32;
        [r[0] - pad * sx, r[1] - pad * sy, r[2] + 2.0 * pad * sx, r[3] + 2.0 * pad * sy]
    }
}

/// Visible boxes as fractions of the size square: [x, y, w, h].
#[derive(Clone, Copy, Debug, Default)]
pub struct Boxes {
    pub vis: Option<[f32; 4]>,
    pub core: Option<[f32; 4]>,
    pub talk: Option<[f32; 4]>,
    pub headb: Option<[f32; 4]>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Params {
    pub size: f32,
    pub ppp: f32,
    pub floor_sigma: f32,
    pub neck_sigma: f32,
    /// (mode, radius px) for the outline; mode 0 none, 1 line, 2 glow
    pub outline: (u8, f32),
}

pub struct CharAssets {
    pub imgs: HashMap<String, ImgAsset>,
    pub head_origin: f32,
    pub top_anchor: [f32; 2],
    pub params: Params,
    pub boxes: Boxes,
    pub boxes_flip: Boxes,
    /// head pat area: 96×96 grid (true = head), unflipped
    pub pat_area: Option<Vec<bool>>,
}

pub const LAYERS: [(&str, &str, &str); 6] = [
    ("back", "back1", "back2"),
    ("side", "side1", "side2"),
    ("ex1", "ex1", "ex1p"),
    ("ex2", "ex2", "ex2p"),
    ("ex3", "ex3", "ex3p"),
    ("ex4", "ex4", "ex4p"),
];

fn slot_names() -> Vec<String> {
    clickling_core::model::all_slots()
}

fn plane(img: &RgbaImage, pad: u32) -> (Vec<f32>, usize, usize) {
    let p = img::pad(img, pad);
    (img::alpha_of(&p), p.width() as usize, p.height() as usize)
}

fn make_sil(tx: &Textures, a: Vec<f32>, w: usize, h: usize, pad: u32) -> Sil {
    Sil { tex: tx.add(img::to_pixels(img::from_alpha(w as u32, h as u32, &a)), true), pad: pad as f32 }
}

impl CharAssets {
    /// Decode every picture of a character (no textures yet).
    pub fn decode(store: &Store, id: &str, c: &Obj) -> HashMap<String, Decoded> {
        let mut out = HashMap::new();
        for slot in slot_names() {
            if let Some(b) = store.slot_image(id, c, &slot) {
                if let Some(d) = img::decode(&b) {
                    out.insert(slot, d);
                }
            }
        }
        if let Some(rig) = c.get("rig").and_then(Value::as_array) {
            for p in rig {
                let (Some(rid), Some(f)) = (p["id"].as_str(), p["img"].as_str()) else { continue };
                if f.is_empty() {
                    continue;
                }
                if let Some(d) = store.read_file(id, f).and_then(|b| img::decode(&b)) {
                    out.insert(format!("rig:{rid}"), d);
                }
            }
        }
        for (ev, t) in clickling_core::transitions::parse(c.get(clickling_core::transitions::KEY)) {
            if let Some(d) = store.read_file(id, &t.file).and_then(|b| img::decode(&b)) {
                out.insert(format!("tr:{ev}"), d);
            }
        }
        for (_, t) in clickling_core::tweens::parse(c.get(clickling_core::tweens::KEY)) {
            for f in t.in_.iter().chain(&t.out) {
                if let Some(d) = store.read_file(id, &f.file).and_then(|b| img::decode(&b)) {
                    out.insert(format!("tw:{}", f.file), d);
                }
            }
        }
        if let Some(eyes) = clickling_core::eyes::Eyes::parse(c) {
            for file in eyes.files() {
                if !out.contains_key(file)
                    && let Some(frame) = store.read_file(id, file).and_then(|b| clickling_core::eyes::decode(&b))
                {
                    out.insert(file.to_owned(), Decoded { frames: vec![frame], delays: vec![100] });
                }
            }
        }
        out
    }

    /// Textures and analyses for the current size. The decoded pictures are
    /// only borrowed: the caller drops them once the rig has its own.
    pub fn build(tx: &Textures, decoded: &HashMap<String, Decoded>, c: &Obj, params: Params) -> CharAssets {
        let target = (params.size * params.ppp).round().max(8.0) as u32;
        let mut imgs = HashMap::new();
        let head1 = decoded.get("head1").map(Decoded::first);
        let body = decoded.get("body").map(Decoded::first);
        let floor_layers: Vec<&str> = floor_layer_slots(c);
        for (slot, dec) in decoded {
            let slot = slot.clone();
            if slot.starts_with("rig:") || slot.starts_with("bb") || slot.starts_with("petImg") {
                // Rig pictures are prepared by the rig; bubble/particle images elsewhere.
                imgs.insert(slot, ImgAsset { tw: dec.w(), th: dec.h(), frames: vec![], src: Src::new(dec, None), floor: None, neck: None, outline: None });
                continue;
            }
            let max_side = if dec.w().max(dec.h()) as f32 > target as f32 / 0.85 && !dec.animated() { target } else { u32::MAX };
            let max_side = if dec.animated() { target.max(dec.w().max(dec.h()).min(target * 2)) } else { max_side };
            let mut frames = Vec::new();
            let mut first: Option<RgbaImage> = None;
            for f in &dec.frames {
                let p = img::fit_premul(f, max_side);
                if first.is_none() {
                    first = Some(p.clone());
                }
                frames.push(tx.add(img::to_pixels(img::pad(&p, PAD)), true));
            }
            let first = first.unwrap();
            let (tw, th) = (first.width(), first.height());
            // Texture px per CSS px (for converting blur radii).
            let tpp = tw as f32 / (img::fit_box(dec.w(), dec.h())[2] * params.size).max(1.0);
            let mut a = ImgAsset { src: Src::new(dec, Some(&first)), frames, tw, th, floor: None, neck: None, outline: None };
            let is_floor = slot == "body" || slot == "body2" || slot.starts_with("tw:tw_body") || floor_layers.contains(&slot.as_str());
            if is_floor && params.floor_sigma > 0.05 {
                let s = params.floor_sigma * tpp;
                let pad = (3.0 * s).ceil() as u32 + PAD;
                let (pl, w, h) = plane(&first, pad);
                a.floor = Some(make_sil(tx, img::blur(&pl, w, h, s), w, h, pad));
            }
            if slot == "head1" && params.neck_sigma > 0.05 {
                let s = params.neck_sigma * tpp;
                let pad = (3.0 * s).ceil() as u32 + PAD;
                let (pl, w, h) = plane(&first, pad);
                a.neck = Some(make_sil(tx, img::blur(&pl, w, h, s), w, h, pad));
            }
            if params.outline.0 > 0 && !slot.starts_with("tr:") && !slot.starts_with("eye_") {
                let r = params.outline.1 * tpp;
                let pad = (r * 2.5 + 3.0).ceil() as u32 + PAD;
                let (pl, w, h) = plane(&first, pad);
                let bin: Vec<f32> = pl.iter().map(|v| if *v >= 0.5 { 1.0 } else { 0.0 }).collect();
                let out = if params.outline.0 == 1 { img::blur(&img::dilate(&bin, w, h, r), w, h, 0.6 * tpp) } else { img::blur(&bin, w, h, 0.9 * r) };
                a.outline = Some(make_sil(tx, out, w, h, pad));
            }
            imgs.insert(slot, a);
        }
        CharAssets {
            imgs,
            head_origin: img::head_origin(head1),
            top_anchor: img::top_anchor(head1),
            params,
            boxes: compute_boxes(decoded, c, false),
            boxes_flip: compute_boxes(decoded, c, true),
            pat_area: pat_area(head1, body, c),
        }
    }

    pub fn boxes(&self, flip: bool) -> &Boxes {
        if flip { &self.boxes_flip } else { &self.boxes }
    }
}

fn compute_boxes(decoded: &HashMap<String, Decoded>, c: &Obj, flip: bool) -> Boxes {
    let get = |s: &str| decoded.get(s).map(Decoded::first);
    let core: Vec<&RgbaImage> = ["body", "head1"].iter().filter_map(|s| get(s)).collect();
    let mut vis = core.clone();
    let mut talk = core.clone();
    for (key, a, _) in LAYERS {
        if let Some(i) = get(a) {
            vis.push(i);
            let pos = c.get(&format!("{key}Pos")).and_then(Value::as_str).unwrap_or(if key == "back" { "behindBody" } else { "front" });
            if pos != "behindBody" {
                talk.push(i);
            }
        }
    }
    let head: Vec<&RgbaImage> = get("head1").into_iter().collect();
    Boxes {
        vis: img::visible_bounds(&vis, flip),
        core: img::visible_bounds(&core, flip),
        talk: img::visible_bounds(&talk, flip),
        headb: img::visible_bounds(&head, flip),
    }
}

impl CharAssets {
    pub fn free(&self, tx: &Textures) {
        for a in self.imgs.values() {
            for t in &a.frames {
                tx.free(*t);
            }
            for s in [a.floor, a.neck, a.outline].into_iter().flatten() {
                tx.free(s.tex);
            }
        }
    }

    /// The 52-wide hit mask over the window (see pet-spec §1.6).
    pub fn hit_mask(&self, c: &Obj, win_w: f32, win_h: f32, size: f32, bz: f32, flip: bool) -> (usize, usize, Vec<bool>) {
        // Cells of about size/80 points (3-8): fine enough that gaps between
        // e.g. head and arms let clicks through.
        let cell = (size / 80.0).clamp(3.0, 8.0);
        let gw = ((win_w / cell).round() as usize).max(1);
        let gh = ((win_h / cell).round() as usize).max(1);
        // Grow the shape by how far the head moves while breathing, plus a
        // little, so it covers the drawing as it moves.
        let amp = if c.get("breathe").and_then(serde_json::Value::as_bool).unwrap_or(true) {
            c.get("breathAmp").and_then(serde_json::Value::as_f64).unwrap_or(12.0).max(0.0) as f32
        } else {
            0.0
        };
        let grow = ((size * amp / 1000.0 + 2.0) / (win_w / gw as f32)).ceil().max(1.0) as i32;
        let rx = (win_w - size) / 2.0 / win_w * gw as f32;
        let ry = bz / win_h * gh as f32;
        let rw = size / win_w * gw as f32;
        let rh = size / win_h * gh as f32;
        let mut cells = vec![false; gw * gh];
        let mut imgs: Vec<&Src> = Vec::new();
        for s in ["body", "head1"] {
            if let Some(a) = self.imgs.get(s) {
                imgs.push(&a.src);
            }
        }
        for (_, a, _) in LAYERS {
            if let Some(i) = self.imgs.get(a) {
                imgs.push(&i.src);
            }
        }
        // Sample each grid cell over the character rect (2×2 sub-samples).
        for gy in 0..gh {
            for gx in 0..gw {
                let mut hit = false;
                'sub: for sy in 0..2 {
                    for sx in 0..2 {
                        let fx = ((gx as f32 + (sx as f32 + 0.5) / 2.0) - rx) / rw;
                        let fy = ((gy as f32 + (sy as f32 + 0.5) / 2.0) - ry) / rh;
                        if !(0.0..1.0).contains(&fx) || !(0.0..1.0).contains(&fy) {
                            continue;
                        }
                        let fx = if flip { 1.0 - fx } else { fx };
                        for im in &imgs {
                            if im.alpha_at(fx, fy) > 12 {
                                hit = true;
                                break 'sub;
                            }
                        }
                    }
                }
                cells[gy * gw + gx] = hit;
            }
        }
        if imgs.is_empty() || !cells.iter().any(|c| *c) {
            // rectMask fallback
            for gy in 0..gh {
                for gx in 0..gw {
                    let (x, y) = (gx as f32 + 0.5, gy as f32 + 0.5);
                    cells[gy * gw + gx] = x >= rx && x < rx + rw && y >= ry && y < ry + rh;
                }
            }
        }
        // Dilate by `grow` cells (a disc).
        let mut out = cells.clone();
        for gy in 0..gh {
            for gx in 0..gw {
                if cells[gy * gw + gx] {
                    for dy in -grow..=grow {
                        for dx in -grow..=grow {
                            if dx * dx + dy * dy > grow * grow + grow {
                                continue;
                            }
                            let (x, y) = (gx as i32 + dx, gy as i32 + dy);
                            if x >= 0 && y >= 0 && (x as usize) < gw && (y as usize) < gh {
                                out[y as usize * gw + x as usize] = true;
                            }
                        }
                    }
                }
            }
        }
        (gw, gh, out)
    }
}

fn floor_layer_slots(c: &Obj) -> Vec<&'static str> {
    let mut v = Vec::new();
    for (key, a, b) in LAYERS {
        let pos = c.get(&format!("{key}Pos")).and_then(Value::as_str).unwrap_or(if key == "back" { "behindBody" } else { "front" });
        if pos == "behindBody" {
            v.push(a);
            v.push(b);
        }
    }
    v
}

/// pet-area.js: the head region used when petArea is "head".
fn pat_area(head1: Option<&RgbaImage>, body: Option<&RgbaImage>, c: &Obj) -> Option<Vec<bool>> {
    let head1 = head1?;
    let n = 96;
    let hg = img::alpha_grid(head1, n, false);
    let pc = c.get("petCut").and_then(Value::as_f64).unwrap_or(0.0);
    let cut = if pc > 0.0 {
        (pc / 100.0) as f32
    } else {
        let first = body.and_then(|b| {
            let bg = img::alpha_grid(b, n, false);
            (0..n).find(|&y| bg[y * n..(y + 1) * n].iter().filter(|&&a| a > 40).count() >= 3)
        });
        match first {
            Some(r) => (r as f32 / n as f32 + 0.03).min(1.0),
            None => 1.0,
        }
    };
    let rows = (cut * n as f32).round() as usize;
    let mut g = vec![false; n * n];
    for y in 0..rows.min(n) {
        for x in 0..n {
            g[y * n + x] = hg[y * n + x] > 12;
        }
    }
    g.iter().any(|v| *v).then_some(g)
}
