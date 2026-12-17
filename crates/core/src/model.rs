// SPDX-License-Identifier: GPL-3.0-or-later
//! The character record (`character.json`) and its normalization.
//!
//! A character is kept as an ordered JSON object so that every field —
//! including ones added by newer versions of the format — survives a load/save
//! round trip. `normalize` is a line-by-line port of BUG Clicker's
//! `characters.normalize`, verified against it by differential tests.

use crate::js::{self, Obj};
use crate::json::num;
use crate::rig;
use serde_json::{Value, json};

pub const SLOTS_BASE: [&str; 11] = ["back1", "back2", "head1", "head2", "head3", "head4", "head5", "body", "body2", "side1", "side2"];
pub const EX_SLOTS: [&str; 8] = ["ex1", "ex1p", "ex2", "ex2p", "ex3", "ex3p", "ex4", "ex4p"];
pub const TOP_PREFIXES: [&str; 3] = ["partTop", "partTop2", "partTop3"];
pub const BB_SLOTS: [&str; 5] = ["bbTL", "bbTR", "bbBL", "bbBR", "bbSkin"];
pub const PET_SLOTS: [&str; 3] = ["petImg1", "petImg2", "petImg3"];
pub const LINE_KEYS: [&str; 11] = [
    "lines", "idleLines", "patLines", "sp_alarm_before", "sp_alarm_after", "sp_pill_before", "sp_pill_after",
    "sp_water_before", "sp_water_after", "sp_todo_before", "sp_todo_after",
];
pub const LINE_SOUND_KEYS: [&str; 3] = ["lines", "idleLines", "patLines"];
pub const SOUND_TYPES: [&str; 10] = ["click", "tock", "pop", "beep", "wood", "type", "bell", "blip", "soft", "custom"];
pub const REACT_STYLES: [&str; 3] = ["nod", "bob", "press"];
pub const PET_KINDS: [&str; 9] = ["heart", "note", "anger", "sweat", "sparkle", "sleepy", "img1", "img2", "img3"];
pub const AUTHOR_TERMS: [&str; 4] = ["stream", "edit", "redistribute", "credit"];
pub const AUTHOR_WARN: [&str; 6] = ["blood", "violence", "horror", "nudity", "bugs", "flash"];
pub const BUBBLE_SHAPES: [&str; 10] = ["box", "hand", "pixel", "caption", "focus", "recall", "dark", "dream", "paper", "shout"];
pub const BUBBLE_APPEAR: [&str; 5] = ["grow", "fade", "pop", "rise", "none"];
pub const TEXT_FX: [&str; 6] = ["none", "type", "blur", "wave", "shake", "glitch"];
pub const BUBBLE_FRAMES: [&str; 5] = ["default", "solid", "dashed", "double", "none"];
/// Built-in style presets that `lineStyles` may refer to.
pub const STYLE_PRESET_IDS: [&str; 3] = ["p_shout", "p_think", "p_recall"];

/// Every image slot of a character, in the original order.
pub fn all_slots() -> Vec<String> {
    let mut v: Vec<String> = SLOTS_BASE.iter().map(|s| s.to_string()).collect();
    v.extend(EX_SLOTS.iter().map(|s| s.to_string()));
    for p in TOP_PREFIXES {
        v.extend([p.to_string(), format!("{p}Blink"), format!("{p}Sh")]);
    }
    v.extend(BB_SLOTS.iter().chain(PET_SLOTS.iter()).map(|s| s.to_string()));
    v
}

fn optional_slots() -> Vec<String> {
    all_slots().into_iter().filter(|s| !["head1", "head2", "body"].contains(&s.as_str())).collect()
}

/// Slots whose file name must be exactly `<slot>.(png|gif|bcp)`.
fn fixed_img() -> Vec<String> {
    let mut v = Vec::new();
    for p in TOP_PREFIXES {
        v.extend([p.to_string(), format!("{p}Blink"), format!("{p}Sh")]);
    }
    v.extend(BB_SLOTS.iter().chain(PET_SLOTS.iter()).map(|s| s.to_string()));
    v
}

/// True for picture slots whose file must be PNG or GIF (dolls, bubble
/// skin, pat pictures): other formats are dropped when the character loads.
pub fn png_only_slot(slot: &str) -> bool {
    fixed_img().iter().any(|s| s == slot)
}

pub fn default_char() -> Obj {
    match json!({
        "name": "이름 없는 캐릭터", "back1": "", "back2": "", "side1": "", "side2": "",
        "head1": "head1.png", "head2": "head2.png", "head3": "", "head4": "", "head5": "", "body": "body.png",
        "depth": 5, "hold": 110, "squash": 0, "bubbleMs": 1500, "volume": 0.45, "idleMs": 0, "bubble": true,
        "breathe": true, "breathMs": 3400, "breathAmp": 12, "blinkMs": 4200, "sound": true, "noRepeat": true,
        "inOrder": false, "lines": [], "idleLines": [], "patLines": [], "patLineGap": 8,
        "sp_alarm_before": [], "sp_alarm_after": [], "sp_pill_before": [], "sp_pill_after": [],
        "sp_water_before": [], "sp_water_after": [], "sp_todo_before": [], "sp_todo_after": [],
        "soundType": "click", "soundPitch": 0, "soundFile": "", "soundMore": [], "reactStyle": "nod", "reactAmp": 1,
        "protected": false, "locked": false,
        "author": {"name": "", "link": "", "stream": "", "edit": "", "redistribute": "", "credit": "", "memo": "", "warn": [], "warnEtc": ""},
        "authorLocked": false, "neckOn": true, "neckDepth": 6, "neckColor": "#000000", "neckAlpha": 0.3,
        "floorOn": true, "floorDepth": 6, "floorColor": "#000000", "floorAlpha": 0.34, "bbTL": "",
        "petImg1": "", "petImg2": "", "petImg3": "", "startSize": 0, "petOn": false, "dragOn": false, "dragSwing": 100,
        "liftHide": [], "liftStill": [], "liftAmt": {}, "liftSad": [], "liftAux": {}, "liftOnly": [],
        "dropSquish": 100, "dropWobble": 100, "liftShadow": true, "liftShadowY": 0, "dragBodyS": 100,
        "petKinds": ["heart"], "petSizeMode": "random", "petSize": 26, "petFill": "#ffffff", "petLine": "#ffffff",
        "petLineW": 0, "petColorMode": "one", "petKindColors": {}, "petLineFollow": false, "petGlow": true,
        "petGlowSize": 5, "petAmount": 4, "petSpeed": 1100, "bubbleX": 0, "bubbleY": 0, "bubbleBehind": false,
        "soundIdle": false, "headBack": false, "headBackSh": true, "olMode": "none", "olColor": "#ffffff",
        "olWidth": 3, "olAlpha": 1, "petArea": "all", "petCut": 0, "petTilt": 3, "petSway": 3,
        "bbTR": "", "bbBL": "", "bbBR": "", "partTop": "", "partTopBlink": "", "partTopSh": "",
        "partTop2": "", "partTop2Blink": "", "partTop2Sh": "", "partTop3": "", "partTop3Blink": "", "partTop3Sh": "",
        "rig": [], "partOrder": [], "rigCommon": null, "shiverHead": 0, "shiverBody": 0, "beatMotion": null,
        "keyMotion": null, "bubbleStyle": null, "bubbleStyles": [], "lineStyles": {}, "lineStyleDef": {},
        "fontName": "", "fontFile": ""
    }) {
        Value::Object(o) => o,
        _ => unreachable!(),
    }
}

