// SPDX-License-Identifier: GPL-3.0-or-later
//! Layered pictures: Krita documents (`.kra`) and OpenRaster (`.ora`).
//!
//! Both are zip files with a flattened `mergedimage.png` and the separate
//! layers. OpenRaster layers are plain PNGs listed in `stack.xml`. Krita layers
//! are tiled paint devices described by `maindoc.xml` (see [`read_device`]), and
//! a Krita animation keeps one paint device per keyframe.
//!
//! Everything is scaled down while it is read so the longest side is at most
//! [`MAX_SIDE`]: Krita canvases can be enormous and character pictures are shown
//! a few hundred pixels tall.

use image::RgbaImage;
use std::io::{Cursor, Read};

/// Longest side of pictures made from layered files.
pub const MAX_SIDE: u32 = 1600;
/// Most frames read from a Krita animation.
const MAX_FRAMES: usize = 240;

type Zip<'a> = zip::ZipArchive<Cursor<&'a [u8]>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Kra,
    Ora,
}

impl Format {
    pub fn name(self) -> &'static str {
        match self {
            Format::Kra => "Krita",
            Format::Ora => "OpenRaster",
        }
    }
}

/// A picture placed on the (scaled) document canvas. Straight alpha.
#[derive(Clone)]
pub struct Placed {
    pub x: i32,
    pub y: i32,
    pub img: RgbaImage,
}

/// One entry in the layer list (groups included, top to bottom).
pub struct Layer {
    pub name: String,
    /// Names of the groups it sits in, joined with " / ".
    pub path: String,
    pub visible: bool,
    pub group: bool,
    /// The layer (or the group's layers combined), opacity applied. None when
    /// it is empty or can't be read.
    pub img: Option<Placed>,
    /// Why the layer can't be used, when it can't.
    pub note: Option<String>,
}

pub struct Anim {
    pub frames: Vec<RgbaImage>,
    pub delays: Vec<u32>,
}

pub struct Doc {
    pub format: Format,
    /// Scaled canvas size.
    pub w: u32,
    pub h: u32,
    /// Original canvas size.
    pub src_w: u32,
    pub src_h: u32,
    pub layers: Vec<Layer>,
    /// The whole picture as the painting program shows it.
    pub merged: RgbaImage,
    /// Frames of a Krita animation, when there is one.
    pub anim: Option<Anim>,
    /// Things that were left out or approximated.
    pub notes: Vec<String>,
    /// Clickling's own combination of the layers (to compare with `merged`).
    #[cfg(test)]
    own: RgbaImage,
}

impl Doc {
    /// A layer on the full canvas, ready to save as a character picture.
    pub fn canvas_of(&self, p: &Placed) -> RgbaImage {
        let mut c = RgbaImage::new(self.w, self.h);
        image::imageops::overlay(&mut c, &p.img, p.x as i64, p.y as i64);
        c
    }
}

/// Whether `b` is a Krita or OpenRaster file.
pub fn sniff(b: &[u8]) -> Option<Format> {
    if !b.starts_with(b"PK\x03\x04") {
        return None;
    }
    let mut z = zip::ZipArchive::new(Cursor::new(b)).ok()?;
    let mt = read_entry(&mut z, "mimetype").ok()?;
    match mt.trim_ascii() {
        b"application/x-krita" => Some(Format::Kra),
        b"image/openraster" => Some(Format::Ora),
        _ => None,
    }
}

/// Read a layered file.
pub fn open(b: &[u8]) -> Result<Doc, String> {
    let fmt = sniff(b).ok_or("not a Krita or OpenRaster file")?;
    let mut z = zip::ZipArchive::new(Cursor::new(b)).map_err(|e| e.to_string())?;
    match fmt {
        Format::Kra => open_kra(&mut z),
        Format::Ora => open_ora(&mut z),
    }
}

/// The file as one character picture: an animated PNG for a Krita animation,
/// otherwise the flattened picture as a PNG. Fits the picture size limit.
pub fn picture(b: &[u8]) -> Result<Vec<u8>, String> {
    let limit = clickling_core::store::MAX_IMG;
    let fmt = sniff(b).ok_or("not a Krita or OpenRaster file")?;
    let mut z = zip::ZipArchive::new(Cursor::new(b)).map_err(|e| e.to_string())?;
    // Fast path: no animation and a flattened picture inside.
    let animated = fmt == Format::Kra && read_entry(&mut z, "maindoc.xml").is_ok_and(|d| String::from_utf8_lossy(&d).contains("keyframes=\""));
    if !animated {
        if let Ok(m) = read_entry(&mut z, "mergedimage.png") {
            if let Some(img) = decode_png_scaled(&m) {
                return crate::img::encode_apng_fit(vec![img], &[100], limit);
            }
        }
    }
    let doc = open(b)?;
    match doc.anim {
        Some(a) => crate::img::encode_apng_fit(a.frames, &a.delays, limit),
        None => crate::img::encode_apng_fit(vec![doc.merged], &[100], limit),
    }
}

// ---------------------------------------------------------------- zip / xml

fn read_entry(z: &mut Zip, name: &str) -> Result<Vec<u8>, String> {
    let mut f = z.by_name(name).map_err(|_| format!("{name} is missing"))?;
    let mut v = Vec::with_capacity(f.size().min(1 << 28) as usize);
    f.read_to_end(&mut v).map_err(|e| e.to_string())?;
    Ok(v)
}

/// Read the entry whose path ends with `suffix` (Krita puts layers under a
/// folder named after the image).
fn read_suffix(z: &mut Zip, suffix: &str) -> Option<Vec<u8>> {
    let name = z
        .file_names()
        .filter_map(|n| n.ok())
        .find(|n| n.ends_with(suffix) && (n.len() == suffix.len() || n[..n.len() - suffix.len()].ends_with('/')))?
        .into_owned();
    read_entry(z, &name).ok()
}

fn parse_xml(s: &str) -> Result<roxmltree::Document<'_>, roxmltree::Error> {
    roxmltree::Document::parse_with_options(s, roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() })
}

fn attr<'a>(n: &roxmltree::Node<'a, 'a>, k: &str) -> &'a str {
    n.attribute(k).unwrap_or("")
}

