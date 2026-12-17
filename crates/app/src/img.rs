// SPDX-License-Identifier: GPL-3.0-or-later
//! CPU image work: decoding (incl. animated GIF/APNG), premultiplied
//! resampling, blur/dilate for shadows and outlines, and the alpha analyses
//! the pet uses for layout and hit-testing.

use crate::gfx::Pixels;
use image::{AnimationDecoder, RgbaImage};
use std::io::Cursor;

/// Straight-alpha RGBA frames plus per-frame delays (ms). One frame = static.
#[derive(Clone)]
pub struct Decoded {
    pub frames: Vec<RgbaImage>,
    pub delays: Vec<u32>,
}

impl Decoded {
    pub fn w(&self) -> u32 {
        self.frames[0].width()
    }
    pub fn h(&self) -> u32 {
        self.frames[0].height()
    }
    pub fn first(&self) -> &RgbaImage {
        &self.frames[0]
    }
    pub fn animated(&self) -> bool {
        self.frames.len() > 1
    }
    pub fn total_ms(&self) -> u32 {
        total_ms(&self.delays)
    }
}

/// Length of an animation with these frame delays (ms).
pub fn total_ms(delays: &[u32]) -> u32 {
    delays.iter().sum::<u32>().max(1)
}

/// Frame index to show `ms` after an animation with these frame delays
/// started (loops forever).
pub fn frame_at(delays: &[u32], ms: f64) -> usize {
    if delays.len() < 2 {
        return 0;
    }
    let mut t = (ms.max(0.0) as u64 % total_ms(delays) as u64) as u32;
    for (i, d) in delays.iter().enumerate() {
        if t < *d {
            return i;
        }
        t -= d;
    }
    0
}

fn delay_ms(d: image::Delay) -> u32 {
    let (n, dd) = d.numer_denom_ms();
    let ms = if dd == 0 { 100 } else { n / dd };
    // Browsers treat tiny GIF delays as 100 ms.
    if ms <= 10 { 100 } else { ms }
}

pub fn decode(bytes: &[u8]) -> Option<Decoded> {
    let fmt = image::guess_format(bytes).ok()?;
    match fmt {
        image::ImageFormat::Gif => {
            let dec = image::codecs::gif::GifDecoder::new(Cursor::new(bytes)).ok()?;
            let frames: Vec<image::Frame> = dec.into_frames().collect_frames().ok()?;
            if frames.is_empty() {
                return None;
            }
            let delays = frames.iter().map(|f| delay_ms(f.delay())).collect();
            Some(Decoded { frames: frames.into_iter().map(|f| f.into_buffer()).collect(), delays })
        }
        image::ImageFormat::Png => {
            let dec = image::codecs::png::PngDecoder::new(Cursor::new(bytes)).ok()?;
            if dec.is_apng().unwrap_or(false) {
                if let Ok(frames) = dec.apng().and_then(|a| a.into_frames().collect_frames()) {
                    if !frames.is_empty() {
                        let delays = frames.iter().map(|f| delay_ms(f.delay())).collect();
                        return Some(Decoded { frames: frames.into_iter().map(|f| f.into_buffer()).collect(), delays });
                    }
                }
                let dec = image::codecs::png::PngDecoder::new(Cursor::new(bytes)).ok()?;
                return image::DynamicImage::from_decoder(dec).ok().map(|i| Decoded { frames: vec![i.to_rgba8()], delays: vec![100] });
            }
            image::DynamicImage::from_decoder(dec).ok().map(|i| Decoded { frames: vec![i.to_rgba8()], delays: vec![100] })
        }
        image::ImageFormat::WebP => {
            let dec = image::codecs::webp::WebPDecoder::new(Cursor::new(bytes)).ok()?;
            if dec.has_animation() {
                let frames: Vec<image::Frame> = dec.into_frames().collect_frames().ok()?;
                if !frames.is_empty() {
                    let delays = frames.iter().map(|f| delay_ms(f.delay())).collect();
                    return Some(Decoded { frames: frames.into_iter().map(|f| f.into_buffer()).collect(), delays });
                }
                return None;
            }
            image::DynamicImage::from_decoder(dec).ok().map(|i| Decoded { frames: vec![i.to_rgba8()], delays: vec![100] })
        }
        _ => image::load_from_memory(bytes).ok().map(|i| Decoded { frames: vec![i.to_rgba8()], delays: vec![100] }),
    }
}

