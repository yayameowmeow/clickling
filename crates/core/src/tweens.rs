// SPDX-License-Identifier: GPL-3.0-or-later
//! Pose frames: in-between pictures shown while a character changes pose,
//! such as Head to Head · blink or Body to Body · lifted.
//!
//! This is a Clickling extension. In `character.json` it lives under
//! `clkTweens`, keyed by the pose picture being entered:
//!
//! ```json
//! "clkTweens": {
//!   "body2": { "in":  [["tw_body2_in1.png", 60]],
//!              "out": [["tw_body2_out1.png", 60]] },
//!   "head3": { "in":  [["tw_head3_in1.png", 30]], "out": "reverse" }
//! }
//! ```
//!
//! Each frame is a picture file plus how long it shows, in milliseconds.
//! `in` plays when the pose starts and `out` when it ends; `"reverse"` plays
//! the `in` frames backward. The pose pictures themselves are unchanged, so
//! BUG Clicker, which ignores the key, switches poses instantly as before.
//! In `.cvclk` bundles the frames travel in an extra per-character
//! `clkTweenImages` map (file name to `data:` URL).

use crate::bundle::{data_url, decode_image};
use crate::js::Obj;
use crate::store::{MAX_IMG, Store, sniff_mime};
use serde_json::{Value, json};

pub const KEY: &str = "clkTweens";
pub const IMG_KEY: &str = "clkTweenImages";

/// Poses that can have frames: (picture slot, label, going in, coming back).
pub const POSES: [(&str, &str, &str, &str); 5] = [
    ("head2", "Head · pressed", "pressed", "let go"),
    ("head3", "Head · blink", "eyes close", "eyes open"),
    ("head4", "Head · petted", "petting starts", "petting stops"),
    ("head5", "Head · lifted", "picked up", "put down"),
    ("body2", "Body · lifted", "picked up", "put down"),
];

/// Frames per direction.
pub const MAX_FRAMES: usize = 24;
/// Shortest and longest frame time (ms), and the time new frames get.
pub const MS_MIN: f64 = 10.0;
pub const MS_MAX: f64 = 2000.0;
pub const MS_DEFAULT: f64 = 60.0;

pub fn is_pose(slot: &str) -> bool {
    POSES.iter().any(|p| p.0 == slot)
}

/// Frame files are `tw_<slot>_<in|out><n>.<png|gif|webp|bcp>`.
pub fn file_ok(slot: &str, dir: &str, f: &str) -> bool {
    let Some(rest) = f.strip_prefix("tw_").and_then(|r| r.strip_prefix(slot)).and_then(|r| r.strip_prefix('_')).and_then(|r| r.strip_prefix(dir)) else {
        return false;
    };
    let Some((n, ext)) = rest.split_once('.') else { return false };
    (1..=3).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit()) && ["png", "gif", "webp", "bcp"].contains(&ext)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub file: String,
    pub ms: f64,
}

/// One pose's frames, validated.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Tween {
    pub in_: Vec<Frame>,
    pub out: Vec<Frame>,
    /// Coming back plays the `in` frames backward (`out` is then empty).
    pub reverse: bool,
}

impl Tween {
    pub fn is_empty(&self) -> bool {
        self.in_.is_empty() && self.out.is_empty()
    }

    /// The frames that play going in (`true`) or coming back.
    pub fn play(&self, going_in: bool) -> Vec<Frame> {
        if going_in {
            self.in_.clone()
        } else if self.reverse {
            self.in_.iter().rev().cloned().collect()
        } else {
            self.out.clone()
        }
    }

    pub fn list(&self, dir: &str) -> &Vec<Frame> {
        if dir == "in" { &self.in_ } else { &self.out }
    }

    pub fn list_mut(&mut self, dir: &str) -> &mut Vec<Frame> {
        if dir == "in" { &mut self.in_ } else { &mut self.out }
    }

    fn to_json(&self) -> Value {
        let l = |v: &[Frame]| Value::Array(v.iter().map(|f| json!([f.file, f.ms])).collect());
        let mut o = Obj::new();
        o.insert("in".into(), l(&self.in_));
        o.insert("out".into(), if self.reverse { "reverse".into() } else { l(&self.out) });
        Value::Object(o)
    }
}

pub fn clamp_ms(ms: f64) -> f64 {
    if ms.is_finite() { ms.clamp(MS_MIN, MS_MAX).round() } else { MS_DEFAULT }
}

