// SPDX-License-Identifier: GPL-3.0-or-later
//! Rig parts (ears, tails, wings, props): stored settings, defaults and the
//! back-to-front `partOrder`. Normalization matches BUG Clicker exactly.

use crate::js::{self, Obj};
use crate::json::num;
use serde_json::{Value, json};

pub const KINDS: [&str; 4] = ["ear", "tail", "wing", "prop"];
pub const MAX_PARTS: usize = 12;
pub const MAX_BONES: usize = 12;
pub const MIN_BONE: f64 = 20.0;
pub const PROP_ANIMS: [&str; 6] = ["hop", "float", "shake", "roll", "peek", "still"];

pub fn even(n: usize) -> Value {
    Value::Array((0..n).map(|_| num(1.0 / n as f64)).collect())
}

/// Default settings per kind, in the original key order.
pub fn defaults(kind: &str) -> Obj {
    let v = match kind {
        "ear" => json!({
            "off": [[0,0],[0,0]], "mirror": true, "tilt": 0, "bones": even(3), "range": 35, "amp": 25,
            "period": 1.2, "soft": 40, "bounce": 89, "kick": 94, "wobble": 49, "opp": true, "scale": 100,
            "fade": 0, "when": "down", "onDrag": true, "onBeat": true, "beatSway": false, "onKey": true,
            "name": "", "onPet": "none", "petAmt": 50, "stiff": 0, "drop": false, "ant": false,
            "split": false, "tiltL": null, "pinAt": null, "tipAt": null, "pinAtL": null, "tipAtL": null
        }),
        "tail" => json!({
            "name": "", "root": [400,650], "dir": 8, "curve": -14, "bones": even(12), "range": 90, "amp": 90,
            "period": 2.7, "soft": 88, "bounce": 69, "kick": 67, "wobble": 55, "scale": 100, "fade": 0,
            "flip": false, "fur": "L", "when": "down", "onBeat": true, "head": false, "rel": null,
            "rev": false, "vtip": false, "onPet": "none", "petAmt": 50, "pinAt": null, "tipAt": null
        }),
        "prop" => json!({
            "name": "", "anim": "hop", "pos": [0,0], "scale": 100, "when": "down", "follow": "none",
            "hopH": 60, "hopEvery": 1.6, "hopSquash": 30, "flRx": 40, "flRy": 24, "flPeriod": 4,
            "shAmp": 8, "shDeg": 6, "shDur": 0.6, "shEvery": 3, "rlX1": -120, "rlX2": 120, "rlSpeed": 150,
            "rlPause": 0.8, "pkDx": 90, "pkDy": -70, "pkWait": 2.2, "pkStay": 1.2
        }),
        _ => json!({
            "name": "", "style": "bat", "x": 0, "y": -27, "tilt": -19, "bones": even(6), "range": 30,
            "amp": 64, "period": 1.4, "down": 50, "soft": 41, "bounce": 79, "depth": 76, "flaps": 1,
            "flapT": 0.45, "scale": 100, "fade": 0, "when": "down", "split": false, "sym": true,
            "xL": null, "yL": null, "tiltL": null, "pinAt": null, "tipAt": null, "pinAtL": null, "tipAtL": null
        }),
    };
    match v {
        Value::Object(o) => o,
        _ => unreachable!(),
    }
}

/// Overrides for a new "ahoge" (a hair strand: a tail that follows the head).
pub fn ahoge() -> Obj {
    match json!({
        "head": true, "root": [430,150], "dir": 0, "curve": 0, "bones": even(5), "range": 28, "amp": 45,
        "period": 1.7, "soft": 70, "bounce": 62, "kick": 55, "wobble": 60, "scale": 100
    }) {
        Value::Object(o) => o,
        _ => unreachable!(),
    }
}