/// Premultiply in place.
pub fn premultiply(img: &mut RgbaImage) {
    for p in img.pixels_mut() {
        let a = p[3] as u32;
        if a < 255 {
            p[0] = ((p[0] as u32 * a + 127) / 255) as u8;
            p[1] = ((p[1] as u32 * a + 127) / 255) as u8;
            p[2] = ((p[2] as u32 * a + 127) / 255) as u8;
        }
    }
}

pub fn unpremultiply(img: &mut RgbaImage) {
    for p in img.pixels_mut() {
        let a = p[3] as u32;
        if a > 0 && a < 255 {
            p[0] = ((p[0] as u32 * 255 + a / 2) / a).min(255) as u8;
            p[1] = ((p[1] as u32 * 255 + a / 2) / a).min(255) as u8;
            p[2] = ((p[2] as u32 * 255 + a / 2) / a).min(255) as u8;
        }
    }
}

/// Downscale (never upscale) so the longest side is at most `max_side`,
/// resampling premultiplied to avoid dark fringes. Returns premultiplied.
pub fn fit_premul(src: &RgbaImage, max_side: u32) -> RgbaImage {
    let mut p = src.clone();
    premultiply(&mut p);
    let (w, h) = (p.width(), p.height());
    let m = w.max(h);
    if m <= max_side || max_side == 0 {
        return p;
    }
    let s = max_side as f64 / m as f64;
    let nw = ((w as f64 * s).round() as u32).max(1);
    let nh = ((h as f64 * s).round() as u32).max(1);
    image::imageops::resize(&p, nw, nh, image::imageops::FilterType::CatmullRom)
}

/// Add a transparent border of `pad` pixels.
pub fn pad(img: &RgbaImage, pad: u32) -> RgbaImage {
    let mut out = RgbaImage::new(img.width() + 2 * pad, img.height() + 2 * pad);
    image::imageops::replace(&mut out, img, pad as i64, pad as i64);
    out
}

pub fn to_pixels(img: RgbaImage) -> Pixels {
    Pixels { w: img.width(), h: img.height(), data: img.into_raw() }
}

/// Alpha channel as f32 0..1.
pub fn alpha_of(img: &RgbaImage) -> Vec<f32> {
    img.pixels().map(|p| p[3] as f32 / 255.0).collect()
}