/// `BUBBLE_DEFAULT`.
pub fn bubble_default() -> Obj {
    match json!({
        "preset": "dark", "bg": "#212121", "fg": "#e8e8e8", "line": "#e8e8e824", "radius": 16, "font": 14,
        "size": 100, "weight": 500, "shadow": true, "tail": true, "gap": 12, "align": "left", "family": "",
        "grad": false, "bg2": "#4a4a4a", "gdir": "d", "frame": "default", "lineW": 2, "lineC": "#e8e8e8",
        "cSize": 28, "cOver": "half", "cPop": true, "cLayer": "front", "skSlice": 24, "skW": 16,
        "skRep": "stretch", "cUse": true, "skUse": true, "shape": "box", "appear": "grow", "textFx": "none",
        "speed": 1, "split": false, "speedA": 1, "speedT": 1, "speedS": 1
    }) {
        Value::Object(o) => o,
        _ => unreachable!(),
    }
}

// --------------------------------------------------------------------------
// small helpers
// --------------------------------------------------------------------------

fn is_hex6(s: &str) -> bool {
    s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|c| c.is_ascii_hexdigit())
}
fn is_hex6or8(s: &str) -> bool {
    (s.len() == 7 || s.len() == 9) && s.starts_with('#') && s[1..].bytes().all(|c| c.is_ascii_hexdigit())
}
fn s_or(v: Option<&Value>) -> String {
    js::string_or_empty(v)
}
fn get_str<'a>(o: &'a Obj, k: &str) -> &'a str {
    o.get(k).and_then(Value::as_str).unwrap_or("")
}
fn strip_ctrl(s: &str) -> String {
    s.chars().filter(|c| !('\0'..='\u{1f}').contains(c)).collect()
}
fn r1(x: f64) -> f64 {
    js::round(10.0 * x) / 10.0
}
fn r100(x: f64) -> f64 {
    js::round(100.0 * x) / 100.0
}

/// `Object.keys(v)` for an object (or array indices), limited to `n`.
fn keys_of(v: Option<&Value>, n: usize) -> Vec<String> {
    match v {
        Some(Value::Object(o)) => o.keys().take(n).cloned().collect(),
        Some(Value::Array(a)) => (0..a.len().min(n)).map(|i| i.to_string()).collect(),
        Some(Value::String(s)) => (0..s.encode_utf16().count().min(n)).map(|i| i.to_string()).collect(),
        _ => vec![],
    }
}
fn member<'a>(v: Option<&'a Value>, k: &str) -> Option<&'a Value> {
    match v {
        Some(Value::Object(o)) => o.get(k),
        Some(Value::Array(a)) => k.parse::<usize>().ok().and_then(|i| a.get(i)),
        _ => None,
    }
}

// --------------------------------------------------------------------------
// sub-normalizers
// --------------------------------------------------------------------------

/// `BubbleFx.normMotion(src, out)`.
fn norm_motion(src: Option<&Value>, t: &mut Obj) {
    let a = |k: &str| member(src, k);
    let shape = a("shape").and_then(Value::as_str).filter(|s| BUBBLE_SHAPES.contains(s)).unwrap_or("box");
    t.insert("shape".into(), shape.into());
    let appear = a("appear").and_then(Value::as_str).filter(|s| BUBBLE_APPEAR.contains(s)).unwrap_or("grow");
    t.insert("appear".into(), appear.into());
    let fx = a("textFx").and_then(Value::as_str).filter(|s| TEXT_FX.contains(s)).unwrap_or("none");
    t.insert("textFx".into(), fx.into());
    let speed = r1(js::num_or(a("speed"), 0.3, 2.0, 1.0));
    t.insert("speed".into(), num(speed));
    t.insert("split".into(), js::is_true(a("split")).into());
    for k in ["speedA", "speedT", "speedS"] {
        t.insert(k.into(), num(r1(js::num_or(a(k), 0.3, 2.0, speed))));
    }
}

fn family_ok(f: &str) -> bool {
    f == "@file" || (!f.is_empty() && js::len16(f) <= 80 && !f.chars().any(|c| "\"'`;{}<>\\".contains(c)))
}

/// `normBubble`.
pub fn norm_bubble(e: Option<&Value>) -> Value {
    if !js::is_obj(e) {
        return Value::Null;
    }
    let g = |k: &str| member(e, k);
    let mut t = bubble_default();
    if let Some(p) = g("preset").and_then(Value::as_str) {
        if !p.is_empty() && p.len() <= 20 && p.bytes().all(|c| c.is_ascii_lowercase() || c == b'-') {
            t.insert("preset".into(), p.into());
        }
    }
    for k in ["bg", "fg", "line"] {
        let s = s_or(g(k));
        if is_hex6or8(&s) {
            t.insert(k.into(), s.to_lowercase().into());
        }
    }
    let r = |k: &str, lo: f64, hi: f64, d: f64| js::num_or(g(k), lo, hi, d);
    t.insert("radius".into(), num(r("radius", 0.0, 28.0, 16.0)));
    t.insert("font".into(), num(r("font", 11.0, 22.0, 14.0)));
    t.insert("size".into(), num(js::round(r("size", 80.0, 160.0, 100.0))));
    let w = js::number(g("weight"));
    t.insert("weight".into(), num(if [400.0, 500.0, 700.0].contains(&w) { w } else { 500.0 }));
    t.insert("shadow".into(), js::not_false(g("shadow")).into());
    t.insert("tail".into(), js::not_false(g("tail")).into());
    t.insert("gap".into(), num(r("gap", 0.0, 60.0, 12.0)));
    let al = g("align").and_then(Value::as_str).filter(|s| ["left", "center", "right"].contains(s)).unwrap_or("left");
    t.insert("align".into(), al.into());
    let fam = js::trim(&s_or(g("family"))).to_string();
    t.insert("family".into(), (if family_ok(&fam) { fam } else { String::new() }).into());
    t.insert("grad".into(), js::is_true(g("grad")).into());
    for k in ["bg2", "lineC"] {
        let s = s_or(g(k));
        if is_hex6(&s) {
            t.insert(k.into(), s.to_lowercase().into());
        }
    }
    let gd = g("gdir").and_then(Value::as_str).filter(|s| ["v", "h", "d"].contains(s)).unwrap_or("d");
    t.insert("gdir".into(), gd.into());
    let fr = g("frame").and_then(Value::as_str).filter(|s| BUBBLE_FRAMES.contains(s)).unwrap_or("default");
    t.insert("frame".into(), fr.into());
    t.insert("lineW".into(), num(r("lineW", 1.0, 8.0, 2.0)));
    t.insert("cSize".into(), num(r("cSize", 12.0, 80.0, 28.0)));
    let co = g("cOver").and_then(Value::as_str).filter(|s| ["out", "half", "in"].contains(s)).unwrap_or("half");
    t.insert("cOver".into(), co.into());
    t.insert("cPop".into(), js::not_false(g("cPop")).into());
    let cl = g("cLayer").and_then(Value::as_str).filter(|s| ["back", "mid", "front"].contains(s)).unwrap_or("front");
    t.insert("cLayer".into(), cl.into());
    t.insert("skSlice".into(), num(js::round(r("skSlice", 1.0, 200.0, 24.0))));
    t.insert("skW".into(), num(js::round(r("skW", 2.0, 80.0, 16.0))));
    t.insert("skRep".into(), (if g("skRep").and_then(Value::as_str) == Some("round") { "round" } else { "stretch" }).into());
    t.insert("cUse".into(), js::not_false(g("cUse")).into());
    t.insert("skUse".into(), js::not_false(g("skUse")).into());
    norm_motion(e, &mut t);
    Value::Object(t)
}