pub fn range(key: &str) -> Option<(f64, f64)> {
    Some(match key {
        "tilt" => (-180.0, 180.0),
        "range" => (5.0, 120.0),
        "amp" | "soft" | "bounce" | "kick" | "wobble" | "petAmt" | "stiff" => (0.0, 100.0),
        "period" => (0.4, 5.0),
        "scale" => (30.0, 250.0),
        "fade" => (0.0, 60.0),
        "hopH" => (5.0, 300.0),
        "hopEvery" => (0.0, 6.0),
        "hopSquash" => (0.0, 60.0),
        "flRx" | "flRy" => (0.0, 300.0),
        "flPeriod" => (1.0, 12.0),
        "shAmp" => (0.0, 60.0),
        "shDeg" => (0.0, 30.0),
        "shDur" => (0.2, 2.0),
        "shEvery" => (0.0, 10.0),
        "rlX1" => (-400.0, -10.0),
        "rlX2" => (10.0, 400.0),
        "rlSpeed" => (20.0, 500.0),
        "rlPause" => (0.0, 4.0),
        "pkDx" | "pkDy" => (-400.0, 400.0),
        "pkWait" => (0.3, 10.0),
        "pkStay" => (0.2, 6.0),
        "dir" => (-180.0, 180.0),
        "curve" => (-90.0, 90.0),
        "x" => (-300.0, 300.0),
        "y" => (-400.0, 400.0),
        "down" => (15.0, 85.0),
        "depth" => (10.0, 100.0),
        "flapT" => (0.2, 1.2),
        _ => return None,
    })
}

fn g(v: Option<&Value>, def: f64, r: Option<(f64, f64)>) -> f64 {
    let n = js::number(v);
    if n.is_finite() {
        match r {
            Some((lo, hi)) => n.min(hi).max(lo),
            None => n,
        }
    } else {
        def
    }
}

fn two_finite(v: Option<&Value>) -> Option<(f64, f64)> {
    let a = v?.as_array()?;
    if a.len() != 2 {
        return None;
    }
    let x = js::number(Some(&a[0]));
    let y = js::number(Some(&a[1]));
    (x.is_finite() && y.is_finite()).then_some((x, y))
}

fn pt(v: Option<&Value>, def: &Value) -> Value {
    match two_finite(v) {
        Some((x, y)) => json!([num(js::round(x).clamp(-400.0, 1200.0)), num(js::round(y).clamp(-400.0, 1200.0))]),
        None => def.clone(),
    }
}

fn bones(v: Option<&Value>, def: &Value) -> Value {
    match v.and_then(Value::as_array) {
        Some(a) if !a.is_empty() && a.len() <= MAX_BONES => {
            let w: Vec<f64> = a
                .iter()
                .map(|x| {
                    let n = js::number(Some(x));
                    let n = if n.is_nan() || n == 0.0 { 0.0 } else { n };
                    n.max(0.01)
                })
                .collect();
            let sum: f64 = w.iter().sum();
            Value::Array(w.into_iter().map(|x| num(x / sum)).collect())
        }
        _ => def.clone(),
    }
}

