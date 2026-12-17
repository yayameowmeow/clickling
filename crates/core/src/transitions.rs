// SPDX-License-Identifier: GPL-3.0-or-later
//! Transitions: short animations a character plays once when something
//! happens (picked up, put down, clicked, petted, falling asleep…).
//!
//! This is a Clickling extension. In `character.json` it lives under
//! `clkTransitions`:
//!
//! ```json
//! "clkTransitions": {
//!   "pickup": { "file": "tr_pickup.png", "target": "whole", "speed": 100, "hold": true }
//! }
//! ```
//!
//! Each file is an animated PNG, GIF or WebP drawn on the same square canvas
//! as the other pictures. In `.cvclk` bundles the pictures travel in an extra
//! per-character `clkTransitionImages` map; BUG Clicker ignores both keys, and
//! bundles of characters without transitions are unchanged.

use crate::bundle::{data_url, decode_image};
use crate::js::Obj;
use crate::store::{MAX_IMG, Store, sniff_mime};
use serde_json::{Value, json};

pub const KEY: &str = "clkTransitions";
pub const IMG_KEY: &str = "clkTransitionImages";

/// (event, label, description)
pub const EVENTS: [(&str, &str, &str); 8] = [
    ("appear", "Appear", "when the character first shows up"),
    ("pickup", "Pick up", "when you start dragging it"),
    ("drop", "Put down", "when you let go after dragging"),
    ("click", "Click", "when it is clicked"),
    ("patStart", "Pat start", "when petting begins"),
    ("patEnd", "Pat end", "when petting stops"),
    ("sleep", "Fall asleep", "when it rests while you're away"),
    ("wake", "Wake up", "when you come back"),
];

/// (target, label)
pub const TARGETS: [(&str, &str); 3] = [("whole", "Whole character"), ("head", "Head only"), ("body", "Body only")];

pub fn is_event(e: &str) -> bool {
    EVENTS.iter().any(|x| x.0 == e)
}

/// Whether the last frame stays up until the state ends by default
/// (held while dragging, while petting, while asleep).
pub fn default_hold(event: &str) -> bool {
    matches!(event, "pickup" | "patStart" | "sleep")
}

/// Transition picture files are `tr_<event>.<png|gif|webp|bcp>`.
pub fn file_ok(event: &str, f: &str) -> bool {
    f.strip_prefix("tr_")
        .and_then(|r| r.split_once('.'))
        .is_some_and(|(e, ext)| e == event && ["png", "gif", "webp", "bcp"].contains(&ext))
}

/// One transition, validated.
#[derive(Clone, Debug, PartialEq)]
pub struct Transition {
    pub file: String,
    pub target: String,
    /// Playback speed in percent (25-400).
    pub speed: f64,
    pub hold: bool,
}

impl Transition {
    fn to_json(&self) -> Value {
        json!({ "file": self.file, "target": self.target, "speed": self.speed, "hold": self.hold })
    }
}

/// Validate a `clkTransitions` value; invalid entries are dropped.
pub fn parse(v: Option<&Value>) -> Vec<(String, Transition)> {
    let Some(Value::Object(o)) = v else { return Vec::new() };
    let mut out = Vec::new();
    for (ev, _, _) in EVENTS {
        let Some(Value::Object(t)) = o.get(ev) else { continue };
        let Some(file) = t.get("file").and_then(Value::as_str).filter(|f| file_ok(ev, f)) else { continue };
        let target = t.get("target").and_then(Value::as_str).filter(|s| TARGETS.iter().any(|x| x.0 == *s)).unwrap_or("whole");
        let speed = t.get("speed").and_then(Value::as_f64).filter(|s| s.is_finite()).unwrap_or(100.0).clamp(25.0, 400.0).round();
        let hold = t.get("hold").and_then(Value::as_bool).unwrap_or(default_hold(ev));
        out.push((ev.to_string(), Transition { file: file.to_string(), target: target.to_string(), speed, hold }));
    }
    out
}

pub fn to_value(list: &[(String, Transition)]) -> Value {
    let mut o = Obj::new();
    for (ev, t) in list {
        o.insert(ev.clone(), t.to_json());
    }
    Value::Object(o)
}