/// White premultiplied image from an alpha plane.
pub fn from_alpha(w: u32, h: u32, a: &[f32]) -> RgbaImage {
    let mut out = RgbaImage::new(w, h);
    for (p, v) in out.pixels_mut().zip(a) {
        let b = (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        *p = image::Rgba([b, b, b, b]);
    }
    out
}

fn box_blur_h(src: &[f32], dst: &mut [f32], w: usize, h: usize, r: usize) {
    let norm = 1.0 / (2 * r + 1) as f32;
    for y in 0..h {
        let row = &src[y * w..(y + 1) * w];
        let mut acc: f32 = 0.0;
        for x in 0..=r.min(w - 1) {
            acc += row[x];
        }
        for x in 0..w {
            dst[y * w + x] = acc * norm;
            let add = x + r + 1;
            if add < w {
                acc += row[add];
            }
            if x >= r {
                acc -= row[x - r];
            }
        }
    }
}

fn transpose(src: &[f32], w: usize, h: usize) -> Vec<f32> {
    let mut out = vec![0.0; w * h];
    for y in 0..h {
        for x in 0..w {
            out[x * h + y] = src[y * w + x];
        }
    }
    out
}

/// Gaussian blur approximation (three box passes) of a plane, `sigma` in px.
pub fn blur(a: &[f32], w: usize, h: usize, sigma: f32) -> Vec<f32> {
    if sigma < 0.3 || w == 0 || h == 0 {
        return a.to_vec();
    }
    // Box sizes for 3 passes (W. Jarosz / Ivan Kutskir).
    let n = 3.0f32;
    let wi = ((12.0 * sigma * sigma / n) + 1.0).sqrt().floor();
    let wl = if wi as i32 % 2 == 0 { wi - 1.0 } else { wi };
    let wu = wl + 2.0;
    let m = ((12.0 * sigma * sigma - n * wl * wl - 4.0 * n * wl - 3.0 * n) / (-4.0 * wl - 4.0)).round();
    let sizes: Vec<usize> = (0..3).map(|i| if (i as f32) < m { wl } else { wu }).map(|s| ((s - 1.0) / 2.0).max(0.0) as usize).collect();
    let mut cur = a.to_vec();
    let mut tmp = vec![0.0; w * h];
    for &r in &sizes {
        box_blur_h(&cur, &mut tmp, w, h, r);
        std::mem::swap(&mut cur, &mut tmp);
    }
    let mut t = transpose(&cur, w, h);
    let mut tmp = vec![0.0; w * h];
    for &r in &sizes {
        box_blur_h(&t, &mut tmp, h, w, r);
        std::mem::swap(&mut t, &mut tmp);
    }
    transpose(&t, h, w)
}

/// Morphological dilation with a disc of radius `r` (px), on a 0/1 plane.
pub fn dilate(a: &[f32], w: usize, h: usize, r: f32) -> Vec<f32> {
    if r <= 0.0 {
        return a.to_vec();
    }
    let ri = r.ceil() as i32;
    let mut offs = Vec::new();
    for dy in -ri..=ri {
        let dx = ((r * r - (dy * dy) as f32).max(0.0)).sqrt().floor() as i32;
        offs.push((dy, dx));
    }
    // Row-wise running max over [x-dx, x+dx] for each needed dx, then combine.
    let mut out = vec![0.0f32; w * h];
    let mut rowmax: std::collections::HashMap<i32, Vec<f32>> = Default::default();
    for &(_, dx) in &offs {
        rowmax.entry(dx).or_insert_with(|| {
            let mut m = vec![0.0f32; w * h];
            for y in 0..h {
                for x in 0..w {
                    let lo = x.saturating_sub(dx as usize);
                    let hi = (x + dx as usize).min(w - 1);
                    let mut v = 0.0f32;
                    for xx in lo..=hi {
                        v = v.max(a[y * w + xx]);
                        if v >= 1.0 {
                            break;
                        }
                    }
                    m[y * w + x] = v;
                }
            }
            m
        });
    }
    for y in 0..h as i32 {
        for x in 0..w {
            let mut v = 0.0f32;
            for &(dy, dx) in &offs {
                let yy = y + dy;
                if yy < 0 || yy >= h as i32 {
                    continue;
                }
                v = v.max(rowmax[&dx][yy as usize * w + x]);
                if v >= 1.0 {
                    break;
                }
            }
            out[y as usize * w + x] = v;
        }
    }
    out
}

/// fitBox for an image of w×h inside a unit square: bottom-aligned when wide,
/// horizontally centered when tall. Returns [x, y, w, h] fractions.
pub fn fit_box(w: u32, h: u32) -> [f32; 4] {
    let (w, h) = (w.max(1) as f32, h.max(1) as f32);
    if w >= h { [0.0, 1.0 - h / w, 1.0, h / w] } else { [(1.0 - w / h) / 2.0, 0.0, w / h, 1.0] }
}

/// Draw `img` fitted (contain, bottom-centered) into an `n`×`n` alpha grid.
pub fn alpha_grid(img: &RgbaImage, n: usize, flip: bool) -> Vec<u8> {
    let fb = fit_box(img.width(), img.height());
    let mut g = vec![0u8; n * n];
    let (iw, ih) = (img.width() as f32, img.height() as f32);
    for gy in 0..n {
        for gx in 0..n {
            let fx = (gx as f32 + 0.5) / n as f32;
            let fy = (gy as f32 + 0.5) / n as f32;
            let fx = if flip { 1.0 - fx } else { fx };
            let u = (fx - fb[0]) / fb[2];
            let v = (fy - fb[1]) / fb[3];
            if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) {
                continue;
            }
            let p = img.get_pixel((u * iw) as u32, (v * ih) as u32);
            g[gy * n + gx] = p[3];
        }
    }
    g
}

