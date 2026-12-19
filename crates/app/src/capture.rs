// SPDX-License-Identifier: GPL-3.0-or-later
//! Recording pet windows and turning the frames into a PNG or an animated GIF.
//!
//! Each pet screenshots its own window while a [`Recorder`] is active; frames
//! are cropped to their visible pixels right away so memory stays small. The
//! app then composes every pet's frames in desktop coordinates and encodes
//! them on a background thread.

use image::RgbaImage;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// GIFs above this are shrunk (same limit as the original app: 14.5 MiB).
pub const GIF_LIMIT: usize = 15_204_352;
/// Longest side of a GIF.
pub const GIF_MAX_SIDE: u32 = 1280;

/// One recorded frame: premultiplied pixels and where they sit on the desktop.
pub struct RecFrame {
    pub t: f64,
    pub img: RgbaImage,
    /// Top-left in desktop physical pixels.
    pub origin: [i32; 2],
}

/// Recording state held by a pet while it captures itself.
pub struct Recorder {
    pub start: f64,
    pub until: f64,
    pub interval: f64,
    pub max_frames: usize,
    /// Keep bubbles and particles in the shot (GIFs); still pictures hide them.
    pub show_extras: bool,
    /// Clear the countdown bubble when the first frame is taken.
    pub fresh: bool,
    pub next: f64,
    pub frames: Arc<Mutex<Vec<RecFrame>>>,
    pub pending: Arc<AtomicBool>,
}

impl Recorder {
    pub fn new(start: f64, len: f64, fps: f64, show_extras: bool) -> Self {
        let max_frames = ((len * fps).ceil() as usize).max(1);
        Recorder {
            start,
            until: start + len,
            interval: 1.0 / fps,
            max_frames,
            show_extras,
            fresh: true,
            next: start,
            frames: Arc::new(Mutex::new(Vec::new())),
            pending: Arc::new(AtomicBool::new(false)),
        }
    }

    /// A single still frame.
    pub fn still(start: f64) -> Self {
        Recorder::new(start, 0.0, 1.0, false)
    }

    pub fn count(&self) -> usize {
        self.frames.lock().unwrap().len()
    }

    /// Whether a new screenshot should be requested now.
    pub fn want(&self, now: f64) -> bool {
        now >= self.start
            && now >= self.next
            && (now <= self.until || self.count() == 0)
            && self.count() < self.max_frames
            && !self.pending.load(Ordering::Relaxed)
    }

    /// All frames are in.
    pub fn finished(&self, now: f64) -> bool {
        !self.pending.load(Ordering::Relaxed) && (self.count() >= self.max_frames || (now > self.until && self.count() > 0))
    }

    /// Store a screenshot of the window whose top-left is at `win` (physical px).
    pub fn push(frames: &Mutex<Vec<RecFrame>>, t: f64, shot: &egui::ColorImage, win: [i32; 2]) {
        let [w, h] = shot.resolution();
        let Some(img) = RgbaImage::from_raw(w as u32, h as u32, shot.as_raw().to_vec()) else { return };
        let (img, off) = match crate::img::alpha_bbox(&img, 0) {
            Some([x0, y0, x1, y1]) => (image::imageops::crop_imm(&img, x0, y0, x1 - x0 + 1, y1 - y0 + 1).to_image(), [x0 as i32, y0 as i32]),
            None => (RgbaImage::new(1, 1), [0, 0]),
        };
        frames.lock().unwrap().push(RecFrame { t, img, origin: [win[0] + off[0], win[1] + off[1]] });
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Background {
    Clear,
    Dark,
}

impl Background {
    pub fn parse(s: &str) -> Self {
        if s == "clear" { Background::Clear } else { Background::Dark }
    }
}

#[derive(Clone, Debug)]
pub struct GifOpts {
    pub bg: Background,
    pub square: bool,
    /// Also write every frame as a PNG next to the GIF.
    pub frames_too: bool,
}

/// Desktop-space bounds of every frame of every pet, padded.
fn bounds(tracks: &[Vec<RecFrame>], pad: i32) -> Option<[i32; 4]> {
    let mut r: Option<[i32; 4]> = None;
    for f in tracks.iter().flatten() {
        if f.img.width() <= 1 && f.img.height() <= 1 {
            continue;
        }
        let b = [f.origin[0], f.origin[1], f.origin[0] + f.img.width() as i32, f.origin[1] + f.img.height() as i32];
        r = Some(match r {
            None => b,
            Some(a) => [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])],
        });
    }
    r.map(|a| [a[0] - pad, a[1] - pad, a[2] + pad, a[3] + pad])
}