fn attr_i(n: &roxmltree::Node, k: &str) -> i32 {
    attr(n, k).trim().parse::<f64>().map(|v| v.round() as i32).unwrap_or(0)
}

fn child<'a>(n: &roxmltree::Node<'a, 'a>, tag: &str) -> Option<roxmltree::Node<'a, 'a>> {
    n.children().find(|c| c.has_tag_name(tag))
}

// ---------------------------------------------------------------- scaling grid

/// Maps source canvas pixels onto the scaled canvas (box filter).
struct Grid {
    w: u32,
    h: u32,
    tw: u32,
    th: u32,
    /// Source pixels per target column / row.
    cx: Vec<u32>,
    cy: Vec<u32>,
    mx: Vec<u32>,
    my: Vec<u32>,
}

impl Grid {
    fn new(w: u32, h: u32) -> Grid {
        let (w, h) = (w.max(1), h.max(1));
        let s = (MAX_SIDE as f64 / w.max(h) as f64).min(1.0);
        let tw = ((w as f64 * s).round() as u32).max(1);
        let th = ((h as f64 * s).round() as u32).max(1);
        let map = |n: u32, t: u32| -> Vec<u32> { (0..n).map(|i| (i as u64 * t as u64 / n as u64) as u32).collect() };
        let (mx, my) = (map(w, tw), map(h, th));
        let mut cx = vec![0; tw as usize];
        let mut cy = vec![0; th as usize];
        for &x in &mx {
            cx[x as usize] += 1;
        }
        for &y in &my {
            cy[y as usize] += 1;
        }
        Grid { w, h, tw, th, cx, cy, mx, my }
    }

}

/// Premultiplied sums of source pixels per target pixel.
struct Accum<'g> {
    g: &'g Grid,
    sum: Vec<[f32; 4]>,
    /// Source pixels that came from data (the rest are the default pixel).
    got: Vec<u32>,
}

impl<'g> Accum<'g> {
    fn new(g: &'g Grid) -> Accum<'g> {
        let n = (g.tw * g.th) as usize;
        Accum { g, sum: vec![[0.0; 4]; n], got: vec![0; n] }
    }

    /// Add one source pixel (straight alpha, 0..1) at source canvas coords.
    #[inline]
    fn add(&mut self, x: i32, y: i32, p: [f32; 4]) {
        if x < 0 || y < 0 || x as u32 >= self.g.w || y as u32 >= self.g.h {
            return;
        }
        let i = (self.g.my[y as usize] * self.g.tw + self.g.mx[x as usize]) as usize;
        let s = &mut self.sum[i];
        s[0] += p[0] * p[3];
        s[1] += p[1] * p[3];
        s[2] += p[2] * p[3];
        s[3] += p[3];
        self.got[i] += 1;
    }

    fn add_rgba(&mut self, img: &RgbaImage, ox: i32, oy: i32) {
        for (x, y, p) in img.enumerate_pixels() {
            if p[3] > 0 {
                self.add(ox + x as i32, oy + y as i32, [p[0] as f32 / 255.0, p[1] as f32 / 255.0, p[2] as f32 / 255.0, p[3] as f32 / 255.0]);
            } else {
                self.add(ox + x as i32, oy + y as i32, [0.0; 4]);
            }
        }
    }

    /// Averaged premultiplied pixels; pixels without data get `default`.
    fn finish(self, default: [f32; 4]) -> Vec<[f32; 4]> {
        let g = self.g;
        let mut out = self.sum;
        for ty in 0..g.th {
            for tx in 0..g.tw {
                let i = (ty * g.tw + tx) as usize;
                let total = (g.cx[tx as usize] * g.cy[ty as usize]).max(1);
                let rest = total.saturating_sub(self.got[i]) as f32;
                let d = default;
                let s = &mut out[i];
                if rest > 0.0 && d[3] > 0.0 {
                    s[0] += d[0] * d[3] * rest;
                    s[1] += d[1] * d[3] * rest;
                    s[2] += d[2] * d[3] * rest;
                    s[3] += d[3] * rest;
                }
                let k = 1.0 / total as f32;
                for c in s.iter_mut() {
                    *c *= k;
                }
            }
        }
        out
    }
}

// ---------------------------------------------------------------- blending

/// Layer blend modes Clickling can combine. Others fall back to Normal.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Blend {
    Normal,
    Multiply,
    Screen,
    Add,
    Subtract,
    Darken,
    Lighten,
    Overlay,
    Erase,
}

impl Blend {
    /// From a Krita `compositeop` or an OpenRaster `composite-op`.
    fn from_name(op: &str) -> Option<Blend> {
        Some(match op {
            "" | "normal" | "svg:src-over" => Blend::Normal,
            "multiply" | "svg:multiply" => Blend::Multiply,
            "screen" | "svg:screen" => Blend::Screen,
            "add" | "linear_dodge" | "svg:plus" => Blend::Add,
            "subtract" => Blend::Subtract,
            "darken" | "svg:darken" => Blend::Darken,
            "lighten" | "svg:lighten" => Blend::Lighten,
            "overlay" | "svg:overlay" => Blend::Overlay,
            "erase" | "svg:dst-out" => Blend::Erase,
            _ => return None,
        })
    }

    #[inline]
    fn f(self, b: f32, s: f32) -> f32 {
        match self {
            Blend::Multiply => b * s,
            Blend::Screen => b + s - b * s,
            Blend::Add => (b + s).min(1.0),
            Blend::Subtract => (b - s).max(0.0),
            Blend::Darken => b.min(s),
            Blend::Lighten => b.max(s),
            Blend::Overlay => {
                if b <= 0.5 {
                    2.0 * b * s
                } else {
                    1.0 - 2.0 * (1.0 - b) * (1.0 - s)
                }
            }
            Blend::Normal | Blend::Erase => s,
        }
    }