/// Head transform origin: bottom-most row with alpha > 8 (fit into 192),
/// as a fraction of the square. Default 0.68.
pub fn head_origin(head1: Option<&RgbaImage>) -> f32 {
    let Some(img) = head1 else { return 0.68 };
    let n = 192;
    let g = alpha_grid(img, n, false);
    for y in (0..n).rev() {
        if g[y * n..(y + 1) * n].iter().any(|&a| a > 8) {
            return (y as f32 + 1.0) / n as f32;
        }
    }
    0.68
}

/// Head-top doll anchor on head1 (fractions). Default (0.5, 0.2).
pub fn top_anchor(head1: Option<&RgbaImage>) -> [f32; 2] {
    let Some(img) = head1 else { return [0.5, 0.2] };
    let n = 160;
    let g = alpha_grid(img, n, false);
    let Some(r) = (0..n).find(|&y| g[y * n..(y + 1) * n].iter().any(|&a| a > 40)) else { return [0.5, 0.2] };
    let band = 3.max((0.02 * n as f32).round() as usize);
    let (mut sx, mut c) = (0.0, 0.0);
    for y in r..(r + band).min(n) {
        for x in 0..n {
            if g[y * n + x] > 40 {
                sx += x as f32;
                c += 1.0;
            }
        }
    }
    if c == 0.0 {
        return [0.5, 0.2];
    }
    [(sx / c + 0.5) / n as f32, (r as f32 + 0.5) / n as f32 + 0.015]
}

/// Visible bounds (alpha > 12) of the union of images in a 96 grid, as fractions [x,y,w,h].
pub fn visible_bounds(imgs: &[&RgbaImage], flip: bool) -> Option<[f32; 4]> {
    let n = 96;
    let (mut x0, mut y0, mut x1, mut y1) = (n, n, 0, 0);
    for img in imgs {
        let g = alpha_grid(img, n, flip);
        for y in 0..n {
            for x in 0..n {
                if g[y * n + x] > 12 {
                    x0 = x0.min(x);
                    y0 = y0.min(y);
                    x1 = x1.max(x + 1);
                    y1 = y1.max(y + 1);
                }
            }
        }
    }
    (x1 > x0 && y1 > y0).then(|| [x0 as f32 / n as f32, y0 as f32 / n as f32, (x1 - x0) as f32 / n as f32, (y1 - y0) as f32 / n as f32])
}

/// Bounding box (alpha > thr) in pixel coords: [x0, y0, x1, y1).
pub fn alpha_bbox(img: &RgbaImage, thr: u8) -> Option<[u32; 4]> {
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
    for (x, y, p) in img.enumerate_pixels() {
        if p[3] > thr {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x + 1);
            y1 = y1.max(y + 1);
        }
    }
    (x1 > x0).then_some([x0, y0, x1, y1])
}