/// `normSettings(kind, s)`.
pub fn norm_settings(kind: &str, s: Option<&Value>) -> Obj {
    let def = defaults(kind);
    let empty = Obj::new();
    let inp = s.and_then(Value::as_object).unwrap_or(&empty);
    let mut a = Obj::new();
    for (k, e) in &def {
        let o = inp.get(k);
        let v = match k.as_str() {
            "bones" => bones(o, e),
            "pinAt" | "tipAt" | "pinAtL" | "tipAtL" => match two_finite(o) {
                Some((x, y)) => json!([num(js::round(x).clamp(0.0, 800.0)), num(js::round(y).clamp(0.0, 800.0))]),
                None => Value::Null,
            },
            "off" => match o.and_then(Value::as_array) {
                Some(arr) if arr.len() == 2 => {
                    let d = e.as_array().unwrap();
                    json!([pt(arr.first(), &d[0]), pt(arr.get(1), &d[1])])
                }
                _ => e.clone(),
            },
            "root" => pt(o, e),
            "pos" => match two_finite(o) {
                Some((x, y)) => json!([num(js::round(x).clamp(-600.0, 600.0)), num(js::round(y).clamp(-600.0, 600.0))]),
                None => e.clone(),
            },
            "name" => match o {
                Some(Value::String(st)) => {
                    let c: String = st.chars().filter(|c| !(('\0'..='\u{1f}').contains(c) || *c == '<' || *c == '>')).collect();
                    Value::String(js::slice16(js::trim(&c), 24))
                }
                _ => Value::String(String::new()),
            },
            "rel" => match o.and_then(Value::as_array) {
                Some(arr) if arr.len() == 2 => pt(o, &json!([0, 0])),
                _ => Value::Null,
            },
            "tiltL" | "xL" | "yL" => {
                let ok = !matches!(o, None | Some(Value::Null)) && o != Some(&Value::String(String::new()));
                if ok && js::number(o).is_finite() {
                    num(g(o, 0.0, range(&k[..k.len() - 1])))
                } else {
                    Value::Null
                }
            }
            _ => match e {
                Value::Bool(_) => match o {
                    Some(Value::Bool(b)) => Value::Bool(*b),
                    _ => e.clone(),
                },
                Value::Number(n) => num(g(o, n.as_f64().unwrap(), range(k))),
                _ => match o {
                    None | Some(Value::Null) => e.clone(),
                    Some(x) => Value::String(js::string(x)),
                },
            },
        };
        a.insert(k.clone(), v);
    }
    let sget = |a: &Obj, k: &str| a.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    if !["down", "up"].contains(&sget(&a, "when").as_str()) {
        a.insert("when".into(), "down".into());
    }
    if kind != "prop" {
        if let Some(sc) = a.get("scale").and_then(Value::as_f64) {
            a.insert("scale".into(), num(sc.clamp(40.0, 200.0)));
        }
    }
    if kind == "prop" {
        if !PROP_ANIMS.contains(&sget(&a, "anim").as_str()) {
            a.insert("anim".into(), "hop".into());
        }
        if !["none", "head", "noPet"].contains(&sget(&a, "follow").as_str()) {
            a.insert("follow".into(), "none".into());
        }
    }
    if kind == "ear" && !["none", "droop", "bounce"].contains(&sget(&a, "onPet").as_str()) {
        a.insert("onPet".into(), "none".into());
    }
    if kind == "tail" {
        if !["L", "R"].contains(&sget(&a, "fur").as_str()) {
            a.insert("fur".into(), "L".into());
        }
        if !["none", "wag"].contains(&sget(&a, "onPet").as_str()) {
            a.insert("onPet".into(), "none".into());
        }
        if a.get("head") == Some(&Value::Bool(true)) {
            if !js::truthy_opt(a.get("rel")) {
                let rel = match (a.get("pinAt").and_then(Value::as_array), a.get("root").and_then(Value::as_array)) {
                    (Some(p), Some(r)) => json!([
                        num(r[0].as_f64().unwrap_or(0.0) - p[0].as_f64().unwrap_or(0.0)),
                        num(r[1].as_f64().unwrap_or(0.0) - p[1].as_f64().unwrap_or(0.0))
                    ]),
                    _ => json!([0, 0]),
                };
                a.insert("rel".into(), rel);
            }
        } else {
            a.insert("rel".into(), Value::Null);
        }
    }
    if kind == "wing" {
        a.insert("style".into(), "bat".into());
        let f = a.get("flaps").and_then(Value::as_f64).unwrap_or(1.0);
        a.insert("flaps".into(), num(js::round(f).clamp(1.0, 3.0)));
    }
    a
}

fn valid_img(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => {
            let ok = s.strip_prefix("rig_").and_then(|r| r.strip_suffix(".png").or_else(|| r.strip_suffix(".bcp"))).is_some_and(
                |id| !id.is_empty() && id.len() <= 12 && id.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()),
            );
            if ok { s.clone() } else { String::new() }
        }
        _ => String::new(),
    }
}

pub fn valid_id(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 2 && b.len() <= 12 && b[0] == b'r' && b[1..].iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
}

fn norm_part(v: &Value) -> Option<Value> {
    let o = v.as_object()?;
    let kind = o.get("kind")?.as_str()?;
    if !KINDS.contains(&kind) {
        return None;
    }
    let id = o.get("id").and_then(Value::as_str).filter(|s| valid_id(s))?;
    let prot = js::is_true(o.get("prot"));
    let mut r = Obj::new();
    r.insert("id".into(), id.into());
    r.insert("kind".into(), kind.into());
    r.insert("on".into(), js::not_false(o.get("on")).into());
    r.insert("img".into(), valid_img(o.get("img")).into());
    r.insert("prot".into(), prot.into());
    r.insert("locked".into(), (prot && js::is_true(o.get("locked"))).into());
    r.insert("s".into(), Value::Object(norm_settings(kind, o.get("s"))));
    Some(Value::Object(r))
}