/// Premultiplied source-over of `src` onto `dst` at `at`.
fn blend(dst: &mut RgbaImage, src: &RgbaImage, at: [i32; 2]) {
    let (dw, dh) = (dst.width() as i32, dst.height() as i32);
    for y in 0..src.height() as i32 {
        let dy = at[1] + y;
        if dy < 0 || dy >= dh {
            continue;
        }
        for x in 0..src.width() as i32 {
            let dx = at[0] + x;
            if dx < 0 || dx >= dw {
                continue;
            }
            let s = src.get_pixel(x as u32, y as u32).0;
            if s[3] == 0 {
                continue;
            }
            let d = dst.get_pixel_mut(dx as u32, dy as u32);
            let k = 255 - s[3] as u32;
            for i in 0..4 {
                d.0[i] = (s[i] as u32 + (d.0[i] as u32 * k + 127) / 255).min(255) as u8;
            }
        }
    }
}

/// Compose the frame of each track nearest to (at or before) `t`.
fn compose_at(tracks: &[Vec<RecFrame>], t: f64, rect: [i32; 4], bg: Background) -> RgbaImage {
    let (w, h) = ((rect[2] - rect[0]) as u32, (rect[3] - rect[1]) as u32);
    let fill = match bg {
        Background::Dark => image::Rgba([27, 27, 27, 255]),
        Background::Clear => image::Rgba([0, 0, 0, 0]),
    };
    let mut out = RgbaImage::from_pixel(w, h, fill);
    for track in tracks {
        let f = track.iter().rev().find(|f| f.t <= t + 1e-6).or_else(|| track.first());
        if let Some(f) = f {
            blend(&mut out, &f.img, [f.origin[0] - rect[0], f.origin[1] - rect[1]]);
        }
    }
    out
}

/// One still picture of all tracks (their first frames), straight alpha.
pub fn compose_png(tracks: &[Vec<RecFrame>], ppp: f32) -> Result<RgbaImage, String> {
    let pad = (4.0 * ppp).round() as i32;
    let rect = bounds(tracks, pad).ok_or("nothing to capture")?;
    let t = tracks.iter().filter_map(|t| t.first()).map(|f| f.t).fold(0.0, f64::max);
    let mut img = compose_at(tracks, t, rect, Background::Clear);
    crate::img::unpremultiply(&mut img);
    Ok(img)
}