/// The partial override object `o` of a user bubble style.
fn norm_style_o(t: Option<&Value>) -> Value {
    let mut o = Obj::new();
    if !js::is_obj(t) {
        return Value::Object(o);
    }
    let g = |k: &str| member(t, k);
    let pick = |o: &mut Obj, k: &str, list: &[&str]| {
        if let Some(s) = g(k).and_then(Value::as_str).filter(|s| list.contains(s)) {
            o.insert(k.into(), s.into());
        }
    };
    pick(&mut o, "shape", &BUBBLE_SHAPES);
    pick(&mut o, "appear", &BUBBLE_APPEAR);
    pick(&mut o, "textFx", &TEXT_FX);
    for k in ["bg", "fg", "line", "bg2", "lineC"] {
        let s = s_or(g(k));
        if is_hex6or8(&s) {
            o.insert(k.into(), s.to_lowercase().into());
        }
    }
    let w = js::number(g("weight"));
    if [400.0, 500.0, 700.0].contains(&w) {
        o.insert("weight".into(), num(w));
    }
    for (k, lo, hi) in [
        ("radius", 0.0, 28.0),
        ("font", 11.0, 22.0),
        ("size", 80.0, 160.0),
        ("lineW", 1.0, 8.0),
        ("speed", 0.3, 2.0),
        ("speedA", 0.3, 2.0),
        ("speedT", 0.3, 2.0),
        ("speedS", 0.3, 2.0),
    ] {
        let v = g(k);
        if !matches!(v, None | Some(Value::Null)) && js::number(v).is_finite() {
            o.insert(k.into(), num(r1(js::num_or(v, lo, hi, lo))));
        }
    }
    for k in ["split", "grad"] {
        if let Some(b) = js::as_bool(g(k)) {
            o.insert(k.into(), b.into());
        }
    }
    pick(&mut o, "gdir", &["v", "h", "d"]);
    pick(&mut o, "frame", &BUBBLE_FRAMES);
    for k in ["tail", "shadow", "cUse", "cPop", "skUse"] {
        if let Some(b) = js::as_bool(g(k)) {
            o.insert(k.into(), b.into());
        }
    }
    for (k, lo, hi) in [("cSize", 12.0, 80.0), ("skSlice", 1.0, 200.0), ("skW", 2.0, 80.0)] {
        let v = g(k);
        if !matches!(v, None | Some(Value::Null)) && js::number(v).is_finite() {
            o.insert(k.into(), num(js::round(js::num_or(v, lo, hi, lo))));
        }
    }
    pick(&mut o, "cOver", &["out", "half", "in"]);
    pick(&mut o, "cLayer", &["back", "mid", "front"]);
    pick(&mut o, "skRep", &["stretch", "round"]);
    pick(&mut o, "align", &["left", "center", "right"]);
    let fam = js::trim(&s_or(g("family"))).to_string();
    if family_ok(&fam) {
        o.insert("family".into(), fam.into());
    }
    if let Some(p) = g("preset").and_then(Value::as_str) {
        if !p.is_empty() && p.len() <= 20 && p.bytes().all(|c| c.is_ascii_lowercase() || c == b'-') {
            o.insert("preset".into(), p.into());
        }
    }
    Value::Object(o)
}

/// `BubbleFx.normStyles`.
pub fn norm_styles(v: Option<&Value>) -> Vec<Value> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for e in v.and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]) {
        if !js::is_obj(Some(e)) || out.len() >= 24 {
            continue;
        }
        let id = s_or(member(Some(e), "id"));
        let ok = id.strip_prefix("u_").is_some_and(|r| r.len() >= 2 && r.len() <= 16 && r.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()));
        if !ok || !seen.insert(id.clone()) {
            continue;
        }
        let name: String = s_or(member(Some(e), "name")).chars().filter(|c| !"{}\n\r".contains(*c)).collect();
        let name = js::slice16(js::trim(&name), 20);
        let name = if name.is_empty() { "스타일".to_string() } else { name };
        out.push(json!({"id": id, "name": name, "o": norm_style_o(member(Some(e), "o"))}));
    }
    out
}