/// Store a transition picture (replacing any old one) and record it.
pub fn put(store: &Store, id: &str, event: &str, bytes: &[u8], sealed: bool, opts: Option<Transition>) -> Result<(), String> {
    if !is_event(event) {
        return Err("unknown transition".into());
    }
    let ext = match sniff_mime(bytes) {
        "image/png" => "png",
        "image/gif" => "gif",
        "image/webp" => "webp",
        _ => return Err("transitions must be animated PNG, GIF or WebP pictures".into()),
    };
    if bytes.len() > MAX_IMG {
        return Err("pictures up to 8 MB only".into());
    }
    let dir = store.dir_of(id);
    for e in ["png", "gif", "webp", "bcp"] {
        let _ = std::fs::remove_file(dir.join(format!("tr_{event}.{e}")));
    }
    let name = format!("tr_{event}.{}", if sealed { "bcp" } else { ext });
    std::fs::write(dir.join(&name), if sealed { store.rest.seal(bytes) } else { bytes.to_vec() }).map_err(|e| e.to_string())?;
    let c = store.read(id);
    let mut list = parse(c.get(KEY));
    let prev = list.iter().position(|(e, _)| e == event).map(|i| list.remove(i).1);
    let mut t = opts.or(prev).unwrap_or(Transition { file: String::new(), target: "whole".into(), speed: 100.0, hold: default_hold(event) });
    t.file = name;
    list.push((event.to_string(), t));
    store.write_kv(id, &[(KEY, to_value(&list))]).map(|_| ()).map_err(|e| e.to_string())
}

/// Change a transition's options (not its picture).
pub fn set_opts(store: &Store, id: &str, event: &str, target: &str, speed: f64, hold: bool) -> Result<(), String> {
    let c = store.read(id);
    let mut list = parse(c.get(KEY));
    if let Some((_, t)) = list.iter_mut().find(|(e, _)| e == event) {
        t.target = if TARGETS.iter().any(|x| x.0 == target) { target.to_string() } else { "whole".into() };
        t.speed = speed.clamp(25.0, 400.0).round();
        t.hold = hold;
    }
    store.write_kv(id, &[(KEY, to_value(&list))]).map(|_| ()).map_err(|e| e.to_string())
}

/// Remove a transition and its picture.
pub fn remove(store: &Store, id: &str, event: &str) -> Result<(), String> {
    let dir = store.dir_of(id);
    for e in ["png", "gif", "webp", "bcp"] {
        let _ = std::fs::remove_file(dir.join(format!("tr_{event}.{e}")));
    }
    let c = store.read(id);
    let list: Vec<_> = parse(c.get(KEY)).into_iter().filter(|(e, _)| e != event).collect();
    store.write_kv(id, &[(KEY, to_value(&list))]).map(|_| ()).map_err(|e| e.to_string())
}

/// Add transitions to an exported bundle entry (nothing when there are none).
pub fn export_into(entry: &mut Obj, store: &Store, id: &str, c: &Obj) {
    let mut opts = Obj::new();
    let mut imgs = Obj::new();
    for (ev, t) in parse(c.get(KEY)) {
        let Some(b) = store.read_file(id, &t.file) else { continue };
        let mime = sniff_mime(&b);
        if mime.is_empty() {
            continue;
        }
        imgs.insert(ev.clone(), data_url(mime, &b).into());
        opts.insert(ev, t.to_json());
    }
    if !imgs.is_empty() {
        entry.insert(KEY.into(), Value::Object(opts));
        entry.insert(IMG_KEY.into(), Value::Object(imgs));
    }
}

/// Read transitions from an imported bundle entry into character `id`.
pub fn import_from(store: &Store, id: &str, entry: &Obj, sealed: bool) -> Result<(), String> {
    let Some(Value::Object(imgs)) = entry.get(IMG_KEY) else { return Ok(()) };
    // The bundle's file names don't matter: pictures get local names.
    let opts: std::collections::HashMap<String, Transition> = entry
        .get(KEY)
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(ev, v)| {
            let mut v = v.clone();
            if !v.is_object() {
                return None;
            }
            v["file"] = format!("tr_{ev}.png").into();
            let mut one = Obj::new();
            one.insert(ev.clone(), v);
            parse(Some(&Value::Object(one))).into_iter().next()
        })
        .collect();
    for (ev, url) in imgs {
        if !is_event(ev) {
            continue;
        }
        let Some(b) = decode_image(Some(url), MAX_IMG) else { continue };
        put(store, id, ev, &b, sealed, opts.get(ev).cloned())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert!(file_ok("pickup", "tr_pickup.png"));
        assert!(file_ok("sleep", "tr_sleep.bcp"));
        assert!(!file_ok("pickup", "tr_drop.png"));
        assert!(!file_ok("pickup", "../tr_pickup.png"));
        assert!(!file_ok("pickup", "tr_pickup.jpg"));
    }

    #[test]
    fn parse_defaults_and_clamps() {
        let v = json!({
            "pickup": {"file": "tr_pickup.gif"},
            "drop": {"file": "tr_drop.png", "target": "head", "speed": 9999, "hold": true},
            "click": {"file": "evil/../x.png"},
            "bogus": {"file": "tr_bogus.png"}
        });
        let l = parse(Some(&v));
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].0, "pickup");
        assert!(l[0].1.hold);
        assert_eq!(l[0].1.target, "whole");
        assert_eq!(l[1].1.speed, 400.0);
        assert_eq!(l[1].1.target, "head");
    }
}