/// Encode the tracks as a looping GIF. Returns the encoded bytes and frame count.
pub fn encode_gif(tracks: &[Vec<RecFrame>], ppp: f32, opts: &GifOpts) -> Result<(Vec<u8>, Vec<RgbaImage>), String> {
    let master = tracks.iter().max_by_key(|t| t.len()).ok_or("nothing recorded")?;
    if master.is_empty() {
        return Err("nothing recorded".into());
    }
    let pad = (14.0 * ppp).round() as i32;
    let mut rect = bounds(tracks, pad).ok_or("nothing to capture")?;
    if opts.square {
        // Grow the short side, anchored at the bottom center.
        let (w, h) = (rect[2] - rect[0], rect[3] - rect[1]);
        if w > h {
            rect[1] -= w - h;
        } else {
            let grow = h - w;
            rect[0] -= grow / 2;
            rect[2] += grow - grow / 2;
        }
    }
    let times: Vec<f64> = master.iter().map(|f| f.t).collect();
    let mut frames: Vec<RgbaImage> = times.iter().map(|&t| compose_at(tracks, t, rect, opts.bg)).collect();
    let mut delays: Vec<u16> = times
        .windows(2)
        .map(|w| (((w[1] - w[0]) * 100.0).round() as u16).max(2))
        .chain(std::iter::once(times.windows(2).last().map(|w| (((w[1] - w[0]) * 100.0).round() as u16).max(2)).unwrap_or(4)))
        .collect();
    for f in frames.iter_mut() {
        crate::img::unpremultiply(f);
    }
    let pngs = if opts.frames_too { frames.clone() } else { Vec::new() };
    // Fit the longest side.
    let side = frames[0].width().max(frames[0].height());
    if side > GIF_MAX_SIDE {
        let k = GIF_MAX_SIDE as f32 / side as f32;
        frames = frames.iter().map(|f| resize(f, k)).collect();
    }
    let mut downscales = 0;
    for _ in 0..7 {
        let bytes = encode(&frames, &delays, opts.bg)?;
        if bytes.len() <= GIF_LIMIT {
            return Ok((bytes, pngs));
        }
        let (w, h) = (frames[0].width(), frames[0].height());
        if w.min(h) > 240 && downscales < 4 {
            downscales += 1;
            let k = (0.94 * (GIF_LIMIT as f32 / bytes.len() as f32).sqrt()).max(0.6);
            frames = frames.iter().map(|f| resize(f, k)).collect();
        } else if frames.len() > 2 {
            // Drop every other frame, keeping the total duration.
            let mut nf = Vec::new();
            let mut nd = Vec::new();
            for (i, (f, d)) in frames.into_iter().zip(delays.iter()).enumerate() {
                if i % 2 == 0 {
                    nf.push(f);
                    nd.push(*d);
                } else if let Some(last) = nd.last_mut() {
                    *last += *d;
                }
            }
            frames = nf;
            delays = nd;
        } else {
            return Ok((bytes, pngs));
        }
    }
    Ok((encode(&frames, &delays, opts.bg)?, pngs))
}

fn resize(f: &RgbaImage, k: f32) -> RgbaImage {
    let w = ((f.width() as f32 * k).round() as u32).max(1);
    let h = ((f.height() as f32 * k).round() as u32).max(1);
    image::imageops::resize(f, w, h, image::imageops::FilterType::Triangle)
}