/// `Motion.norm(src, kind, legacy)`.
fn norm_react_motion(a: Option<&Value>, key: bool, legacy: Option<(&Value, Option<&Value>)>) -> Value {
    const STYLES: [&str; 4] = ["nod", "bob", "press", "custom"];
    let mut c = if key {
        json!({"style": "bob", "amp": 1, "dy": -2.4, "rot": 0, "alt": false, "dur": 160, "blinkEvery": 0, "fast": "cap", "gap": 200})
    } else {
        json!({"style": "nod", "amp": 1, "dy": 3.2, "rot": 2.6, "alt": true, "dur": 0, "blinkEvery": 0})
    };
    let c = c.as_object_mut().unwrap();
    let u = |k: &str| if js::is_obj(a) { member(a, k) } else { None };
    let cur = |c: &Obj, k: &str| c.get(k).and_then(Value::as_f64).unwrap_or(0.0);
    if !js::truthy_opt(a) {
        if let Some((style, amp)) = legacy {
            if let Some(s) = style.as_str().filter(|s| STYLES.contains(s)) {
                c.insert("style".into(), s.into());
            }
            let d = cur(c, "amp");
            c.insert("amp".into(), num(js::num_or(amp, 0.2, 3.0, d)));
        }
    }
    if let Some(s) = u("style").and_then(Value::as_str).filter(|s| STYLES.contains(s)) {
        c.insert("style".into(), s.into());
    }
    for (k, lo, hi) in [("amp", 0.2, 3.0), ("dy", -16.0, 16.0), ("rot", 0.0, 15.0)] {
        let d = cur(c, k);
        c.insert(k.into(), num(js::num_or(u(k), lo, hi, d)));
    }
    match u("alt") {
        None | Some(Value::Null) => {}
        Some(x) => {
            c.insert("alt".into(), js::truthy(x).into());
        }
    }
    let d = cur(c, "dur");
    c.insert("dur".into(), num(js::num_or(u("dur"), 0.0, 800.0, d)));
    let be_def = if js::truthy_opt(u("blink")) { 1.0 } else { cur(c, "blinkEvery") };
    c.insert("blinkEvery".into(), num(js::round(js::num_or(u("blinkEvery"), 0.0, 10.0, be_def))));
    c.shift_remove("blink");
    if key {
        if let Some(f) = u("fast").and_then(Value::as_str).filter(|s| ["cap", "loop", "all"].contains(s)) {
            c.insert("fast".into(), f.into());
        }
        let d = cur(c, "gap");
        c.insert("gap".into(), num(js::num_or(u("gap"), 60.0, 800.0, d)));
    } else {
        c.shift_remove("fast");
        c.shift_remove("gap");
    }
    Value::Object(c.clone())
}

fn norm_author(v: Option<&Value>) -> Value {
    let empty = Obj::new();
    let t = match v {
        Some(Value::Object(o)) => o,
        _ => &empty,
    };
    let clean = |x: Option<&Value>, n: usize| {
        let s = js::string_nullish(x);
        let s: String = s.chars().map(|c| if ('\0'..='\u{1f}').contains(&c) || c == '\u{7f}' || c == '<' || c == '>' { ' ' } else { c }).collect();
        let mut out = String::new();
        let mut ws = false;
        for c in s.chars() {
            if js::is_js_ws(c) {
                if !ws {
                    out.push(' ');
                }
                ws = true;
            } else {
                out.push(c);
                ws = false;
            }
        }
        js::slice16(js::trim(&out), n)
    };
    let mut n = Obj::new();
    n.insert("name".into(), clean(t.get("name"), 40).into());
    n.insert("link".into(), crate::wordcheck::link_ok(t.get("link")).into());
    n.insert("memo".into(), clean(t.get("memo"), 100).into());
    n.insert("warnEtc".into(), clean(t.get("warnEtc"), 40).into());
    let mut warn: Vec<Value> = Vec::new();
    for w in t.get("warn").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]) {
        if let Some(s) = w.as_str() {
            if AUTHOR_WARN.contains(&s) && !warn.iter().any(|x| x == w) {
                warn.push(w.clone());
            }
        }
    }
    n.insert("warn".into(), Value::Array(warn));
    for k in AUTHOR_TERMS {
        let v = t.get(k).and_then(Value::as_str).filter(|s| *s == "yes" || *s == "no").unwrap_or("");
        n.insert(k.into(), v.into());
    }
    Value::Object(n)
}

fn norm_outline(e: &mut Obj) {
    let t = |v: Option<&Value>, lo: f64, hi: f64, d: f64| {
        let ok = !matches!(v, None | Some(Value::Null)) && v != Some(&Value::String(String::new()));
        if ok && js::number(v).is_finite() { js::clamp(js::number(v), lo, hi) } else { d }
    };
    let mode = e.get("olMode").and_then(Value::as_str).filter(|s| ["none", "line", "glow"].contains(s)).unwrap_or("none").to_string();
    let col = s_or(e.get("olColor"));
    let col = if is_hex6(&col) { col.to_lowercase() } else { "#ffffff".into() };
    let w = js::round(2.0 * t(e.get("olWidth"), 1.0, 12.0, 3.0)) / 2.0;
    let a = r100(t(e.get("olAlpha"), 0.1, 1.0, 1.0));
    e.insert("olMode".into(), mode.into());
    e.insert("olColor".into(), col.into());
    e.insert("olWidth".into(), num(w));
    e.insert("olAlpha".into(), num(a));
}