    /// Put a straight-color source pixel (alpha `sa`) over premultiplied `d`.
    #[inline]
    fn over(self, d: &mut [f32; 4], sc: [f32; 3], sa: f32) {
        if sa <= 0.0 {
            return;
        }
        let da = d[3];
        let k = 1.0 - sa;
        match self {
            Blend::Normal => {
                for c in 0..3 {
                    d[c] = sc[c] * sa + d[c] * k;
                }
            }
            Blend::Erase => {
                for c in d.iter_mut() {
                    *c *= k;
                }
                return;
            }
            m => {
                for c in 0..3 {
                    let cb = if da > 0.0 { d[c] / da } else { 0.0 };
                    d[c] = sc[c] * sa * (1.0 - da) + d[c] * k + sa * da * m.f(cb, sc[c]);
                }
            }
        }
        d[3] = sa + da * k;
    }
}

// ---------------------------------------------------------------- canvas

/// A premultiplied canvas the size of the scaled document.
struct Canvas {
    w: u32,
    h: u32,
    px: Vec<[f32; 4]>,
}

impl Canvas {
    fn new(w: u32, h: u32) -> Canvas {
        Canvas { w, h, px: vec![[0.0; 4]; (w * h) as usize] }
    }

    fn from_premul(w: u32, h: u32, px: Vec<[f32; 4]>) -> Canvas {
        Canvas { w, h, px }
    }

    /// Blend a straight-alpha picture onto the canvas.
    fn draw(&mut self, p: &Placed, opacity: f32, mode: Blend) {
        for (x, y, s) in p.img.enumerate_pixels() {
            let (dx, dy) = (p.x + x as i32, p.y + y as i32);
            if s[3] == 0 || dx < 0 || dy < 0 || dx as u32 >= self.w || dy as u32 >= self.h {
                continue;
            }
            let d = &mut self.px[(dy as u32 * self.w + dx as u32) as usize];
            mode.over(d, [s[0] as f32 / 255.0, s[1] as f32 / 255.0, s[2] as f32 / 255.0], s[3] as f32 / 255.0 * opacity);
        }
    }

    fn draw_canvas(&mut self, c: &Canvas, opacity: f32, mode: Blend) {
        for (d, s) in self.px.iter_mut().zip(&c.px) {
            if s[3] <= 0.0 {
                continue;
            }
            let a = s[3].min(1.0);
            mode.over(d, [s[0] / a, s[1] / a, s[2] / a], a * opacity);
        }
    }