/// Build a looping animated PNG from still frames (straight alpha) with a
/// delay (ms) per frame. Frames of different sizes are placed bottom-centered
/// on a canvas that fits them all. One frame gives a plain PNG.
pub fn encode_apng_timed(frames: &[RgbaImage], delays: &[u32]) -> Result<Vec<u8>, String> {
    if frames.is_empty() {
        return Err("no frames".into());
    }
    let w = frames.iter().map(|f| f.width()).max().unwrap_or(1);
    let h = frames.iter().map(|f| f.height()).max().unwrap_or(1);
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_compression(png::Compression::High);
        if frames.len() > 1 {
            enc.set_animated(frames.len() as u32, 0).map_err(|e| e.to_string())?;
        }
        let mut wr = enc.write_header().map_err(|e| e.to_string())?;
        for (i, f) in frames.iter().enumerate() {
            if frames.len() > 1 {
                let ms = delays.get(i).copied().unwrap_or(100).clamp(1, 65535) as u16;
                wr.set_frame_delay(ms, 1000).map_err(|e| e.to_string())?;
            }
            if f.dimensions() == (w, h) {
                wr.write_image_data(f.as_raw()).map_err(|e| e.to_string())?;
            } else {
                let mut canvas = RgbaImage::new(w, h);
                image::imageops::overlay(&mut canvas, f, ((w - f.width()) / 2) as i64, (h - f.height()) as i64);
                wr.write_image_data(canvas.as_raw()).map_err(|e| e.to_string())?;
            }
        }
        wr.finish().map_err(|e| e.to_string())?;
    }
    Ok(out)
}

/// Encode frames as (A)PNG, shrinking them until the file fits `limit` bytes.
pub fn encode_apng_fit(mut frames: Vec<RgbaImage>, delays: &[u32], limit: usize) -> Result<Vec<u8>, String> {
    loop {
        let bytes = encode_apng_timed(&frames, delays)?;
        let (w, h) = frames[0].dimensions();
        if bytes.len() <= limit || w.max(h) <= 32 {
            return Ok(bytes);
        }
        frames = frames
            .iter()
            .map(|f| image::imageops::resize(f, (f.width() * 3 / 4).max(1), (f.height() * 3 / 4).max(1), image::imageops::FilterType::Triangle))
            .collect();
    }
}

/// Sort file names the way people number frames (2 before 10).
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return std::cmp::Ordering::Equal,
            (None, _) => return std::cmp::Ordering::Less,
            (_, None) => return std::cmp::Ordering::Greater,
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                let mut n1 = String::new();
                while let Some(c) = x.peek().copied().filter(char::is_ascii_digit) {
                    n1.push(c);
                    x.next();
                }
                let mut n2 = String::new();
                while let Some(d) = y.peek().copied().filter(char::is_ascii_digit) {
                    n2.push(d);
                    y.next();
                }
                let (t1, t2) = (n1.trim_start_matches('0'), n2.trim_start_matches('0'));
                let o = t1.len().cmp(&t2.len()).then_with(|| t1.cmp(t2));
                if o != std::cmp::Ordering::Equal {
                    return o;
                }
            }
            (Some(c), Some(d)) => {
                let o = c.to_ascii_lowercase().cmp(&d.to_ascii_lowercase());
                if o != std::cmp::Ordering::Equal {
                    return o;
                }
                x.next();
                y.next();
            }
        }
    }
}

#[cfg(test)]
mod apng_tests {
    use super::*;

    #[test]
    fn apng_round_trip() {
        let frames: Vec<RgbaImage> = (0..4u8).map(|i| RgbaImage::from_pixel(8 + i as u32, 8, image::Rgba([i * 60, 0, 0, 255]))).collect();
        let b = encode_apng_timed(&frames, &[83; 4]).unwrap();
        let d = decode(&b).unwrap();
        assert_eq!(d.frames.len(), 4);
        assert_eq!(d.w(), 11);
        assert!(d.delays.iter().all(|&ms| (80..=90).contains(&ms)), "{:?}", d.delays);
    }

    #[test]
    fn natural_order() {
        let mut v = vec!["f10.png", "f2.png", "f1.png", "F3.png"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, vec!["f1.png", "f2.png", "F3.png", "f10.png"]);
    }
}
