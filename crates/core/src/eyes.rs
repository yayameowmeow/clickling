// SPDX-License-Identifier: GPL-3.0-or-later
//! Optional eye layers. Positions and dimensions use a 600-unit square,
//! independent of source resolution, pet size, and monitor scale.
use crate::bundle::{data_url, decode_image};
use crate::js::Obj;
use crate::store::{MAX_IMG, Store};
use image::ImageReader;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::io::Cursor;
use tiny_skia::{FilterQuality, IntSize, Mask, MaskType, Pixmap, PixmapPaint, Transform};

pub const KEY: &str = "clkEyes";
const IMAGES: &str = "clkEyeImages";
pub const HEADS: [&str; 5] = ["head1", "head2", "head3", "head4", "head5"];
pub const CANVAS: f32 = 600.0;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Sprite {
    pub file: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub angle: f32,
    pub flip: bool,
}
impl Default for Sprite {
    fn default() -> Self {
        Self {
            file: String::new(),
            x: 300.,
            y: 300.,
            w: 600.,
            h: 600.,
            angle: 0.,
            flip: false,
        }
    }
}
impl Sprite {
    /// Map a unit texture rectangle into artwork coordinates about its center.
    pub fn matrix(&self, delta: [f32; 2]) -> [f32; 6] {
        let (s, c) = self.angle.to_radians().sin_cos();
        let w = if self.flip { -self.w } else { self.w };
        let (a, b, u, v) = (w * c, w * s, -self.h * s, self.h * c);
        [a, b, u, v, self.x + delta[0] - (a + u) * 0.5, self.y + delta[1] - (b + v) * 0.5]
    }
    fn mirror(&mut self) {
        self.x = CANVAS - self.x;
        self.angle = -self.angle;
        self.flip = !self.flip;
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Eye {
    pub mask: Sprite,
    pub pupil: Sprite,
    /// Center of the travel ellipse in head coordinates. The pupil sprite
    /// itself always describes the resting expression, including for export.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tracking_center: Option<[f32; 2]>,
    pub overlay: Sprite,
    pub invisible_mask: bool,
    pub travel: [f32; 2],
    pub poses: [bool; 5],
}
impl Default for Eye {
    fn default() -> Self {
        Self {
            mask: Sprite::default(),
            pupil: Sprite::default(),
            tracking_center: None,
            overlay: Sprite::default(),
            invisible_mask: false,
            travel: [12., 12.],
            poses: [true, false, false, false, false],
        }
    }
}
impl Eye {
    pub fn center(&self) -> [f32; 2] {
        self.tracking_center.unwrap_or([self.pupil.x, self.pupil.y])
    }

    pub fn center_offset(&self) -> [f32; 2] {
        let [x, y] = self.center();
        [x - self.pupil.x, y - self.pupil.y]
    }

    pub fn mirrored(&self, shared_mask: bool) -> Self {
        let mut other = self.clone();
        other.pupil.mirror();
        other.tracking_center = self.tracking_center.map(|[x, y]| [CANVAS - x, y]);
        if !shared_mask {
            other.mask.mirror();
            other.overlay.mirror();
        }
        other
    }
    pub fn visible(&self, pose: usize) -> bool {
        self.poses[pose]
            && (!self.pupil.file.is_empty() || !self.overlay.file.is_empty() || (!self.invisible_mask && !self.mask.file.is_empty()))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Eyes {
    pub follow: bool,
    pub radius: f32,
    pub full_travel: f32,
    /// Percent of pupil travel used when looking at the midpoint of the eyes.
    pub convergence: f32,
    pub follow_ms: f32,
    pub delay_ms: f32,
    pub return_ms: f32,
    pub idle_ms: f32,
    pub eyes: Vec<Eye>,
}
impl Default for Eyes {
    fn default() -> Self {
        Self {
            follow: true,
            radius: 800.,
            full_travel: 250.,
            convergence: 50.,
            follow_ms: 80.,
            delay_ms: 300.,
            return_ms: 400.,
            idle_ms: 0.,
            eyes: Vec::new(),
        }
    }
}
fn valid_file(name: &str) -> bool {
    let Some((stem, ext)) = name.rsplit_once('.') else { return false };
    stem.starts_with("eye_")
        && stem.len() <= 64
        && stem.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && matches!(ext, "png" | "bcp")
}
impl Eyes {
    pub fn parse(c: &Obj) -> Option<Self> {
        let mut e: Self = serde_json::from_value(c.get(KEY)?.clone()).ok()?;
        if e.eyes.is_empty() || e.eyes.len() > 64 {
            return None;
        }
        e.radius = e.radius.clamp(0., 100000.);
        e.full_travel = e.full_travel.clamp(1., 100000.);
        e.convergence = e.convergence.clamp(0., 100.);
        e.follow_ms = e.follow_ms.clamp(0., 5000.);
        e.return_ms = e.return_ms.clamp(0., 5000.);
        e.delay_ms = e.delay_ms.clamp(0., 60000.);
        e.idle_ms = e.idle_ms.clamp(0., 600000.);
        for eye in &mut e.eyes {
            if let Some(center) = &mut eye.tracking_center {
                for v in center {
                    *v = v.clamp(-600., 1200.);
                }
            }
            for v in &mut eye.travel {
                *v = v.clamp(0., CANVAS);
            }
            for s in [&mut eye.mask, &mut eye.pupil, &mut eye.overlay] {
                if !s.file.is_empty() && !valid_file(&s.file) {
                    return None;
                }
                s.x = s.x.clamp(-600., 1200.);
                s.y = s.y.clamp(-600., 1200.);
                s.w = s.w.clamp(0.1, 1800.);
                s.h = s.h.clamp(0.1, 1800.);
                s.angle = s.angle.clamp(-360., 360.);
            }
        }
        Some(e)
    }
    pub fn files(&self) -> impl Iterator<Item = &str> {
        self.eyes
            .iter()
            .flat_map(|e| [&e.mask, &e.pupil, &e.overlay])
            .map(|s| s.file.as_str())
            .filter(|s| !s.is_empty())
    }
    /// Shared two-eye masks must be painted just once, before either pupil.
    /// Both the OpenGL renderer and the flattened export use this order.
    pub fn layers(&self, pose: usize, offsets: &[[f32; 2]], mut draw: impl FnMut(&Sprite, [f32; 2], Option<&Sprite>)) {
        for (i, e) in self.eyes.iter().enumerate() {
            if e.visible(pose)
                && !e.invisible_mask
                && !e.mask.file.is_empty()
                && !self.eyes[..i]
                    .iter()
                    .any(|v| v.visible(pose) && !v.invisible_mask && v.mask == e.mask)
            {
                draw(&e.mask, [0.; 2], None);
            }
        }
        for (i, e) in self.eyes.iter().enumerate() {
            if e.visible(pose) && !e.pupil.file.is_empty() {
                draw(
                    &e.pupil,
                    offsets.get(i).copied().unwrap_or_default(),
                    (!e.mask.file.is_empty()).then_some(&e.mask),
                );
            }
        }
        for (i, e) in self.eyes.iter().enumerate() {
            if e.visible(pose) && !e.overlay.file.is_empty() && !self.eyes[..i].iter().any(|v| v.visible(pose) && v.overlay == e.overlay) {
                draw(&e.overlay, [0.; 2], None);
            }
        }
    }
}

/// Use the same single-frame decode for runtime eye sprites, preview and
/// export. An animated head's original bytes stay intact in the extension.
pub fn decode(bytes: &[u8]) -> Option<image::RgbaImage> {
    if bytes.len() > MAX_IMG {
        return None;
    }
    let mut r = ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(96 * 1024 * 1024);
    r.limits(limits);
    Some(r.decode().ok()?.into_rgba8())
}

// The CPU compositor is used for the studio preview and static export only.
pub fn picture(bytes: &[u8]) -> Option<Pixmap> {
    let mut im = decode(bytes)?;
    let size = IntSize::from_wh(im.width(), im.height())?;
    for p in im.pixels_mut() {
        let a = p[3] as u16;
        for v in &mut p.0[..3] {
            *v = ((*v as u16 * a + 127) / 255) as u8;
        }
    }
    Pixmap::from_vec(im.into_raw(), size)
}

pub type Pictures = HashMap<String, Pixmap>;

pub fn composite(dest: &mut Pixmap, pics: &Pictures, rig: &Eyes, pose: usize, offsets: &[[f32; 2]]) {
    let scale = dest.width().max(dest.height()) as f32 / CANVAS;
    let ox = (dest.width() as f32 - CANVAS * scale) * 0.5;
    let oy = dest.height() as f32 - CANVAS * scale;
    let paint = PixmapPaint {
        quality: FilterQuality::Bilinear,
        ..Default::default()
    };
    let stamp = |out: &mut Pixmap, s: &Sprite, d, clip: Option<&Mask>| {
        let Some(src) = pics.get(&s.file) else { return };
        let [a, b, c, v, x, y] = s.matrix(d);
        let (u, w) = (scale / src.width() as f32, scale / src.height() as f32);
        out.draw_pixmap(
            0,
            0,
            src.as_ref(),
            &paint,
            Transform::from_row(a * u, b * u, c * w, v * w, x * scale + ox, y * scale + oy),
            clip,
        );
    };
    rig.layers(pose, offsets, |s, d, mask| {
        let clip = mask.map(|m| {
            let mut tmp = Pixmap::new(dest.width(), dest.height()).unwrap();
            stamp(&mut tmp, m, [0.; 2], None);
            Mask::from_pixmap(tmp.as_ref(), MaskType::Alpha)
        });
        stamp(dest, s, d, clip.as_ref());
    });
}

/// Save under a local name, never a bundle-supplied path. Shared files are
/// immutable so replacing one eye cannot overwrite another eye's artwork.
pub fn save_picture(store: &Store, id: &str, bytes: &[u8], sealed: bool) -> std::io::Result<String> {
    use std::io::Write;
    if !store.exists(id) {
        return Err(std::io::Error::other("Unknown character"));
    }
    let ext = if sealed { "bcp" } else { "png" };
    let name = format!("eye_{:016x}.{ext}", rand::random::<u64>());
    let mut f = std::fs::File::create_new(store.dir_of(id).join(&name))?;
    if sealed {
        f.write_all(&store.rest.seal(bytes))?;
    } else {
        f.write_all(bytes)?;
    }
    Ok(name)
}

pub(crate) fn export(entry: &mut Obj, store: &Store, id: &str, c: &Obj) -> Result<(), String> {
    let Some(rig) = Eyes::parse(c) else { return Ok(()) };
    if rig.files().next().is_none() {
        return Ok(());
    }
    let mut pics = Pictures::new();
    let mut decoded = 0;
    let mut extra = Obj::new();
    for file in rig.files() {
        if pics.contains_key(file) {
            continue;
        }
        let b = store.read_file(id, file).ok_or_else(|| format!("Missing eye picture {file}"))?;
        let im = picture(&b).ok_or_else(|| format!("Invalid eye picture {file}"))?;
        decoded += im.data().len();
        if decoded > 192 * 1024 * 1024 {
            return Err("Eye pictures exceed 192 MB when decoded".into());
        }
        pics.insert(file.to_string(), im);
        extra.insert(file.into(), data_url("image/png", &b).into());
    }
    let images = entry.get_mut("images").and_then(Value::as_object_mut).unwrap();
    for (pose, slot) in HEADS.iter().enumerate() {
        if !rig.eyes.iter().any(|e| e.visible(pose)) {
            continue;
        }
        let Some(original) = images.get_mut(*slot) else { continue };
        let raw = store.slot_image(id, c, slot).ok_or("Missing head picture")?;
        let mut flat = picture(&raw).ok_or("Eye export needs a readable head picture up to 4096 px")?;
        decoded += flat.data().len();
        if decoded > 192 * 1024 * 1024 {
            return Err("Head and eye pictures exceed 192 MB when decoded".into());
        }
        composite(&mut flat, &pics, &rig, pose, &[]);
        let png = flat.encode_png().map_err(|e| e.to_string())?;
        if png.len() > MAX_IMG {
            return Err(format!("Resting {slot} exceeds the 8 MB picture limit"));
        }
        extra.insert((*slot).into(), std::mem::replace(original, data_url("image/png", &png).into()));
    }
    entry.insert(KEY.into(), serde_json::to_value(&rig).unwrap());
    entry.insert(IMAGES.into(), extra.into());
    Ok(())
}

/// Validate the entire extension before replacing any static fallback.
pub(crate) fn import(store: &Store, id: &str, entry: &Obj, sealed: bool) -> std::io::Result<()> {
    let Some(mut rig) = Eyes::parse(entry) else { return Ok(()) };
    let Some(extra) = entry.get(IMAGES).and_then(Value::as_object) else {
        return Ok(());
    };
    let mut files = HashMap::new();
    let mut bytes = 0;
    for name in rig.files().chain(
        HEADS
            .iter()
            .enumerate()
            .filter_map(|(i, &head)| (rig.eyes.iter().any(|e| e.visible(i)) && entry.get("images")?.get(head).is_some()).then_some(head)),
    ) {
        if files.contains_key(name) {
            continue;
        }
        let Some(b) = decode_image(extra.get(name), MAX_IMG) else {
            return Ok(());
        };
        if !HEADS.contains(&name) && crate::store::sniff_mime(&b) != "image/png" {
            return Ok(());
        }
        let Some(im) = picture(&b) else { return Ok(()) };
        bytes += im.data().len();
        if bytes > 192 * 1024 * 1024 {
            return Ok(());
        }
        files.insert(name.to_owned(), b);
    }
    let mut names = HashMap::new();
    let mut patch = Obj::new();
    for (file, b) in files {
        if HEADS.contains(&file.as_str()) {
            // Keep the standard head filenames in the character folder.
            store.put_slot_image(id, &file, &b, sealed)?;
        } else {
            names.insert(file, save_picture(store, id, &b, sealed)?);
        }
    }
    for eye in &mut rig.eyes {
        for s in [&mut eye.mask, &mut eye.pupil, &mut eye.overlay] {
            if let Some(name) = names.get(&s.file) {
                s.file = name.clone();
            }
        }
    }
    patch.insert(KEY.into(), serde_json::to_value(rig).unwrap());
    store.write(id, &patch, false)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bundle;
    use serde_json::json;

    fn rig() -> Eyes {
        let mut left = Eye::default();
        left.mask.file = "eye_m.png".into();
        left.pupil.file = "eye_p.png".into();
        left.pupil.x = 150.;
        left.pupil.w = 150.;
        Eyes {
            eyes: vec![left.clone(), left.mirrored(true)],
            ..Default::default()
        }
    }
    #[test]
    fn tracking_center_is_optional_and_mirrors_with_the_pupil() {
        let mut e = rig().eyes.remove(0);
        assert_eq!(e.center(), [150., 300.]);
        assert!(json!(e).get("trackingCenter").is_none());
        e.tracking_center = Some([130., 320.]);
        for shared in [true, false] {
            let mirrored = e.mirrored(shared);
            assert_eq!(mirrored.center(), [470., 320.]);
            assert_eq!(mirrored.center_offset(), [20., 20.]);
            assert_eq!(mirrored.mirrored(shared), e);
        }
    }

    #[test]
    fn clips_partial_alpha_and_shared_mask_once() {
        let mut r = rig();
        let mut mask = Pixmap::new(4, 4).unwrap();
        mask.fill(tiny_skia::Color::from_rgba8(0, 0, 0, 128));
        let mut pupil = mask.clone();
        pupil.fill(tiny_skia::Color::WHITE);
        let pics = Pictures::from([("eye_m.png".into(), mask), ("eye_p.png".into(), pupil)]);
        let mut out = Pixmap::new(40, 40).unwrap();
        composite(&mut out, &pics, &r, 0, &[]);
        assert_eq!(out.pixel(20, 20).unwrap().alpha(), 128);
        assert_eq!(out.pixel(10, 20).unwrap().red(), 128);
        assert_eq!(out.pixel(30, 20).unwrap().red(), 128);
        for e in &mut r.eyes {
            e.invisible_mask = true;
            e.mask.w = 300.;
        }
        let mut out = Pixmap::new(40, 40).unwrap();
        composite(&mut out, &pics, &r, 0, &[[-45., 0.], [45., 0.]]);
        assert_eq!(out.pixel(8, 20).unwrap().alpha(), 0);
        assert_eq!(out.pixel(11, 20).unwrap().alpha(), 128);
        assert_eq!(out.pixel(32, 20).unwrap().alpha(), 0);
        let mut out = Pixmap::new(40, 40).unwrap();
        composite(&mut out, &pics, &r, 2, &[]);
        assert!(out.data().iter().all(|v| *v == 0));
    }

    #[test]
    fn export_restores_editable_heads_or_keeps_complete_static_fallback() {
        let dir = std::env::temp_dir().join(format!("clickling-gaze-{}", rand::random::<u64>()));
        let store = Store::open(&dir).unwrap();
        let id = store.create("Character").unwrap();
        let mut image = Pixmap::new(40, 40).unwrap();
        let base = image.encode_png().unwrap();
        for slot in ["head1", "head2", "body"] {
            store.put_slot_image(&id, slot, &base, false).unwrap();
        }
        let export = || bundle::build(&store, std::slice::from_ref(&id), &Default::default()).unwrap();
        assert!(export()["characters"][0].get(KEY).is_none());
        let mut r = Eyes { convergence: 72., ..rig() };
        r.eyes[0].tracking_center = Some([300., 100.]);
        image.fill(tiny_skia::Color::BLACK);
        std::fs::write(store.dir_of(&id).join("eye_m.png"), image.encode_png().unwrap()).unwrap();
        image.fill(tiny_skia::Color::WHITE);
        std::fs::write(store.dir_of(&id).join("eye_p.png"), image.encode_png().unwrap()).unwrap();
        store.write_kv(&id, &[(KEY, json!(r))]).unwrap();
        let mut doc = export();
        let entry = &doc["characters"][0];
        let raw = |v: &Value| decode_image(Some(v), MAX_IMG).unwrap();
        let flat = raw(&entry["images"]["head1"]);
        assert_eq!(raw(&entry["images"]["head2"]), base);
        assert_eq!(raw(&entry[IMAGES]["head1"]), base);
        assert_eq!(picture(&flat).unwrap().pixel(10, 20).unwrap().red(), 255);
        assert_eq!(picture(&flat).unwrap().pixel(20, 20).unwrap().red(), 0);
        let file = dir.join("eyes.cvclk");
        bundle::export_to(
            &store,
            std::slice::from_ref(&id),
            &file,
            &bundle::ExportOptions {
                allow_reexport: true,
                ..Default::default()
            },
        )
        .unwrap();
        let load = || bundle::import_file(&store, &file, &|_| None, &Default::default()).unwrap().added[0].clone();
        let new = load();
        let c = store.read(&new);
        let imported = Eyes::parse(&c).unwrap();
        assert_eq!(store.slot_image(&new, &c, "head1").unwrap(), base);
        assert_eq!(imported.eyes[0].mask, imported.eyes[1].mask);
        assert_eq!(imported.eyes[0].tracking_center, Some([300., 100.]));
        assert_eq!(imported.eyes[1].tracking_center, None);
        assert_eq!(imported.eyes[1].pupil.x, 450.);
        assert_eq!(imported.convergence, 72.);
        for name in imported.files() {
            assert!(store.read_file(&new, name).is_some());
        }
        let sealed = store.create("Sealed").unwrap();
        import(&store, &sealed, entry.as_object().unwrap(), true).unwrap();
        let c = store.read(&sealed);
        for name in Eyes::parse(&c).unwrap().files() {
            assert!(name.ends_with(".bcp"));
            assert_ne!(
                std::fs::read(store.dir_of(&sealed).join(name)).unwrap(),
                store.read_file(&sealed, name).unwrap()
            );
        }
        for bad in [Value::Null, json!({"eye_m.png":"bad"})] {
            doc["characters"][0][IMAGES] = bad;
            std::fs::write(&file, doc.to_string()).unwrap();
            let bad_id = load();
            let c = store.read(&bad_id);
            assert!(Eyes::parse(&c).is_none());
            assert_eq!(store.slot_image(&bad_id, &c, "head1").unwrap(), flat);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