fn frames(v: Option<&Value>, slot: &str, dir: &str) -> Vec<Frame> {
    let Some(Value::Array(a)) = v else { return Vec::new() };
    a.iter()
        .filter_map(|f| {
            let file = f.get(0)?.as_str().filter(|s| file_ok(slot, dir, s))?;
            Some(Frame { file: file.to_string(), ms: clamp_ms(f.get(1).and_then(Value::as_f64).unwrap_or(MS_DEFAULT)) })
        })
        .take(MAX_FRAMES)
        .collect()
}

/// Validate a `clkTweens` value; invalid entries are dropped.
pub fn parse(v: Option<&Value>) -> Vec<(String, Tween)> {
    let Some(Value::Object(o)) = v else { return Vec::new() };
    let mut out = Vec::new();
    for (slot, ..) in POSES {
        let Some(Value::Object(t)) = o.get(slot) else { continue };
        let reverse = t.get("out").and_then(Value::as_str) == Some("reverse");
        let tw = Tween { in_: frames(t.get("in"), slot, "in"), out: if reverse { Vec::new() } else { frames(t.get("out"), slot, "out") }, reverse };
        if !tw.is_empty() || reverse {
            out.push((slot.to_string(), tw));
        }
    }
    out
}

/// One pose's frames from a character (empty when it has none).
pub fn of(c: &Obj, slot: &str) -> Tween {
    parse(c.get(KEY)).into_iter().find(|(s, _)| s == slot).map(|x| x.1).unwrap_or_default()
}

pub fn to_value(list: &[(String, Tween)]) -> Value {
    let mut o = Obj::new();
    for (slot, t) in list {
        if !t.is_empty() || t.reverse {
            o.insert(slot.clone(), t.to_json());
        }
    }
    Value::Object(o)
}

/// Replace one pose's entry in a parsed list.
pub fn with(mut list: Vec<(String, Tween)>, slot: &str, t: Tween) -> Vec<(String, Tween)> {
    match list.iter_mut().find(|(s, _)| s == slot) {
        Some(x) => x.1 = t,
        None => list.push((slot.to_string(), t)),
    }
    list
}

fn save(store: &Store, id: &str, list: &[(String, Tween)]) -> Result<(), String> {
    store.write_kv(id, &[(KEY, to_value(list))]).map(|_| ()).map_err(|e| e.to_string())
}

/// Add frames (picture bytes and ms) to the end of a pose's `in` or `out`.
pub fn add(store: &Store, id: &str, slot: &str, dir: &str, pics: &[(Vec<u8>, f64)], sealed: bool) -> Result<usize, String> {
    if !is_pose(slot) || !["in", "out"].contains(&dir) {
        return Err("unknown pose".into());
    }
    let c = store.read(id);
    let list = parse(c.get(KEY));
    let mut t = list.iter().find(|(s, _)| s == slot).map(|x| x.1.clone()).unwrap_or_default();
    if dir == "out" {
        t.reverse = false;
    }
    let room = MAX_FRAMES.saturating_sub(t.list(dir).len());
    if room == 0 {
        return Err(format!("{MAX_FRAMES} frames at most"));
    }
    let d = store.dir_of(id);
    let mut n = 1;
    let mut added = 0;
    for (bytes, ms) in pics.iter().take(room) {
        let ext = match sniff_mime(bytes) {
            "image/png" => "png",
            "image/gif" => "gif",
            "image/webp" => "webp",
            _ => return Err("frames must be PNG, GIF or WebP pictures".into()),
        };
        if bytes.len() > MAX_IMG {
            return Err("pictures up to 8 MB only".into());
        }
        // The next number free on disk and in the list.
        let taken = |n: usize| {
            let prefix = format!("tw_{slot}_{dir}{n}.");
            t.list(dir).iter().any(|f| f.file.starts_with(&prefix))
                || ["png", "gif", "webp", "bcp"].iter().any(|e| d.join(format!("{prefix}{e}")).exists())
        };
        while taken(n) {
            n += 1;
        }
        if n > 999 {
            return Err("too many frame files".into());
        }
        let name = format!("tw_{slot}_{dir}{n}.{}", if sealed { "bcp" } else { ext });
        std::fs::write(d.join(&name), if sealed { store.rest.seal(bytes) } else { bytes.to_vec() }).map_err(|e| e.to_string())?;
        t.list_mut(dir).push(Frame { file: name, ms: clamp_ms(*ms) });
        added += 1;
    }
    save(store, id, &with(list, slot, t))?;
    Ok(added)
}