    fn to_image(&self) -> RgbaImage {
        let mut img = RgbaImage::new(self.w, self.h);
        for (o, p) in img.pixels_mut().zip(&self.px) {
            if p[3] > 0.0 {
                let a = p[3].min(1.0);
                let u = |c: f32| ((c / a).clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                *o = image::Rgba([u(p[0]), u(p[1]), u(p[2]), (a * 255.0 + 0.5) as u8]);
            }
        }
        img
    }

    /// Crop to the visible pixels. None when nothing is visible.
    fn to_placed(&self) -> Option<Placed> {
        let img = self.to_image();
        crop(img, 0, 0)
    }
}

fn crop(img: RgbaImage, ox: i32, oy: i32) -> Option<Placed> {
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
    for (x, y, p) in img.enumerate_pixels() {
        if p[3] > 0 {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        }
    }
    if x0 > x1 {
        return None;
    }
    let sub = image::imageops::crop_imm(&img, x0, y0, x1 - x0 + 1, y1 - y0 + 1).to_image();
    Some(Placed { x: ox + x0 as i32, y: oy + y0 as i32, img: sub })
}

fn decode_png_scaled(b: &[u8]) -> Option<RgbaImage> {
    let img = image::load_from_memory_with_format(b, image::ImageFormat::Png).ok()?.to_rgba8();
    let g = Grid::new(img.width(), img.height());
    if g.tw == img.width() && g.th == img.height() {
        return Some(img);
    }
    let mut acc = Accum::new(&g);
    acc.add_rgba(&img, 0, 0);
    Some(Canvas::from_premul(g.tw, g.th, acc.finish([0.0; 4])).to_image())
}

// ---------------------------------------------------------------- shared tree

enum Kind {
    Paint,
    Group,
    Skip,
}

struct Node {
    name: String,
    visible: bool,
    opacity: f32,
    blend: Blend,
    kind: Kind,
    /// Static picture (for animated layers: the frame at the current time).
    img: Option<Placed>,
    /// Keyframes (time, picture) of an animated layer, by time.
    frames: Vec<(i32, Option<Placed>)>,
    children: Vec<Node>,
    note: Option<String>,
}

impl Node {
    fn at(&self, t: Option<i32>) -> Option<&Placed> {
        match t {
            Some(t) if !self.frames.is_empty() => self.frames.iter().rev().find(|f| f.0 <= t).and_then(|f| f.1.as_ref()),
            _ => self.img.as_ref(),
        }
    }
}

/// Combine visible nodes (listed top first) onto a canvas.
fn render(nodes: &[Node], t: Option<i32>, w: u32, h: u32) -> Canvas {
    let mut c = Canvas::new(w, h);
    for n in nodes.iter().rev() {
        if !n.visible {
            continue;
        }
        match n.kind {
            Kind::Paint => {
                if let Some(p) = n.at(t) {
                    c.draw(p, n.opacity, n.blend);
                }
            }
            Kind::Group => {
                let sub = render(&n.children, t, w, h);
                c.draw_canvas(&sub, n.opacity, n.blend);
            }
            Kind::Skip => {}
        }
    }
    c
}

fn list_layers(nodes: &[Node], path: &str, w: u32, h: u32, out: &mut Vec<Layer>) {
    for n in nodes {
        let img = match n.kind {
            Kind::Paint => n.img.as_ref().map(|p| with_opacity(p, n.opacity)),
            Kind::Group => {
                let mut c = Canvas::new(w, h);
                c.draw_canvas(&render(&n.children, None, w, h), n.opacity, Blend::Normal);
                c.to_placed()
            }
            Kind::Skip => None,
        };
        let note = n.note.clone().or_else(|| (img.is_none() && !matches!(n.kind, Kind::Skip)).then(|| "empty".to_string()));
        out.push(Layer { name: n.name.clone(), path: path.to_string(), visible: n.visible, group: matches!(n.kind, Kind::Group), img, note });
        if matches!(n.kind, Kind::Group) {
            let p = if path.is_empty() { n.name.clone() } else { format!("{path} / {}", n.name) };
            list_layers(&n.children, &p, w, h, out);
        }
    }
}

fn with_opacity(p: &Placed, o: f32) -> Placed {
    let mut p = p.clone();
    if o < 1.0 {
        for px in p.img.pixels_mut() {
            px[3] = (px[3] as f32 * o + 0.5) as u8;
        }
    }
    p
}

fn finish_doc(format: Format, g: &Grid, nodes: Vec<Node>, merged: Option<RgbaImage>, anim: Option<Anim>, mut notes: Vec<String>) -> Doc {
    let mut layers = Vec::new();
    list_layers(&nodes, "", g.tw, g.th, &mut layers);
    #[cfg(test)]
    let own = render(&nodes, None, g.tw, g.th).to_image();
    let merged = merged.filter(|m| m.dimensions() == (g.tw, g.th)).unwrap_or_else(|| render(&nodes, None, g.tw, g.th).to_image());
    if g.tw != g.w {
        notes.push(format!("Scaled from {}×{} to {}×{}.", g.w, g.h, g.tw, g.th));
    }
    Doc {
        format,
        w: g.tw,
        h: g.th,
        src_w: g.w,
        src_h: g.h,
        layers,
        merged,
        anim,
        notes,
        #[cfg(test)]
        own,
    }
}

// ---------------------------------------------------------------- OpenRaster

fn open_ora(z: &mut Zip) -> Result<Doc, String> {
    let xml = String::from_utf8(read_entry(z, "stack.xml")?).map_err(|e| e.to_string())?;
    let x = parse_xml(&xml).map_err(|e| format!("stack.xml: {e}"))?;
    let image = x.root_element();
    let g = Grid::new(attr_i(&image, "w").max(1) as u32, attr_i(&image, "h").max(1) as u32);
    let mut notes = Vec::new();
    let root = child(&image, "stack").ok_or("stack.xml has no stack")?;
    let nodes = ora_nodes(z, &root, 0, 0, &g, &mut notes);
    let merged = read_entry(z, "mergedimage.png").ok().and_then(|b| decode_png_scaled(&b));
    Ok(finish_doc(Format::Ora, &g, nodes, merged, None, notes))
}

fn ora_nodes(z: &mut Zip, stack: &roxmltree::Node, ox: i32, oy: i32, g: &Grid, notes: &mut Vec<String>) -> Vec<Node> {
    let mut out = Vec::new();
    for c in stack.children().filter(|c| c.is_element()) {
        let name = attr(&c, "name").to_string();
        let visible = attr(&c, "visibility") != "hidden";
        let opacity = attr(&c, "opacity").parse::<f32>().unwrap_or(1.0).clamp(0.0, 1.0);
        let (x, y) = (ox + attr_i(&c, "x"), oy + attr_i(&c, "y"));
        let blend = blend_of(&name, attr(&c, "composite-op"), notes);
        match c.tag_name().name() {
            "stack" => out.push(Node { name, visible, opacity, blend, kind: Kind::Group, img: None, frames: vec![], children: ora_nodes(z, &c, x, y, g, notes), note: None }),
            "layer" => {
                let src = attr(&c, "src");
                let img = if src.to_ascii_lowercase().ends_with(".png") {
                    read_entry(z, src).ok().and_then(|b| image::load_from_memory_with_format(&b, image::ImageFormat::Png).ok()).map(|i| i.to_rgba8())
                } else {
                    None
                };
                let (kind, note, img) = match img {
                    Some(i) => {
                        let mut acc = Accum::new(g);
                        acc.add_rgba(&i, x, y);
                        (Kind::Paint, None, Canvas::from_premul(g.tw, g.th, acc.finish([0.0; 4])).to_placed())
                    }
                    None => (Kind::Skip, Some(format!("can't read {src}")), None),
                };
                out.push(Node { name, visible, opacity, blend, kind, img, frames: vec![], children: vec![], note });
            }
            other => out.push(Node { name, visible, opacity, blend, kind: Kind::Skip, img: None, frames: vec![], children: vec![], note: Some(format!("{other} isn't supported")) }),
        }
    }
    out
}

fn blend_of(name: &str, op: &str, notes: &mut Vec<String>) -> Blend {
    Blend::from_name(op).unwrap_or_else(|| {
        let op = op.trim_start_matches("svg:");
        let n = format!("“{name}” uses the {op} blend mode; it is combined as Normal.");
        if !notes.contains(&n) {
            notes.push(n);
        }
        Blend::Normal
    })
}

// ---------------------------------------------------------------- Krita

/// How a Krita color space stores a pixel.
#[derive(Clone, Copy)]
enum Cs {
    /// B G R A, 8 bit
    Bgra8,
    /// B G R A, 16 bit
    Bgra16,
    /// R G B A, half float; true when linear
    RgbaF16(bool),
    /// R G B A, float; true when linear
    RgbaF32(bool),
    /// gray, alpha 8 bit
    Gray8,
    /// gray, alpha 16 bit
    Gray16,
    /// selection (mask): one byte
    Sel,
}

impl Cs {
    fn from_name(n: &str, linear: bool) -> Option<Cs> {
        Some(match n {
            "RGBA" | "" => Cs::Bgra8,
            "RGBA16" => Cs::Bgra16,
            "RGBAF16" => Cs::RgbaF16(linear),
            "RGBAF32" => Cs::RgbaF32(linear),
            "GRAYA" => Cs::Gray8,
            "GRAYAU16" | "GRAYA16" => Cs::Gray16,
            _ => return None,
        })
    }

    fn size(self) -> usize {
        match self {
            Cs::Bgra8 => 4,
            Cs::Bgra16 | Cs::RgbaF16(_) => 8,
            Cs::RgbaF32(_) => 16,
            Cs::Gray8 => 2,
            Cs::Gray16 => 4,
            Cs::Sel => 1,
        }
    }