/// `Rig.normList`.
pub fn norm_list(v: Option<&Value>) -> Vec<Value> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for p in v.and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]) {
        if let Some(n) = norm_part(p) {
            let id = n["id"].as_str().unwrap().to_string();
            if seen.insert(id) {
                out.push(n);
            }
        }
    }
    out.truncate(MAX_PARTS);
    out
}

/// `Rig.normCommon`.
pub fn norm_common(v: Option<&Value>) -> Value {
    let empty = Obj::new();
    let o = match v {
        Some(Value::Object(o)) => o,
        _ => &empty,
    };
    json!({
        "mesh": num(g(o.get("mesh"), 11.0, Some((6.0, 24.0)))),
        "joint": num(g(o.get("joint"), 60.0, Some((0.0, 100.0)))),
        "tex": num(g(o.get("tex"), 0.6, Some((0.0, 2.0)))),
        "lag": num(g(o.get("lag"), 0.0, Some((0.0, 100.0)))),
    })
}

pub const LAYER_KEYS: [&str; 6] = ["back", "side", "ex1", "ex2", "ex3", "ex4"];

fn is_layer_tok(t: &str) -> bool {
    t.strip_prefix("L:").is_some_and(|k| LAYER_KEYS.contains(&k))
}

/// A layer that has an image, with its stacking position.
pub struct LayerKey {
    pub key: &'static str,
    pub pos: String,
}

/// `Layers.keysOf(char)`.
pub fn layer_keys(c: &Obj) -> Vec<LayerKey> {
    let has = |k: &str| js::truthy_opt(c.get(&format!("{k}Url"))) || js::truthy_opt(c.get(k));
    let pos_of = |k: &str, def: &str| {
        let p = c.get(&format!("{k}Pos")).and_then(Value::as_str).unwrap_or("");
        if ["front", "behindHead", "behindBody"].contains(&p) { p.to_string() } else { def.to_string() }
    };
    let mut out = Vec::new();
    if has("back1") {
        out.push(LayerKey { key: "back", pos: pos_of("back", "behindBody") });
    }
    if has("side1") {
        out.push(LayerKey { key: "side", pos: pos_of("side", "front") });
    }
    for k in ["ex1", "ex2", "ex3", "ex4"] {
        if has(k) {
            out.push(LayerKey { key: k, pos: pos_of(k, "front") });
        }
    }
    out
}

fn idx(v: &[String], t: &str) -> Option<usize> {
    v.iter().position(|x| x == t)
}
fn ix(v: &[String], t: &str) -> isize {
    idx(v, t).map(|i| i as isize).unwrap_or(-1)
}

fn insert_at(v: &mut Vec<String>, at: isize, t: String) {
    // JS splice with -1 inserts before the last element.
    let at = if at < 0 { (v.len() as isize + at).max(0) as usize } else { (at as usize).min(v.len()) };
    v.insert(at, t);
}