/// Remove one frame and its file.
pub fn remove_frame(store: &Store, id: &str, slot: &str, dir: &str, i: usize) -> Result<(), String> {
    let c = store.read(id);
    let list = parse(c.get(KEY));
    let mut t = list.iter().find(|(s, _)| s == slot).map(|x| x.1.clone()).unwrap_or_default();
    if i < t.list(dir).len() {
        let f = t.list_mut(dir).remove(i);
        let _ = std::fs::remove_file(store.dir_of(id).join(&f.file));
    }
    save(store, id, &with(list, slot, t))
}

/// Remove all of a pose's frames and their files.
pub fn clear(store: &Store, id: &str, slot: &str) -> Result<(), String> {
    let c = store.read(id);
    let list = parse(c.get(KEY));
    if let Some((_, t)) = list.iter().find(|(s, _)| s == slot) {
        for f in t.in_.iter().chain(&t.out) {
            let _ = std::fs::remove_file(store.dir_of(id).join(&f.file));
        }
    }
    save(store, id, &list.into_iter().filter(|(s, _)| s != slot).collect::<Vec<_>>())
}

/// Add pose frames to an exported bundle entry (nothing when there are none).
pub fn export_into(entry: &mut Obj, store: &Store, id: &str, c: &Obj) {
    let list = parse(c.get(KEY));
    let mut imgs = Obj::new();
    let mut kept = Vec::new();
    for (slot, mut t) in list {
        for dir in ["in", "out"] {
            t.list_mut(dir).retain(|f| {
                let Some(b) = store.read_file(id, &f.file) else { return false };
                let mime = sniff_mime(&b);
                if mime.is_empty() {
                    return false;
                }
                imgs.insert(f.file.clone(), data_url(mime, &b).into());
                true
            });
        }
        kept.push((slot, t));
    }
    if !imgs.is_empty() {
        entry.insert(KEY.into(), to_value(&kept));
        entry.insert(IMG_KEY.into(), Value::Object(imgs));
    }
}

/// Read pose frames from an imported bundle entry into character `id`.
pub fn import_from(store: &Store, id: &str, entry: &Obj, sealed: bool) -> Result<(), String> {
    let Some(Value::Object(imgs)) = entry.get(IMG_KEY) else { return Ok(()) };
    for (slot, t) in parse(entry.get(KEY)) {
        for dir in ["in", "out"] {
            // The bundle's file names don't matter: frames get local names.
            let pics: Vec<(Vec<u8>, f64)> = t.list(dir).iter().filter_map(|f| Some((decode_image(imgs.get(&f.file), MAX_IMG)?, f.ms))).collect();
            if !pics.is_empty() {
                add(store, id, &slot, dir, &pics, sealed)?;
            }
        }
        if t.reverse {
            let c = store.read(id);
            let list = parse(c.get(KEY));
            let mut cur = list.iter().find(|(s, _)| *s == slot).map(|x| x.1.clone()).unwrap_or_default();
            cur.reverse = true;
            cur.out.clear();
            save(store, id, &with(list, &slot, cur))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert!(file_ok("body2", "in", "tw_body2_in1.png"));
        assert!(file_ok("head3", "out", "tw_head3_out12.bcp"));
        assert!(!file_ok("body2", "in", "tw_body2_out1.png"));
        assert!(!file_ok("body2", "in", "tw_body2_in.png"));
        assert!(!file_ok("body2", "in", "tw_body2_in1.jpg"));
        assert!(!file_ok("body2", "in", "tw_body2_in1/../x.png"));
        assert!(!file_ok("head3", "in", "tw_body2_in1.png"));
    }

    #[test]
    fn parse_validates_and_clamps() {
        let v = json!({
            "body2": {"in": [["tw_body2_in1.png", 5], ["evil/../x.png", 50], ["tw_body2_in2.png"]], "out": [["tw_body2_out1.png", 99999]]},
            "head3": {"in": [["tw_head3_in1.png", 30]], "out": "reverse"},
            "head1": {"in": [["tw_head1_in1.png", 30]]}
        });
        let l = parse(Some(&v));
        assert_eq!(l.len(), 2);
        let (s, t) = &l[0];
        assert_eq!(s, "head3");
        assert!(t.reverse && t.out.is_empty());
        assert_eq!(t.play(false), t.in_);
        let b = &l[1].1;
        assert_eq!(b.in_.len(), 2);
        assert_eq!(b.in_[0].ms, MS_MIN);
        assert_eq!(b.in_[1].ms, MS_DEFAULT);
        assert_eq!(b.out[0].ms, MS_MAX);
        assert_eq!(parse(Some(&to_value(&l))), l);
    }
}