    /// Straight RGBA 0..1 (sRGB-encoded) from one pixel.
    #[inline]
    fn px(self, b: &[u8]) -> [f32; 4] {
        let u16 = |i: usize| u16::from_le_bytes([b[i], b[i + 1]]) as f32 / 65535.0;
        match self {
            Cs::Bgra8 => [b[2] as f32 / 255.0, b[1] as f32 / 255.0, b[0] as f32 / 255.0, b[3] as f32 / 255.0],
            Cs::Bgra16 => [u16(4), u16(2), u16(0), u16(6)],
            Cs::RgbaF16(lin) => {
                let h = |i: usize| half(u16::from_le_bytes([b[i], b[i + 1]]));
                let e = |v: f32| if lin { srgb(v) } else { v.clamp(0.0, 1.0) };
                [e(h(0)), e(h(2)), e(h(4)), h(6).clamp(0.0, 1.0)]
            }
            Cs::RgbaF32(lin) => {
                let f = |i: usize| f32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
                let e = |v: f32| if lin { srgb(v) } else { v.clamp(0.0, 1.0) };
                [e(f(0)), e(f(4)), e(f(8)), f(12).clamp(0.0, 1.0)]
            }
            Cs::Gray8 => {
                let v = b[0] as f32 / 255.0;
                [v, v, v, b[1] as f32 / 255.0]
            }
            Cs::Gray16 => {
                let v = u16(0);
                [v, v, v, u16(2)]
            }
            Cs::Sel => [1.0, 1.0, 1.0, b[0] as f32 / 255.0],
        }
    }
}

fn half(h: u16) -> f32 {
    let s = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let e = ((h >> 10) & 0x1f) as i32;
    let m = (h & 0x3ff) as f32;
    s * match e {
        0 => m * 2f32.powi(-24),
        31 => f32::INFINITY,
        _ => (1.0 + m / 1024.0) * 2f32.powi(e - 15),
    }
}

fn srgb(l: f32) -> f32 {
    let l = l.clamp(0.0, 1.0);
    if l <= 0.003_130_8 { l * 12.92 } else { 1.055 * l.powf(1.0 / 2.4) - 0.055 }
}

/// Krita's LZF variant (`lzff_decompress`). Returns false on bad data.
fn lzff(input: &[u8], out: &mut Vec<u8>, max: usize) -> bool {
    out.clear();
    let mut ip = 0usize;
    let limit = input.len().saturating_sub(1);
    while ip < limit {
        let c = input[ip] as usize;
        ip += 1;
        if c < 32 {
            let n = c + 1;
            if out.len() + n > max || ip + n > input.len() {
                return false;
            }
            out.extend_from_slice(&input[ip..ip + n]);
            ip += n;
        } else {
            let mut len = (c >> 5) - 1;
            let ofs = (c & 31) << 8;
            if len == 6 {
                let Some(&b) = input.get(ip) else { return false };
                len += b as usize;
                ip += 1;
            }
            let Some(&b) = input.get(ip) else { return false };
            ip += 1;
            let back = ofs + b as usize + 1;
            if back > out.len() || out.len() + len + 3 > max {
                return false;
            }
            let mut r = out.len() - back;
            for _ in 0..len + 3 {
                let v = out[r];
                out.push(v);
                r += 1;
            }
        }
    }
    true
}

/// Read a Krita paint device (`layers/layerN`, version 2): a text header,
/// then tiles of `x,y,LZF,size` followed by a flag byte (1 compressed, 0 raw)
/// and the data. Compressed tiles keep each byte of the pixel in its own plane.
/// Tile coordinates are relative to the device offset `(ox, oy)`.
fn read_device(data: &[u8], cs: Cs, ox: i32, oy: i32, acc: &mut Accum) -> Result<(), String> {
    let mut pos = 0usize;
    let line = |pos: &mut usize| -> Option<&str> {
        let rest = data.get(*pos..)?;
        let end = rest.iter().position(|&c| c == b'\n')?;
        *pos += end + 1;
        std::str::from_utf8(&rest[..end]).ok()
    };
    let (mut tw, mut th, mut ps, mut n, mut ver) = (64usize, 64usize, cs.size(), 0usize, 0);
    while let Some(l) = line(&mut pos) {
        let (k, v) = l.split_once(' ').unwrap_or((l, ""));
        let v: usize = v.trim().parse().unwrap_or(0);
        match k {
            "VERSION" => ver = v,
            "TILEWIDTH" => tw = v,
            "TILEHEIGHT" => th = v,
            "PIXELSIZE" => ps = v,
            "DATA" => {
                n = v;
                break;
            }
            _ => return Err(format!("unexpected “{l}” in layer data")),
        }
    }
    if ver != 2 {
        return Err(format!("layer data version {ver} isn't supported"));
    }
    if ps != cs.size() || tw == 0 || th == 0 || tw > 1024 || th > 1024 {
        return Err("unexpected tile layout".into());
    }
    let tile_bytes = tw * th * ps;
    let mut lin = Vec::with_capacity(tile_bytes);
    let mut px = vec![0u8; ps];
    for _ in 0..n {
        let h = line(&mut pos).ok_or("layer data ends early")?;
        let f: Vec<&str> = h.trim().split(',').collect();
        if f.len() != 4 {
            return Err(format!("bad tile header “{h}”"));
        }
        let (x, y): (i32, i32) = (f[0].parse().unwrap_or(0), f[1].parse().unwrap_or(0));
        let size: usize = f[3].parse().map_err(|_| "bad tile size")?;
        let body = data.get(pos..pos + size).ok_or("layer data ends early")?;
        pos += size;
        let (flag, rest) = body.split_first().ok_or("empty tile")?;
        let planar = match flag {
            1 => {
                if !lzff(rest, &mut lin, tile_bytes) || lin.len() != tile_bytes {
                    return Err("damaged tile".into());
                }
                true
            }
            0 if rest.len() >= tile_bytes => false,
            _ => return Err("damaged tile".into()),
        };
        let stride = tw * th;
        for ty in 0..th {
            for tx in 0..tw {
                let i = ty * tw + tx;
                if planar {
                    for (c, b) in px.iter_mut().enumerate() {
                        *b = lin[c * stride + i];
                    }
                } else {
                    px.copy_from_slice(&rest[i * ps..(i + 1) * ps]);
                }
                acc.add(ox + x + tx as i32, oy + y + ty as i32, cs.px(&px));
            }
        }
    }
    Ok(())
}

struct KraCtx<'z, 'a> {
    z: &'z mut Zip<'a>,
    g: &'z Grid,
    notes: Vec<String>,
    linear_float: bool,
    /// The animation's current time when the file was saved.
    now: i32,
}

impl KraCtx<'_, '_> {
    /// Read a paint device file into a scaled canvas (premultiplied).
    fn device(&mut self, file: &str, cs: Cs, ox: i32, oy: i32) -> Result<Vec<[f32; 4]>, String> {
        let data = read_suffix(self.z, &format!("layers/{file}")).ok_or_else(|| format!("{file} is missing"))?;
        let default = read_suffix(self.z, &format!("layers/{file}.defaultpixel")).filter(|d| d.len() == cs.size()).map(|d| cs.px(&d)).unwrap_or([0.0; 4]);
        let mut acc = Accum::new(self.g);
        read_device(&data, cs, ox, oy, &mut acc)?;
        Ok(acc.finish(default))
    }