/// `normPart(e, prefix)` for the head-top dolls.
fn norm_top_part(e: &mut Obj, p: &str) {
    enum D {
        B(bool),
        N(f64, Option<(f64, f64)>),
        S(&'static str),
    }
    let defs: [(&str, D); 23] = [
        ("On", D::B(true)),
        ("Name", D::S("")),
        ("Size", D::N(100.0, Some((30.0, 200.0)))),
        ("X", D::N(0.0, Some((-200.0, 200.0)))),
        ("Y", D::N(0.0, Some((-150.0, 150.0)))),
        ("Hop", D::N(14.0, Some((0.0, 60.0)))),
        ("Soft", D::N(30.0, Some((0.0, 60.0)))),
        ("Squish", D::N(35.0, Some((0.0, 50.0)))),
        ("Every", D::N(1600.0, Some((0.0, 1e4)))),
        ("Press", D::B(true)),
        ("When", D::S("down")),
        ("Beat", D::B(true)),
        ("Type", D::B(false)),
        ("ShOn", D::B(true)),
        ("ShShape", D::S("oval")),
        ("ShColor", D::S("#000000")),
        ("ShAlpha", D::N(0.3, Some((0.0, 1.0)))),
        ("ShSize", D::N(100.0, Some((20.0, 200.0)))),
        ("ShBlur", D::N(3.0, Some((0.0, 20.0)))),
        ("ShY", D::N(0.0, Some((-60.0, 60.0)))),
        ("ShFloat", D::B(true)),
        ("Protected", D::B(false)),
        ("Locked", D::B(false)),
    ];
    let mut r: Vec<(&str, Value)> = Vec::new();
    for (k, d) in defs.iter() {
        let o = e.get(&format!("{p}{k}"));
        let v = match d {
            D::B(b) => match o {
                None | Some(Value::Null) => Value::Bool(*b),
                Some(x) => Value::Bool(*x == Value::Bool(true)),
            },
            D::N(n, rg) => {
                let f = js::parse_float(o);
                if f.is_finite() { num(rg.map(|(lo, hi)| f.max(lo).min(hi)).unwrap_or(f)) } else { num(*n) }
            }
            D::S(s) => match o {
                None | Some(Value::Null) => Value::String(s.to_string()),
                Some(x) => Value::String(js::string(x)),
            },
        };
        r.push((k, v));
    }
    let get = |r: &Vec<(&str, Value)>, k: &str| r.iter().find(|x| x.0 == k).unwrap().1.clone();
    let set = |r: &mut Vec<(&str, Value)>, k: &str, v: Value| r.iter_mut().find(|x| x.0 == k).unwrap().1 = v;
    if !["oval", "dot", "soft", "png"].contains(&get(&r, "ShShape").as_str().unwrap_or("")) {
        set(&mut r, "ShShape", "oval".into());
    }
    if get(&r, "When").as_str() != Some("up") {
        set(&mut r, "When", "down".into());
    }
    if !is_hex6(get(&r, "ShColor").as_str().unwrap_or("")) {
        set(&mut r, "ShColor", "#000000".into());
    }
    let name = js::slice16(&strip_ctrl(get(&r, "Name").as_str().unwrap_or("")), 40);
    set(&mut r, "Name", name.into());
    let locked = get(&r, "Protected") == Value::Bool(true) && get(&r, "Locked") == Value::Bool(true);
    set(&mut r, "Locked", locked.into());
    for (k, v) in r {
        e.insert(format!("{p}{k}"), v);
    }
}

fn norm_pet(e: &mut Obj) {
    let t = |v: Option<&Value>, lo: f64, hi: f64, d: f64| {
        let n = js::parse_float(v);
        if n.is_finite() { n.max(lo).min(hi) } else { d }
    };
    let col = |v: Option<&Value>, d: &str| {
        let s = s_or(v);
        if is_hex6(&s) { s.to_lowercase() } else { d.to_string() }
    };
    let pet_on = js::is_true(e.get("petOn"));
    e.insert("petOn".into(), pet_on.into());
    let kinds = match e.get("petKinds").and_then(Value::as_array) {
        Some(a) => {
            let mut out: Vec<Value> = Vec::new();
            for k in a {
                if k.as_str().is_some_and(|s| PET_KINDS.contains(&s)) && !out.contains(k) {
                    out.push(k.clone());
                }
            }
            Value::Array(out)
        }
        None => json!(["heart"]),
    };
    e.insert("petKinds".into(), kinds);
    let fixed = e.get("petSizeMode").and_then(Value::as_str) == Some("fixed");
    e.insert("petSizeMode".into(), (if fixed { "fixed" } else { "random" }).into());
    let v = t(e.get("petSize"), 12.0, 60.0, 26.0);
    e.insert("petSize".into(), num(v));
    let ss = if js::number(e.get("startSize")) > 0.0 { t(e.get("startSize"), 60.0, 600.0, 0.0) } else { 0.0 };
    e.insert("startSize".into(), num(ss));
    let v = col(e.get("petFill"), "#ffffff");
    e.insert("petFill".into(), v.into());
    let v = col(e.get("petLine"), "#ffffff");
    e.insert("petLine".into(), v.into());
    let lw = t(e.get("petLineW"), 0.0, 6.0, 0.0);
    e.insert("petLineW".into(), num(lw));
    let cm = e.get("petColorMode").and_then(Value::as_str).filter(|s| ["one", "each", "candy", "rainbow"].contains(s)).unwrap_or("one").to_string();
    e.insert("petColorMode".into(), cm.into());
    let mut kc = Obj::new();
    if js::is_obj(e.get("petKindColors")) {
        for k in ["heart", "note", "anger", "sweat", "sparkle", "sleepy"] {
            let s = s_or(member(e.get("petKindColors"), k));
            if is_hex6(&s) {
                kc.insert(k.into(), s.to_lowercase().into());
            }
        }
    }
    e.insert("petKindColors".into(), Value::Object(kc));
    let v = js::is_true(e.get("petLineFollow"));
    e.insert("petLineFollow".into(), v.into());
    let glow = js::not_false(e.get("petGlow"));
    e.insert("petGlow".into(), glow.into());
    let edge_ok = e.get("petEdge").and_then(Value::as_str).is_some_and(|s| ["glow", "line", "none"].contains(&s));
    if !edge_ok {
        let edge = if glow { "glow" } else if lw > 0.0 { "line" } else { "none" };
        e.insert("petEdge".into(), edge.into());
    }
    if e.get("petEdge").and_then(Value::as_str) == Some("line") && lw < 1.0 {
        e.insert("petLineW".into(), num(2.0));
    }
    let v = t(e.get("petGlowSize"), 1.0, 12.0, 5.0);
    e.insert("petGlowSize".into(), num(v));
    let v = js::round(t(e.get("petAmount"), 1.0, 10.0, 4.0));
    e.insert("petAmount".into(), num(v));
    let v = t(e.get("petSpeed"), 400.0, 2400.0, 1100.0);
    e.insert("petSpeed".into(), num(v));
    let v = t(e.get("petTilt"), 0.0, 10.0, 3.0);
    e.insert("petTilt".into(), num(v));
    let head = e.get("petArea").and_then(Value::as_str) == Some("head");
    e.insert("petArea".into(), (if head { "head" } else { "all" }).into());
    let mut cut = js::round(t(e.get("petCut"), 0.0, 100.0, 0.0));
    if cut > 0.0 && cut < 10.0 {
        cut = 10.0;
    }
    e.insert("petCut".into(), num(cut));
    let v = t(e.get("petSway"), 0.0, 10.0, 3.0);
    e.insert("petSway".into(), num(v));
}

fn off_num(v: Option<&Value>) -> f64 {
    let t = js::round(js::number(v));
    if t.is_finite() { t.clamp(-400.0, 400.0) } else { 0.0 }
}

const RANGE: [(&str, f64, f64); 13] = [
    ("bubbleX", -80.0, 80.0),
    ("bubbleY", -60.0, 60.0),
    ("depth", 0.0, 40.0),
    ("hold", 30.0, 600.0),
    ("squash", 0.0, 20.0),
    ("bubbleMs", 300.0, 6e3),
    ("volume", 0.0, 1.0),
    ("idleMs", 0.0, 864e5),
    ("breathMs", 1200.0, 8e3),
    ("breathAmp", 0.0, 40.0),
    ("blinkMs", 0.0, 6e4),
    ("soundPitch", 0.0, 30.0),
    ("reactAmp", 0.2, 3.0),
];

fn clamp_numbers(e: &mut Obj, defaults: &Obj) {
    let prot = js::is_true(e.get("protected"));
    e.insert("protected".into(), prot.into());
    let locked = prot && js::is_true(e.get("locked"));
    e.insert("locked".into(), locked.into());
    let edit_locked = prot && js::is_true(e.get("editLocked"));
    e.insert("editLocked".into(), edit_locked.into());
    if edit_locked {
        let base_in = e.get("editBase").filter(|v| js::is_obj(Some(v))).cloned().unwrap_or(json!({}));
        let sty_in = e.get("editSty").filter(|v| js::is_obj(Some(v))).cloned().unwrap_or(json!({}));
        let mut base = Obj::new();
        let mut sty = Obj::new();
        for k in LINE_KEYS {
            let n: Vec<Value> = member(Some(&base_in), k)
                .and_then(Value::as_array)
                .map(|a| a.iter().map(|x| js::string_or_empty(Some(x))).filter(|s| !js::trim(s).is_empty()).map(Value::String).collect())
                .unwrap_or_default();
            let o: Vec<Value> = member(Some(&sty_in), k)
                .and_then(Value::as_array)
                .map(|a| a.iter().take(n.len()).map(|x| Value::String(js::slice16(&js::string_or_empty(Some(x)), 40))).collect())
                .unwrap_or_default();
            if !n.is_empty() {
                base.insert(k.into(), Value::Array(n));
            }
            if o.iter().any(|x| x.as_str().is_some_and(|s| !s.is_empty())) {
                sty.insert(k.into(), Value::Array(o));
            }
        }
        e.insert("editBase".into(), Value::Object(base));
        e.insert("editSty".into(), Value::Object(sty));
    } else {
        e.shift_remove("editBase");
        e.shift_remove("editSty");
    }
    let author = norm_author(e.get("author"));
    let has_name = author["name"].as_str().is_some_and(|s| !s.is_empty());
    e.insert("author".into(), author);
    let al = js::is_true(e.get("authorLocked")) && has_name;
    e.insert("authorLocked".into(), al.into());
    // Legacy shared-shadow fields.
    if e.get("shadowHead") == Some(&Value::Bool(false)) {
        e.insert("neckOn".into(), false.into());
    }
    if let Some(v) = e.get("shadowDepth").filter(|v| !v.is_null()).cloned() {
        e.insert("neckDepth".into(), v.clone());
        e.insert("floorDepth".into(), v);
    }
    if let Some(v) = e.get("shadowColor").filter(|v| js::truthy(v)).cloned() {
        e.insert("neckColor".into(), v.clone());
        e.insert("floorColor".into(), v);
    }
    if let Some(v) = e.get("shadowAlpha").filter(|v| !v.is_null()).cloned() {
        e.insert("floorAlpha".into(), v);
    }
    for k in ["shadowHead", "shadowDepth", "shadowColor", "shadowAlpha"] {
        e.shift_remove(k);
    }
    let col = |v: Option<&Value>| {
        let s = s_or(v);
        if is_hex6(&s) { v.cloned().unwrap() } else { Value::String("#000000".into()) }
    };
    let alpha = |v: Option<&Value>, d: f64| {
        let x = match v {
            None | Some(Value::Null) => d,
            Some(x) => {
                let n = js::number(Some(x));
                if n.is_nan() || n == 0.0 { 0.0 } else { n }
            }
        };
        num(x.clamp(0.0, 1.0))
    };
    let depth = |v: Option<&Value>| {
        let x = match v {
            None | Some(Value::Null) => 6.0,
            Some(x) => {
                let n = js::number(Some(x));
                if n.is_nan() || n == 0.0 { 0.0 } else { n }
            }
        };
        num(x.clamp(0.0, 24.0))
    };
    let v = js::not_false(e.get("neckOn"));
    e.insert("neckOn".into(), v.into());
    let v = js::not_false(e.get("floorOn"));
    e.insert("floorOn".into(), v.into());
    let v = depth(e.get("neckDepth"));
    e.insert("neckDepth".into(), v);
    let v = depth(e.get("floorDepth"));
    e.insert("floorDepth".into(), v);
    let v = col(e.get("neckColor"));
    e.insert("neckColor".into(), v);
    let v = col(e.get("floorColor"));
    e.insert("floorColor".into(), v);
    let v = alpha(e.get("neckAlpha"), 0.3);
    e.insert("neckAlpha".into(), v);
    let v = alpha(e.get("floorAlpha"), 0.34);
    e.insert("floorAlpha".into(), v);
    norm_outline(e);
    for p in TOP_PREFIXES {
        norm_top_part(e, p);
    }
    let rig_list = rig::norm_list(e.get("rig"));
    e.insert("rig".into(), Value::Array(rig_list.clone()));
    let common = rig::norm_common(e.get("rigCommon"));
    e.insert("rigCommon".into(), common);
    norm_pet(e);
    for k in rig::LAYER_KEYS {
        let pk = format!("{k}Pos");
        if !e.get(&pk).and_then(Value::as_str).is_some_and(|s| ["front", "behindHead", "behindBody"].contains(&s)) {
            e.shift_remove(&pk);
        }
        let mk = format!("{k}Move");
        if !e.get(&mk).and_then(Value::as_str).is_some_and(|s| ["head", "fixed"].contains(&s)) {
            e.shift_remove(&mk);
        }
        for r in ["X", "Y"] {
            let kk = format!("{k}{r}");
            let i = off_num(e.get(&kk));
            if i != 0.0 {
                e.insert(kk, num(i));
            } else {
                e.shift_remove(&kk);
            }
        }
    }
    let layers = rig::layer_keys(e);
    let order = rig::norm_order(e.get("partOrder"), &rig_list, Some(&layers));
    {
        let t = order.iter().position(|x| x == "body").map(|x| x as isize).unwrap_or(-1);
        let r = order.iter().position(|x| x == "head").map(|x| x as isize).unwrap_or(-1);
        for l in &layers {
            if let Some(n) = order.iter().position(|x| *x == format!("L:{}", l.key)) {
                let n = n as isize;
                let pos = if n < t { "behindBody" } else if n < r { "behindHead" } else { "front" };
                e.insert(format!("{}Pos", l.key), pos.into());
            }
        }
    }
    e.insert("partOrder".into(), Value::Array(order.into_iter().map(Value::String).collect()));
    for k in ["shiverHead", "shiverBody"] {
        let n = js::number(e.get(k));
        let n = if n.is_nan() || n == 0.0 { 0.0 } else { n };
        e.insert(k.into(), num(n.clamp(0.0, 6.0)));
    }
    for (k, lo, hi) in RANGE {
        let r = js::parse_float(e.get(k));
        let v = if r.is_finite() { num(r.max(lo).min(hi)) } else { defaults[k].clone() };
        e.insert(k.into(), v);
    }
}

fn norm_line_sound(v: Option<&Value>) -> Value {
    let Some(Value::Object(o)) = v else { return Value::Null };
    let f = s_or(o.get("f"));
    if !line_sound_name_ok(&f) {
        return Value::Null;
    }
    let a = r100(js::num_or(o.get("a"), 0.0, 600.0, 0.0));
    let mut b = r100(js::num_or(o.get("b"), 0.0, 600.0, 0.0));
    if b != 0.0 && b <= a {
        b = 0.0;
    }
    json!({"f": f, "a": num(a), "b": num(b), "v": num(r100(js::num_or(o.get("v"), 0.0, 2.0, 1.0)))})
}

fn sound_name(f: &str, prefix: &str) -> bool {
    let Some(rest) = f.strip_prefix(prefix) else { return false };
    let Some((id, ext)) = rest.split_once('.') else { return false };
    (6..=16).contains(&id.len())
        && id.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && ["wav", "mp3", "ogg", "m4a"].contains(&ext)
}
pub fn line_sound_name_ok(f: &str) -> bool {
    sound_name(f, "lsnd_")
}
pub fn click_sound_name_ok(f: &str) -> bool {
    sound_name(f, "csnd_")
}

fn is_group_key(k: &str) -> bool {
    // ^sp_g\d{1,6}_(before|after)$
    let Some(r) = k.strip_prefix("sp_g") else { return false };
    let (d, s) = match (r.strip_suffix("_before"), r.strip_suffix("_after")) {
        (Some(d), _) => (d, true),
        (_, Some(d)) => (d, true),
        _ => ("", false),
    };
    s && (1..=6).contains(&d.len()) && d.bytes().all(|c| c.is_ascii_digit())
}

fn bad_slot_path(r: &str) -> bool {
    let lower = r.to_ascii_lowercase();
    if lower.starts_with("http:") || lower.starts_with("https:") || lower.starts_with("data:") {
        return false;
    }
    let scheme = r.find(':').is_some_and(|i| i > 0 && r[..i].bytes().all(|c| c.is_ascii_alphabetic()));
    r.contains(['\\', '/']) || r.contains("..") || scheme
}

/// `characters.normalize(raw)`.
pub fn normalize(raw: Option<&Value>) -> Obj {
    let defaults = default_char();
    let mut t = defaults.clone();
    if let Some(Value::Object(o)) = raw {
        for (k, v) in o {
            t.insert(k.clone(), v.clone());
        }
    }
    clamp_numbers(&mut t, &defaults);
    for k in ["name", "head1", "head2", "body"] {
        let s = js::trim(&s_or(t.get(k))).to_string();
        let v = if s.is_empty() { defaults[k].clone() } else { Value::String(s) };
        t.insert(k.into(), v);
    }
    for k in optional_slots() {
        let s = js::trim(&s_or(t.get(&k))).to_string();
        t.insert(k, s.into());
    }
    for k in all_slots() {
        let r = get_str(&t, &k).to_string();
        if !r.is_empty() && bad_slot_path(&r) {
            let d = defaults.get(&k).cloned().filter(js::truthy).unwrap_or(Value::String(String::new()));
            t.insert(k, d);
        }
    }
    for k in fixed_img() {
        let v = get_str(&t, &k).to_string();
        if !v.is_empty() {
            let ok = v.strip_prefix(k.as_str()).is_some_and(|r| [".png", ".gif", ".bcp"].contains(&r));
            if !ok {
                t.insert(k, "".into());
            }
        }
    }
    let styles = norm_styles(t.get("bubbleStyles"));
    let style_ok = |id: &str| STYLE_PRESET_IDS.contains(&id) || styles.iter().any(|s| s["id"].as_str() == Some(id));
    t.insert("bubbleStyles".into(), Value::Array(styles.clone()));

    let line_styles_in = t.get("lineStyles").filter(|v| js::is_obj(Some(v))).cloned().unwrap_or(json!({}));
    let line_sounds_in = t.get("lineSounds").filter(|v| js::is_obj(Some(v))).cloned().unwrap_or(json!({}));
    let group_keys: Vec<String> = t.keys().filter(|k| is_group_key(k)).take(48).cloned().collect();
    let drop: Vec<String> = t.keys().filter(|k| k.starts_with("sp_g") && !group_keys.contains(k)).cloned().collect();
    for k in drop {
        t.shift_remove(&k);
    }
    {
        let e = t.get("groupNames").filter(|v| js::is_obj(Some(v))).cloned().unwrap_or(json!({}));
        let mut r = Obj::new();
        for k in keys_of(Some(&e), usize::MAX)
            .into_iter()
            .filter(|k| k.strip_prefix('g').is_some_and(|d| (1..=6).contains(&d.len()) && d.bytes().all(|c| c.is_ascii_digit())))
            .take(24)
        {
            let v = js::slice16(&strip_ctrl(&s_or(member(Some(&e), &k))), 20);
            r.insert(k, v.into());
        }
        t.insert("groupNames".into(), Value::Object(r));
    }
    let mut n = Obj::new();
    let mut s = Obj::new();
    let all_keys: Vec<String> = LINE_KEYS.iter().map(|s| s.to_string()).chain(group_keys.iter().cloned()).collect();
    for e in &all_keys {
        let a: Vec<String> = t.get(e).and_then(Value::as_array).map(|a| a.iter().map(|x| s_or(Some(x))).collect()).unwrap_or_default();
        let st_in = member(Some(&line_styles_in), e);
        let l: Vec<String> = (0..a.len())
            .map(|o| {
                let x = match st_in {
                    Some(Value::Array(arr)) => s_or(arr.get(o)),
                    _ => String::new(),
                };
                if x.is_empty() || !style_ok(&x) { String::new() } else { x }
            })
            .collect();
        let c: Vec<bool> = a.iter().map(|x| !js::trim(x).is_empty()).collect();
        let kept: Vec<Value> = a.iter().zip(&c).filter(|(_, k)| **k).map(|(x, _)| Value::String(x.clone())).collect();
        t.insert(e.clone(), Value::Array(kept));
        let d: Vec<String> = l.into_iter().zip(&c).filter(|(_, k)| **k).map(|(x, _)| x).collect();
        if d.iter().any(|x| !x.is_empty()) {
            n.insert(e.clone(), Value::Array(d.into_iter().map(Value::String).collect()));
        }
        if LINE_SOUND_KEYS.contains(&e.as_str()) {
            let src = member(Some(&line_sounds_in), e).and_then(Value::as_array).cloned().unwrap_or_default();
            let r: Vec<Value> = (0..a.len()).map(|i| norm_line_sound(src.get(i))).zip(&c).filter(|(_, k)| **k).map(|(x, _)| x).collect();
            if r.iter().any(|x| !x.is_null()) {
                s.insert(e.clone(), Value::Array(r));
            }
        }
    }
    t.insert("lineStyles".into(), Value::Object(n));
    {
        let e = t.get("lineStyleDef").filter(|v| js::is_obj(Some(v))).cloned().unwrap_or(json!({}));
        let mut i = Obj::new();
        for k in &all_keys {
            let v = s_or(member(Some(&e), k));
            if !v.is_empty() && style_ok(&v) {
                i.insert(k.clone(), v.into());
            }
        }
        t.insert("lineStyleDef".into(), Value::Object(i));
    }
    t.insert("lineSounds".into(), Value::Object(s));
    let v = js::not_false(t.get("lineSoundOn"));
    t.insert("lineSoundOn".into(), v.into());
    let lsv = js::number(t.get("lineSoundVol"));
    t.insert("lineSoundVol".into(), num(r100((if lsv.is_finite() { lsv } else { 1.0 }).clamp(0.0, 2.0))));
    let v = js::is_true(t.get("dragOn"));
    t.insert("dragOn".into(), v.into());
    let int_clamp = |t: &Obj, k: &str, lo: f64, hi: f64, d: f64| {
        let n = js::number(t.get(k));
        num(js::round((if n.is_finite() { n } else { d }).clamp(lo, hi)))
    };
    let v = int_clamp(&t, "dragSwing", 0.0, 200.0, 100.0);
    t.insert("dragSwing".into(), v);
    let v = int_clamp(&t, "dragBodyY", -120.0, 120.0, 0.0);
    t.insert("dragBodyY".into(), v);
    let list = |v: Option<&Value>| -> Vec<Value> {
        v.and_then(Value::as_array)
            .map(|a| a.iter().filter(|x| x.as_str().is_some_and(|s| js::len16(s) < 40)).take(64).cloned().collect())
            .unwrap_or_default()
    };
    let lh = list(t.get("liftHide"));
    t.insert("liftHide".into(), Value::Array(lh.clone()));
    let v = list(t.get("liftStill"));
    t.insert("liftStill".into(), Value::Array(v));
    let mut d = Obj::new();
    if js::is_obj(t.get("liftAmt")) {
        for k in keys_of(t.get("liftAmt"), 64) {
            let r = js::number(member(t.get("liftAmt"), &k));
            if js::len16(&k) < 40 && r.is_finite() {
                d.insert(k, num(js::round(r.clamp(0.0, 100.0))));
            }
        }
    }
    t.insert("liftAmt".into(), Value::Object(d));
    let v = list(t.get("liftSad"));
    t.insert("liftSad".into(), Value::Array(v));
    let lo: Vec<Value> = list(t.get("liftOnly")).into_iter().filter(|x| !lh.contains(x)).collect();
    t.insert("liftOnly".into(), Value::Array(lo));
    let v = int_clamp(&t, "dropSquish", 0.0, 200.0, 100.0);
    t.insert("dropSquish".into(), v);
    let v = int_clamp(&t, "dropWobble", 0.0, 200.0, 100.0);
    t.insert("dropWobble".into(), v);
    let v = js::not_false(t.get("liftShadow"));
    t.insert("liftShadow".into(), v.into());
    let v = int_clamp(&t, "liftShadowY", -120.0, 120.0, 0.0);
    t.insert("liftShadowY".into(), v);
    let v = js::not_false(t.get("headBackSh"));
    t.insert("headBackSh".into(), v.into());
    let v = int_clamp(&t, "patLineGap", 3.0, 60.0, 8.0);
    t.insert("patLineGap".into(), v);
    {
        let n = js::number(t.get("dragBodyS"));
        let n = if n.is_finite() && n > 0.0 { n } else { 100.0 };
        t.insert("dragBodyS".into(), num(js::round(n.clamp(50.0, 200.0))));
    }
    let mut f = Obj::new();
    if js::is_obj(t.get("liftAux")) {
        for k in keys_of(t.get("liftAux"), 64) {
            let r = member(t.get("liftAux"), &k);
            if js::len16(&k) >= 40 || !js::truthy_opt(r) || !js::is_obj(r) {
                continue;
            }
            let mut i = Obj::new();
            for e in ["drop", "spd", "fol"] {
                let x = js::number(member(r, e));
                if x.is_finite() {
                    i.insert(e.into(), num(js::round(x.clamp(0.0, 100.0))));
                }
            }
            if !i.is_empty() {
                f.insert(k, Value::Object(i));
            }
        }
    }
    t.insert("liftAux".into(), Value::Object(f));
    for k in ["sound", "noRepeat", "breathe", "bubble"] {
        let v = js::truthy_opt(t.get(k));
        t.insert(k.into(), v.into());
    }
    let v = js::is_true(t.get("inOrder"));
    t.insert("inOrder".into(), v.into());
    if !t.get("soundType").and_then(Value::as_str).is_some_and(|s| SOUND_TYPES.contains(&s)) {
        t.insert("soundType".into(), "click".into());
    }
    if !t.get("reactStyle").and_then(Value::as_str).is_some_and(|s| REACT_STYLES.contains(&s)) {
        t.insert("reactStyle".into(), "nod".into());
    }
    {
        let sf = s_or(t.get("soundFile"));
        let ok = sf
            .split_once('.')
            .is_some_and(|(a, b)| a == "sound" && ["wav", "mp3", "ogg", "m4a"].contains(&b.to_ascii_lowercase().as_str()));
        let v = if ok { t["soundFile"].clone() } else { Value::String(String::new()) };
        t.insert("soundFile".into(), v);
    }
    {
        let more = match t.get("soundMore").and_then(Value::as_array) {
            Some(a) => {
                let mut out: Vec<Value> = Vec::new();
                for x in a {
                    let s = js::string(x);
                    if click_sound_name_ok(&s) && !out.iter().any(|y| y.as_str() == Some(&s)) {
                        out.push(Value::String(s));
                    }
                }
                out.truncate(4);
                out
            }
            None => vec![],
        };
        t.insert("soundMore".into(), Value::Array(more));
    }
    if get_str(&t, "soundType") == "custom" && get_str(&t, "soundFile").is_empty() {
        t.insert("soundType".into(), "click".into());
    }
    let fname = js::slice16(&s_or(t.get("fontName")), 60);
    t.insert("fontName".into(), fname.into());
    {
        let ff = s_or(t.get("fontFile"));
        let ok = ff.split_once('.').is_some_and(|(a, b)| {
            a.eq_ignore_ascii_case("font") && ["ttf", "otf", "woff", "woff2"].contains(&b.to_ascii_lowercase().as_str())
        });
        let v = if ok { t["fontFile"].clone() } else { Value::String(String::new()) };
        t.insert("fontFile".into(), v);
    }
    let raw_get = |k: &str| member(raw, k);
    let legacy = if js::truthy_opt(raw_get("reactStyle")) { Some((raw_get("reactStyle").unwrap(), raw_get("reactAmp"))) } else { None };
    t.insert("beatMotion".into(), norm_react_motion(raw_get("beatMotion"), false, legacy));
    t.insert("keyMotion".into(), norm_react_motion(raw_get("keyMotion"), true, legacy));
    let mut bs = norm_bubble(t.get("bubbleStyle"));
    if let Value::Object(b) = &mut bs {
        if b.get("family").and_then(Value::as_str) == Some("@file") && get_str(&t, "fontFile").is_empty() {
            b.insert("family".into(), "".into());
        }
    }
    t.insert("bubbleStyle".into(), bs);
    t
}

/// A character id is a folder name: letters, digits, `_` and `-` only.
pub fn safe_id(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '-')
}