/// `Rig.normOrder(order, rig, layers)`; `layers = None` is the legacy/renderer path.
pub fn norm_order(order: Option<&Value>, rig: &[Value], layers: Option<&[LayerKey]>) -> Vec<String> {
    let ids: Vec<&str> = rig.iter().filter_map(|p| p["id"].as_str()).collect();
    let kind_of = |t: &str| rig.iter().find(|p| p["id"].as_str() == Some(t)).and_then(|p| p["kind"].as_str()).unwrap_or("");
    let valid = |t: &str| {
        ["body", "head", "hair", "front"].contains(&t) || ids.contains(&t) || is_layer_tok(t) || ["top", "top2", "top3"].contains(&t)
    };
    let mut i: Vec<String> = Vec::new();
    for t in order.and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]) {
        // Non-strings never pass the includes() checks.
        if let Some(s) = t.as_str() {
            if valid(s) && !i.iter().any(|x| x == s) {
                i.push(s.to_string());
            }
        }
    }
    if idx(&i, "body").is_none() {
        i.insert(0, "body".into());
    }
    if idx(&i, "head").is_none() {
        let b = idx(&i, "body").unwrap();
        i.insert(b + 1, "head".into());
    }
    if idx(&i, "head").unwrap() < idx(&i, "body").unwrap() {
        let h = idx(&i, "head").unwrap();
        i.remove(h);
        let b = idx(&i, "body").unwrap();
        i.insert(b + 1, "head".into());
    }
    if let Some(layers) = layers {
        let toks: Vec<String> = layers.iter().map(|l| format!("L:{}", l.key)).collect();
        i.retain(|n| !is_layer_tok(n) || toks.contains(n));
        for l in layers {
            let n = format!("L:{}", l.key);
            if i.contains(&n) {
                continue;
            }
            let e = match l.pos.as_str() {
                "behindBody" => {
                    if i.iter().any(|x| x == "hair") {
                        ix(&i, "hair")
                    } else {
                        ix(&i, "body")
                    }
                }
                "behindHead" => ix(&i, "head"),
                _ => {
                    if i.iter().any(|x| x == "front") {
                        ix(&i, "front")
                    } else {
                        i.len() as isize
                    }
                }
            };
            insert_at(&mut i, e, n);
        }
        i.retain(|t| t != "hair" && t != "front");
    } else if !i.iter().any(|t| is_layer_tok(t)) {
        if idx(&i, "hair").is_none() {
            let b = ix(&i, "body");
            insert_at(&mut i, b, "hair".into());
        }
        if idx(&i, "front").is_none() {
            i.push("front".into());
        }
        if ix(&i, "hair") > ix(&i, "body") {
            let h = idx(&i, "hair").unwrap();
            i.remove(h);
            let b = ix(&i, "body");
            insert_at(&mut i, b, "hair".into());
        }
        if ix(&i, "front") < ix(&i, "head") {
            let f = idx(&i, "front").unwrap();
            i.remove(f);
            let h = ix(&i, "head");
            insert_at(&mut i, h + 1, "front".into());
        }
    }
    let anchor = |i: &Vec<String>| -> isize {
        if i.iter().any(|x| x == "hair") {
            return ix(i, "hair");
        }
        let t = ix(i, "body");
        match i.iter().enumerate().position(|(e, n)| (e as isize) < t && is_layer_tok(n)) {
            Some(n) => n as isize,
            None => t,
        }
    };
    for p in rig {
        let id = p["id"].as_str().unwrap_or("").to_string();
        if i.contains(&id) {
            continue;
        }
        let kind = p["kind"].as_str().unwrap_or("");
        let same: Vec<String> = i.iter().filter(|e| kind_of(e) == kind).cloned().collect();
        let s = &p["s"];
        if kind == "tail" && js::truthy_opt(s.get("head")) {
            let h = ix(&i, "head");
            insert_at(&mut i, h + 1, id);
        } else if kind == "prop" {
            if s.get("anim").and_then(Value::as_str) == Some("peek") {
                i.insert(0, id);
            } else {
                i.push(id);
            }
        } else if let Some(last) = same.last() {
            let at = ix(&i, last);
            insert_at(&mut i, at + 1, id);
        } else if kind == "ear" {
            let h = ix(&i, "head");
            insert_at(&mut i, h, id);
        } else if kind == "tail" {
            let e = anchor(&i);
            let r = i.iter().enumerate().position(|(r, t)| (r as isize) < e && kind_of(t) == "wing");
            insert_at(&mut i, r.map(|x| x as isize).unwrap_or(e), id);
        } else {
            let a = anchor(&i);
            insert_at(&mut i, a, id);
        }
    }
    i
}

/// First unused id `r1`, `r2`, …
pub fn new_id(rig: &[Value]) -> String {
    for n in 1..999 {
        let id = format!("r{n}");
        if !rig.iter().any(|p| p["id"].as_str() == Some(&id)) {
            return id;
        }
    }
    format!("r{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0) % 100_000_000)
}