    fn nodes(&mut self, layers: &roxmltree::Node) -> Vec<Node> {
        let mut out = Vec::new();
        // The reference images layer holds guides, not artwork.
        for l in layers.children().filter(|c| c.has_tag_name("layer") && attr(c, "nodetype") != "referenceimages") {
            out.push(self.node(&l));
        }
        out
    }

    fn node(&mut self, l: &roxmltree::Node) -> Node {
        let name = attr(l, "name").to_string();
        let visible = attr(l, "visible") != "0";
        let opacity = (attr_i(l, "opacity") as f32 / 255.0).clamp(0.0, 1.0);
        let nt = attr(l, "nodetype");
        let blend = if nt == "paintlayer" || nt == "grouplayer" { blend_of(&name, attr(l, "compositeop"), &mut self.notes) } else { Blend::Normal };
        let mut n = Node { name: name.clone(), visible, opacity, blend, kind: Kind::Skip, img: None, frames: vec![], children: vec![], note: None };
        match nt {
            "grouplayer" => {
                n.kind = Kind::Group;
                if let Some(ls) = child(l, "layers") {
                    n.children = self.nodes(&ls);
                }
            }
            "paintlayer" => match self.paint(l) {
                Ok((img, frames)) => {
                    n.kind = Kind::Paint;
                    n.img = img;
                    n.frames = frames;
                }
                Err(e) => n.note = Some(e),
            },
            "shapelayer" => n.note = Some("vector layer: convert it to a paint layer in Krita to use it".into()),
            "filelayer" => n.note = Some("file layer isn't supported".into()),
            "adjustmentlayer" => n.note = Some("filter layer isn't supported".into()),
            "generatorlayer" => n.note = Some("fill layer isn't supported".into()),
            "clonelayer" => n.note = Some("clone layer isn't supported".into()),
            other => n.note = Some(format!("{other} isn't supported")),
        }
        if !matches!(n.kind, Kind::Paint | Kind::Group) && visible {
            let msg = format!("“{name}” was left out ({}).", n.note.as_deref().unwrap_or("not supported"));
            self.notes.push(msg);
        }
        n
    }