fn encode(frames: &[RgbaImage], delays: &[u16], bg: Background) -> Result<Vec<u8>, String> {
    let (w, h) = (frames[0].width() as u16, frames[0].height() as u16);
    // Quantize frames in parallel, leaving a core or two for everything else.
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2).saturating_sub(2).clamp(1, 8);
    let chunk = frames.len().div_ceil(threads);
    let mut quantized: Vec<gif::Frame<'static>> = Vec::with_capacity(frames.len());
    std::thread::scope(|s| {
        let handles: Vec<_> = frames
            .chunks(chunk.max(1))
            .zip(delays.chunks(chunk.max(1)))
            .map(|(fs, ds)| {
                s.spawn(move || {
                    fs.iter()
                        .zip(ds)
                        .map(|(f, d)| {
                            let mut px = f.as_raw().clone();
                            if bg == Background::Clear {
                                // GIF has 1-bit alpha: cut at half.
                                for p in px.chunks_exact_mut(4) {
                                    if p[3] < 128 {
                                        p.copy_from_slice(&[0, 0, 0, 0]);
                                    }
                                }
                            }
                            let mut fr = gif::Frame::from_rgba_speed(w, h, &mut px, 10);
                            fr.delay = *d;
                            fr.dispose = gif::DisposalMethod::Background;
                            fr
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        for h in handles {
            quantized.extend(h.join().unwrap_or_default());
        }
    });
    let mut out = Vec::new();
    {
        let mut enc = gif::Encoder::new(&mut out, w, h, &[]).map_err(|e| e.to_string())?;
        enc.set_repeat(gif::Repeat::Infinite).map_err(|e| e.to_string())?;
        for f in &quantized {
            enc.write_frame(f).map_err(|e| e.to_string())?;
        }
    }
    Ok(out)
}

/// Write a GIF (and optionally its frames) and return the GIF path.
pub fn save_gif(dir: &Path, base: &str, bytes: &[u8], pngs: &[RgbaImage], ms_per_frame: u32) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!("{base}.gif"));
    std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
    if !pngs.is_empty() {
        let fd = dir.join(format!("{base}_PNG"));
        std::fs::create_dir_all(&fd).map_err(|e| e.to_string())?;
        for (i, f) in pngs.iter().enumerate() {
            f.save(fd.join(format!("frame_{:04}.png", i + 1))).map_err(|e| e.to_string())?;
        }
        let (w, h) = (pngs[0].width(), pngs[0].height());
        std::fs::write(fd.join("frames.txt"), format!("frames: {}\nsize: {w}x{h}\nms per frame: {ms_per_frame}\n", pngs.len())).map_err(|e| e.to_string())?;
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dot(color: [u8; 4], t: f64, origin: [i32; 2]) -> RecFrame {
        RecFrame { t, img: RgbaImage::from_pixel(10, 10, image::Rgba(color)), origin }
    }

    #[test]
    fn gif_round_trip() {
        let tracks = vec![
            (0..6).map(|i| dot([200, 40, 40, 255], i as f64 * 0.04, [i * 3, 0])).collect::<Vec<_>>(),
            vec![dot([40, 40, 200, 255], 0.0, [100, 50])],
        ];
        let (bytes, pngs) = encode_gif(&tracks, 1.0, &GifOpts { bg: Background::Dark, square: true, frames_too: true }).unwrap();
        assert_eq!(pngs.len(), 6);
        assert_eq!(pngs[0].width(), pngs[0].height());
        let mut dec = gif::DecodeOptions::new();
        dec.set_color_output(gif::ColorOutput::RGBA);
        let mut d = dec.read_info(std::io::Cursor::new(bytes)).unwrap();
        let mut n = 0;
        while let Some(f) = d.read_next_frame().unwrap() {
            assert_eq!(f.delay, 4);
            n += 1;
        }
        assert_eq!(n, 6);
    }

    #[test]
    fn transparent_gif_clears_the_background_between_frames() {
        let tracks = vec![vec![dot([200, 40, 40, 255], 0., [0, 0]), dot([200, 40, 40, 255], 0.04, [20, 0])]];
        let opts = GifOpts { bg: Background::parse("clear"), square: false, frames_too: false };
        let (bytes, _) = encode_gif(&tracks, 1., &opts).unwrap();
        let mut dec = gif::DecodeOptions::new();
        dec.set_color_output(gif::ColorOutput::RGBA);
        let mut d = dec.read_info(std::io::Cursor::new(bytes)).unwrap();
        for x in [14, 34] {
            let f = d.read_next_frame().unwrap().unwrap();
            assert_eq!(f.dispose, gif::DisposalMethod::Background);
            let alpha = |x: usize, y: usize| f.buffer[(y * f.width as usize + x) * 4 + 3];
            assert_eq!(alpha(0, 0), 0);
            assert_eq!(alpha(x, 14), 255);
            assert_eq!(alpha(48 - x, 14), 0);
        }
    }

    #[test]
    fn png_union() {
        let tracks = vec![vec![dot([255, 255, 255, 255], 0.0, [0, 0])], vec![dot([255, 255, 255, 255], 0.0, [30, 5])]];
        let img = compose_png(&tracks, 1.0).unwrap();
        assert_eq!((img.width(), img.height()), (48, 23));
    }
}