    #[allow(clippy::type_complexity)]
    fn paint(&mut self, l: &roxmltree::Node) -> Result<(Option<Placed>, Vec<(i32, Option<Placed>)>), String> {
        let csn = attr(l, "colorspacename");
        let cs = Cs::from_name(csn, self.linear_float).ok_or_else(|| format!("color space {csn} isn't supported"))?;
        let file = attr(l, "filename");
        let (x, y) = (attr_i(l, "x"), attr_i(l, "y"));
        // Transparency masks multiply the layer's alpha.
        let mut masks: Vec<Vec<[f32; 4]>> = Vec::new();
        if let Some(ms) = child(l, "masks") {
            for m in ms.children().filter(|c| c.has_tag_name("mask")) {
                if attr(&m, "nodetype") != "transparencymask" || attr(&m, "visible") == "0" {
                    continue;
                }
                let f = format!("{}.pixelselection", attr(&m, "filename"));
                match self.device(&f, Cs::Sel, attr_i(&m, "x"), attr_i(&m, "y")) {
                    Ok(px) => masks.push(px),
                    Err(e) => self.notes.push(format!("A mask on “{}” was left out ({e}).", attr(l, "name"))),
                }
            }
        }
        let place = |mut px: Vec<[f32; 4]>, g: &Grid| -> Option<Placed> {
            for m in &masks {
                for (p, s) in px.iter_mut().zip(m) {
                    let a = s[3];
                    for c in p.iter_mut() {
                        *c *= a;
                    }
                }
            }
            Canvas::from_premul(g.tw, g.th, px).to_placed()
        };
        let kf = attr(l, "keyframes");
        if kf.is_empty() {
            let px = self.device(file, cs, x, y)?;
            return Ok((place(px, self.g), vec![]));
        }
        let xml = read_suffix(self.z, &format!("layers/{kf}")).ok_or_else(|| format!("{kf} is missing"))?;
        let xml = String::from_utf8_lossy(&xml).into_owned();
        let d = parse_xml(&xml).map_err(|e| e.to_string())?;
        let mut frames = Vec::new();
        let content = d.descendants().find(|c| c.has_tag_name("channel") && attr(c, "name") == "content");
        for k in content.iter().flat_map(|c| c.children()).filter(|c| c.has_tag_name("keyframe")) {
            let t = attr_i(&k, "time");
            let (fx, fy) = child(&k, "offset").map(|o| (attr_i(&o, "x"), attr_i(&o, "y"))).unwrap_or((x, y));
            let px = self.device(attr(&k, "frame"), cs, fx, fy)?;
            frames.push((t, place(px, self.g)));
        }
        frames.sort_by_key(|f| f.0);
        // The still picture is the frame Krita was showing when it saved.
        let img = frames.iter().rev().find(|f| f.0 <= self.now).or(frames.first()).and_then(|f| f.1.clone());
        Ok((img, frames))
    }
}

fn open_kra(z: &mut Zip) -> Result<Doc, String> {
    let xml = String::from_utf8_lossy(&read_entry(z, "maindoc.xml")?).into_owned();
    let d = parse_xml(&xml).map_err(|e| format!("maindoc.xml: {e}"))?;
    let image = d.descendants().find(|n| n.has_tag_name("IMAGE")).ok_or("maindoc.xml has no image")?;
    let g = Grid::new(attr_i(&image, "width").max(1) as u32, attr_i(&image, "height").max(1) as u32);
    let profile = attr(&image, "profile").to_ascii_lowercase();
    let now = child(&image, "animation").and_then(|a| child(&a, "currentTime")).map(|c| attr_i(&c, "value")).unwrap_or(0);
    let linear_float = profile.is_empty() || profile.contains("g10") || profile.contains("linear") || profile.contains("scrgb");
    let mut cx = KraCtx { z, g: &g, notes: Vec::new(), linear_float, now };
    let nodes = child(&image, "layers").map(|ls| cx.nodes(&ls)).unwrap_or_default();
    let mut notes = std::mem::take(&mut cx.notes);
    let merged = read_entry(z, "mergedimage.png").ok().and_then(|b| decode_png_scaled(&b));

    // Animation: frames change only at keyframes.
    let mut anim = None;
    if let Some(a) = child(&image, "animation") {
        let fps = child(&a, "framerate").map(|f| attr_i(&f, "value")).filter(|&v| v > 0).unwrap_or(24);
        let (from, to) = child(&a, "range").map(|r| (attr_i(&r, "from"), attr_i(&r, "to"))).unwrap_or((0, 0));
        let mut times = vec![from];
        collect_times(&nodes, from, to, &mut times);
        times.sort_unstable();
        times.dedup();
        if times.len() > 1 {
            if times.len() > MAX_FRAMES {
                notes.push(format!("Only the first {MAX_FRAMES} frames were used."));
                times.truncate(MAX_FRAMES);
            }
            let mut frames = Vec::new();
            let mut delays = Vec::new();
            for (i, &t) in times.iter().enumerate() {
                let next = times.get(i + 1).copied().unwrap_or(to + 1);
                frames.push(render(&nodes, Some(t), g.tw, g.th).to_image());
                delays.push((((next - t).max(1) as f64) * 1000.0 / fps as f64).round() as u32);
            }
            anim = Some(Anim { frames, delays });
        }
    }
    Ok(finish_doc(Format::Kra, &g, nodes, merged, anim, notes))
}

fn collect_times(nodes: &[Node], from: i32, to: i32, out: &mut Vec<i32>) {
    for n in nodes {
        if !n.visible {
            continue;
        }
        out.extend(n.frames.iter().map(|f| f.0).filter(|&t| t > from && t <= to));
        collect_times(&n.children, from, to, out);
    }
}

// ---------------------------------------------------------------- matching

/// Guess which character picture slot a layer is for, from its name.
pub fn guess_slot(name: &str, slots: &[(&'static str, &'static str)]) -> Option<&'static str> {
    let norm = |s: &str| -> String { s.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect() };
    let n = norm(name);
    if n.is_empty() {
        return None;
    }
    for (slot, label) in slots {
        if n == norm(slot) || n == norm(label) {
            return Some(slot);
        }
    }
    const ALIASES: &[(&str, &[&str])] = &[
        ("head1", &["head", "face", "headnormal", "headidle", "headopen"]),
        ("head2", &["pressed", "press", "headpress", "headclick", "click", "headpressed"]),
        ("head3", &["blink", "headblink", "eyesclosed", "closed"]),
        ("head4", &["petted", "pat", "pats", "headpat", "headpetted", "happy", "headhappy"]),
        ("head5", &["lifted", "held", "headlifted", "headheld", "pickup", "headpickup"]),
        ("body", &["body1", "bodynormal", "torso"]),
        ("body2", &["bodylifted", "bodyheld", "bodypickup"]),
        ("back1", &["back", "backhair", "hairback"]),
        ("back2", &["backpressed", "backhairpressed"]),
        ("side1", &["side", "sidehair", "hairside"]),
        ("side2", &["sidepressed", "sidehairpressed"]),
        ("partTop", &["doll", "headtopdoll", "topdoll"]),
        ("partTopBlink", &["dollblink"]),
    ];
    for (slot, names) in ALIASES {
        if names.contains(&n.as_str()) {
            return slots.iter().find(|s| s.0 == *slot).map(|s| s.0);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// Krita's compressor, used only to make test data.
    fn lzff_literal(data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        for c in data.chunks(32) {
            out.push((c.len() - 1) as u8);
            out.extend_from_slice(c);
        }
        out
    }

    fn device(tiles: &[(i32, i32, [u8; 4])]) -> Vec<u8> {
        let mut d = format!("VERSION 2\nTILEWIDTH 64\nTILEHEIGHT 64\nPIXELSIZE 4\nDATA {}\n", tiles.len()).into_bytes();
        for (x, y, bgra) in tiles {
            let mut planar = Vec::new();
            for &b in bgra {
                planar.extend(std::iter::repeat_n(b, 64 * 64));
            }
            let c = lzff_literal(&planar);
            d.extend(format!("{x},{y},LZF,{}\n", c.len() + 1).bytes());
            d.push(1);
            d.extend(c);
        }
        d
    }

    fn kra(maindoc: &str, files: &[(&str, Vec<u8>)]) -> Vec<u8> {
        let mut buf = Vec::new();
        {
            let mut z = zip::ZipWriter::new(Cursor::new(&mut buf));
            let st = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
            z.start_file("mimetype", st).unwrap();
            z.write_all(b"application/x-krita").unwrap();
            z.start_file("maindoc.xml", st).unwrap();
            z.write_all(maindoc.as_bytes()).unwrap();
            for (n, b) in files {
                z.start_file(*n, st).unwrap();
                z.write_all(b).unwrap();
            }
            z.finish().unwrap();
        }
        buf
    }

    #[test]
    fn lzff_back_reference() {
        // "abc" then copy 6 bytes from 3 back: ctrl = (len-2... ) len field 4 -> 4-1+3 = 6
        let input = [2, b'a', b'b', b'c', (4 << 5), 2];
        let mut out = Vec::new();
        assert!(lzff(&input, &mut out, 100));
        assert_eq!(&out, b"abcabcabc");
    }

    #[test]
    fn reads_kra_layers_groups_and_animation() {
        let doc = r#"<DOC><IMAGE width="128" height="64" colorspacename="RGBA" name="t"><layers>
            <layer nodetype="grouplayer" name="faces" visible="1" opacity="255" compositeop="normal" filename="layer1"><layers>
              <layer nodetype="paintlayer" name="Blink" visible="0" opacity="255" compositeop="normal" colorspacename="RGBA" filename="layer2" x="64" y="0"/>
            </layers></layer>
            <layer nodetype="paintlayer" name="body" visible="1" opacity="128" compositeop="normal" colorspacename="RGBA" filename="layer3" x="0" y="0" keyframes="layer3.keyframes.xml"/>
            <layer nodetype="shapelayer" name="lines" visible="1" opacity="255" filename="layer4"/>
          </layers><animation><framerate type="value" value="10"/><range type="timerange" from="0" to="9"/></animation></IMAGE></DOC>"#;
        let kf = r#"<keyframes><channel name="content">
            <keyframe frame="layer3" time="0"><offset type="point" x="0" y="0"/></keyframe>
            <keyframe frame="layer3.f4" time="4"><offset type="point" x="64" y="0"/></keyframe>
          </channel></keyframes>"#;
        let red = [0, 0, 255, 255];
        let blue = [255, 0, 0, 255];
        let b = kra(
            doc,
            &[
                ("t/layers/layer2", device(&[(0, 0, blue)])),
                ("t/layers/layer3", device(&[(0, 0, red)])),
                ("t/layers/layer3.f4", device(&[(0, 0, red)])),
                ("t/layers/layer3.keyframes.xml", kf.as_bytes().to_vec()),
            ],
        );
        assert_eq!(sniff(&b), Some(Format::Kra));
        let d = open(&b).unwrap();
        assert_eq!((d.w, d.h), (128, 64));
        let names: Vec<_> = d.layers.iter().map(|l| (l.path.as_str(), l.name.as_str())).collect();
        assert_eq!(names, vec![("", "faces"), ("faces", "Blink"), ("", "body"), ("", "lines")]);
        // hidden layer still importable, placed at its offset
        let blink = d.layers[1].img.as_ref().unwrap();
        assert_eq!((blink.x, blink.y, blink.img.width()), (64, 0, 64));
        assert_eq!(blink.img.get_pixel(0, 0).0, [0, 0, 255, 255]);
        // opacity applied
        assert_eq!(d.layers[2].img.as_ref().unwrap().img.get_pixel(0, 0).0[3], 128);
        assert!(d.layers[3].note.as_deref().unwrap().contains("vector"));
        // animation: two frames, 0.4 s and 0.6 s, the red square moves right
        let a = d.anim.as_ref().unwrap();
        assert_eq!(a.delays, vec![400, 600]);
        assert_eq!(a.frames[0].get_pixel(0, 0).0[3], 128);
        assert_eq!(a.frames[1].get_pixel(0, 0).0[3], 0);
        assert_eq!(a.frames[1].get_pixel(70, 0).0[3], 128);
        assert_eq!(guess_slot("Blink", &[("head3", "Head · blink")]), Some("head3"));
        assert_eq!(guess_slot("Head · blink", &[("head3", "Head · blink")]), Some("head3"));
    }

    #[test]
    fn scales_big_canvases() {
        let doc = r#"<DOC><IMAGE width="3200" height="1600" colorspacename="RGBA" name="t"><layers>
            <layer nodetype="paintlayer" name="a" visible="1" opacity="255" compositeop="normal" colorspacename="RGBA" filename="layer1" x="0" y="0"/>
          </layers></IMAGE></DOC>"#;
        let b = kra(doc, &[("t/layers/layer1", device(&[(0, 0, [0, 255, 0, 255])]))]);
        let d = open(&b).unwrap();
        assert_eq!((d.w, d.h), (1600, 800));
        let p = d.layers[0].img.as_ref().unwrap();
        assert_eq!((p.x, p.y, p.img.width(), p.img.height()), (0, 0, 32, 32));
        assert_eq!(p.img.get_pixel(5, 5).0, [0, 255, 0, 255]);
    }

    /// Compare against real files: `LAYERED_FILES=a.kra:b.ora LAYERED_OUT=dir
    /// cargo test -p clickling real_files -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_files() {
        let out = std::env::var("LAYERED_OUT").ok();
        for f in std::env::var("LAYERED_FILES").unwrap_or_default().split(':').filter(|f| !f.is_empty()) {
            let b = std::fs::read(f).unwrap();
            let t = std::time::Instant::now();
            let d = match open(&b) {
                Ok(d) => d,
                Err(e) => {
                    println!("{f}: ERROR {e}");
                    continue;
                }
            };
            let mine = d.own.clone();
            let (mut diff, mut n) = (0u64, 0u64);
            for (a, b) in mine.pixels().zip(d.merged.pixels()) {
                for c in 0..4 {
                    diff += (a[c] as i32 - b[c] as i32).unsigned_abs() as u64;
                }
                n += 4;
            }
            println!("{f}: {}x{} (from {}x{}) {} layers, anim {:?}, {:.2}s, mean diff vs merged {:.2}", d.w, d.h, d.src_w, d.src_h, d.layers.len(), d.anim.as_ref().map(|a| (a.frames.len(), a.delays.clone())), t.elapsed().as_secs_f32(), diff as f64 / n.max(1) as f64);
            for l in &d.layers {
                println!("   [{}] {}{} {}", if l.visible { "v" } else { " " }, if l.path.is_empty() { String::new() } else { format!("{} / ", l.path) }, l.name, l.note.clone().unwrap_or_else(|| l.img.as_ref().map(|p| format!("{}x{} at {},{}", p.img.width(), p.img.height(), p.x, p.y)).unwrap_or_default()));
            }
            for n in &d.notes {
                println!("   note: {n}");
            }
            if let Some(o) = &out {
                let base = std::path::Path::new(f).file_stem().unwrap().to_string_lossy().to_string();
                mine.save(format!("{o}/{base}_mine.png")).unwrap();
                d.merged.save(format!("{o}/{base}_merged.png")).unwrap();
                if let Some(a) = &d.anim {
                    for (i, fr) in a.frames.iter().enumerate() {
                        fr.save(format!("{o}/{base}_f{i}.png")).unwrap();
                    }
                }
            }
        }
    }
}
