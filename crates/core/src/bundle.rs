// SPDX-License-Identifier: GPL-3.0-or-later
//! Character bundles (`.cvclk`) and part bundles (`.cvpart`): export from and
//! import into a [`Store`], following BUG Clicker's exporter/importer/parts.
//!
//! Protection rules honoured on import:
//! * Characters received in a container are stored *protected*: their images
//!   are sealed at rest (`.bcp`) and the app never offers to save them out.
//! * If the sender locked the file, the character cannot be re-exported.
//! * If the sender set an edit lock, the original lines stay fixed.
//! * The creator regains full control with their password, or automatically
//!   on the machine that exported the file.

use crate::js::{self, Obj};
use crate::model::{self, LINE_KEYS, LINE_SOUND_KEYS};
use crate::protect::{self, Kind, PackOptions};
use crate::rig;
use crate::store::{MAX_BB_IMG, MAX_FONT, MAX_IMG, MAX_SOUND, Store, sniff_mime};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::{Value, json};
use std::path::Path;

pub const FORMAT: &str = "bug-clicker";
pub const OLD_FORMATS: [&str; 1] = ["carnovella-clicker"];
pub const PART_FORMAT: &str = "bug-clicker-part";
pub const MAX_FILE: u64 = 200 * 1024 * 1024;
pub const MAX_PART_FILE: u64 = 40 * 1024 * 1024;
pub const IMPORT_SLOTS: [&str; 19] = [
    "back1", "back2", "head1", "head2", "head3", "head4", "head5", "body", "body2", "side1", "side2", "ex1", "ex1p", "ex2",
    "ex2p", "ex3", "ex3p", "ex4", "ex4p",
];
const DECO_KEYS: [&str; 15] = [
    "grad", "bg2", "gdir", "frame", "lineW", "lineC", "cSize", "cOver", "cPop", "cLayer", "skSlice", "skW", "skRep", "cUse", "skUse",
];
const BB_IMG: [(&str, &str); 5] = [("tl", "bbTL"), ("tr", "bbTR"), ("bl", "bbBL"), ("br", "bbBR"), ("skin", "bbSkin")];
/// (slot, prefix/img, blink, shadow)
pub const PART_SLOTS: [(&str, &str, &str, &str); 3] = [
    ("headTop", "partTop", "partTopBlink", "partTopSh"),
    ("headTop2", "partTop2", "partTop2Blink", "partTop2Sh"),
    ("headTop3", "partTop3", "partTop3Blink", "partTop3Sh"),
];
pub const PART_KEYS: [&str; 20] = [
    "On", "Size", "X", "Y", "Hop", "Soft", "Squish", "Every", "Press", "When", "Beat", "Type", "ShOn", "ShShape", "ShColor",
    "ShAlpha", "ShSize", "ShBlur", "ShY", "ShFloat",
];

#[derive(Debug, thiserror::Error)]
pub enum BundleError {
    #[error("{0}")]
    Msg(String),
    #[error(transparent)]
    Protect(#[from] protect::ProtectError),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}
fn err<T>(s: &str) -> Result<T, BundleError> {
    Err(BundleError::Msg(s.to_string()))
}

// ---------------------------------------------------------------------------
// data: URLs
// ---------------------------------------------------------------------------

pub fn data_url(mime: &str, b: &[u8]) -> String {
    format!("data:{mime};base64,{}", B64.encode(b))
}

fn split_data_url<'a>(s: &'a str, kind: &str) -> Option<(&'a str, &'a str)> {
    let rest = s.strip_prefix("data:")?;
    let (mime, b64) = rest.split_once(";base64,")?;
    let (top, sub) = mime.split_once('/')?;
    if !top.eq_ignore_ascii_case(kind) || sub.is_empty() || b64.is_empty() {
        return None;
    }
    Some((mime, b64))
}

fn b64dec(s: &str) -> Vec<u8> {
    // Node's Buffer.from(…, "base64") ignores whitespace/invalid chars.
    let clean: String = s.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '+' || *c == '/').collect();
    base64::engine::GeneralPurpose::new(
        &base64::alphabet::STANDARD,
        base64::engine::GeneralPurposeConfig::new().with_decode_padding_mode(base64::engine::DecodePaddingMode::Indifferent).with_decode_allow_trailing_bits(true),
    )
    .decode(clean.trim_end_matches('='))
    .unwrap_or_default()
}

/// `decodeDataUrl` (character images; <= 8 MiB).
pub fn decode_image(v: Option<&Value>, max: usize) -> Option<Vec<u8>> {
    let s = js::string_or_empty(v);
    let (mime, b) = split_data_url(&s, "image")?;
    if !mime[6..].chars().all(|c| c.is_ascii_alphabetic() || c == '+') {
        return None;
    }
    let r = b64dec(b);
    (!r.is_empty() && r.len() <= max).then_some(r)
}

pub fn looks_like_image(b: &[u8]) -> bool {
    !sniff_mime(b).is_empty()
}

fn sound_ext(mime: &str) -> Option<&'static str> {
    Some(match mime.to_ascii_lowercase().as_str() {
        "audio/wav" | "audio/x-wav" | "audio/wave" => ".wav",
        "audio/mpeg" => ".mp3",
        "audio/ogg" => ".ogg",
        "audio/mp4" => ".m4a",
        _ => return None,
    })
}

/// `decodeSound`: validates magic bytes; <= 2 MiB.
pub fn decode_sound(v: Option<&Value>) -> Option<(Vec<u8>, &'static str)> {
    let s = js::string_or_empty(v);
    let (mime, b) = split_data_url(&s, "audio")?;
    let ext = sound_ext(mime)?;
    let r = b64dec(b);
    if r.len() < 12 || r.len() > MAX_SOUND {
        return None;
    }
    let ok = (&r[0..4] == b"RIFF" && &r[8..12] == b"WAVE")
        || &r[0..4] == b"OggS"
        || &r[0..3] == b"ID3"
        || (r[0] == 255 && (r[1] & 224) == 224)
        || &r[4..8] == b"ftyp";
    ok.then_some((r, ext))
}

/// `decodeFont`: <= 12 MiB.
pub fn decode_font(v: Option<&Value>) -> Option<(Vec<u8>, &'static str)> {
    let s = js::string_or_empty(v);
    let (mime, b) = split_data_url(&s, "font")?;
    let ext = match mime.to_ascii_lowercase().as_str() {
        "font/ttf" => ".ttf",
        "font/otf" => ".otf",
        "font/woff" => ".woff",
        "font/woff2" => ".woff2",
        _ => return None,
    };
    let r = b64dec(b);
    if r.len() < 12 || r.len() > MAX_FONT {
        return None;
    }
    let ok = [b"wOFF", b"wOF2", b"OTTO", b"true"].iter().any(|m| &r[0..4] == *m) || r[0..4] == [0, 1, 0, 0];
    ok.then_some((r, ext))
}

fn mime_of_ext(name: &str) -> &'static str {
    let l = name.to_ascii_lowercase();
    if l.ends_with(".webp") {
        "image/webp"
    } else if l.ends_with(".jpg") || l.ends_with(".jpeg") {
        "image/jpeg"
    } else if l.ends_with(".gif") {
        "image/gif"
    } else {
        "image/png"
    }
}

fn audio_mime(name: &str) -> Option<&'static str> {
    let l = name.to_ascii_lowercase();
    Some(if l.ends_with(".wav") {
        "audio/wav"
    } else if l.ends_with(".mp3") {
        "audio/mpeg"
    } else if l.ends_with(".ogg") {
        "audio/ogg"
    } else if l.ends_with(".m4a") {
        "audio/mp4"
    } else {
        return None;
    })
}

fn random_hex5() -> String {
    hex::encode(protect::random::<5>())
}

// ---------------------------------------------------------------------------
// parts
// ---------------------------------------------------------------------------

fn read_img_url(store: &Store, id: &str, file: Option<&Value>) -> String {
    let Some(f) = file.and_then(Value::as_str).filter(|s| !s.is_empty()) else { return String::new() };
    match store.read_file(id, f) {
        Some(b) => data_url(if sniff_mime(&b).is_empty() { "image/png" } else { sniff_mime(&b) }, &b),
        None => String::new(),
    }
}

fn rig_at(order: Option<&Value>, id: &str) -> &'static str {
    let t: Vec<&str> = order.and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    let pos = |x: &str| t.iter().position(|y| *y == x).map(|i| i as isize).unwrap_or(-1);
    let n = pos(id);
    if n > pos("head") {
        "front"
    } else if n > pos("body") {
        "mid"
    } else {
        "back"
    }
}

pub struct Packed {
    pub parts: Vec<Value>,
    pub held: Vec<String>,
    pub common: Value,
}

/// `packParts(store, id, filter)`.
pub fn pack_parts(store: &Store, id: &str, filter: Option<&[&str]>) -> Packed {
    let n = store.read(id);
    let locked = js::is_true(n.get("locked"));
    let mut parts = Vec::new();
    let mut held = Vec::new();
    for (slot, prefix, blink, sh) in PART_SLOTS {
        if filter.is_some_and(|f| !f.contains(&slot)) || !js::truthy_opt(n.get(prefix)) {
            continue;
        }
        if locked || js::truthy_opt(n.get(&format!("{prefix}Locked"))) {
            held.push(slot.to_string());
            continue;
        }
        let img = read_img_url(store, id, n.get(prefix));
        if img.is_empty() {
            continue;
        }
        let mut settings = Obj::new();
        for k in PART_KEYS {
            if let Some(v) = n.get(&format!("{prefix}{k}")) {
                settings.insert(k.into(), v.clone());
            }
        }
        let name = n.get(&format!("{prefix}Name")).filter(|v| js::truthy(v)).cloned().unwrap_or("".into());
        let mut d = json!({"slot": slot, "name": name, "settings": settings, "image": img});
        let s = read_img_url(store, id, n.get(sh));
        if !s.is_empty() {
            d["shadowImage"] = s.into();
        }
        let b = read_img_url(store, id, n.get(blink));
        if !b.is_empty() {
            d["blinkImage"] = b.into();
        }
        parts.push(d);
    }
    for c in n.get("rig").and_then(Value::as_array).cloned().unwrap_or_default() {
        let kind = c["kind"].as_str().unwrap_or("");
        if filter.is_some_and(|f| !f.contains(&kind)) || !js::truthy_opt(c.get("img")) {
            continue;
        }
        if locked || js::truthy_opt(c.get("locked")) {
            held.push(kind.to_string());
            continue;
        }
        let img = read_img_url(store, id, c.get("img"));
        if img.is_empty() {
            continue;
        }
        let rid = c["id"].as_str().unwrap_or("");
        parts.push(json!({
            "slot": kind, "name": "", "rigId": rid, "on": c["on"], "at": rig_at(n.get("partOrder"), rid),
            "settings": c["s"], "image": img
        }));
    }
    Packed { parts, held, common: n.get("rigCommon").cloned().unwrap_or(Value::Null) }
}

#[derive(Debug, Default)]
pub struct Applied {
    pub applied: Vec<String>,
    pub unknown: Vec<String>,
    pub rig_map: Obj,
    pub dropped: usize,
}

const PART_MAX_IMG: usize = 32 * 1024 * 1024;

fn decode_part_img(v: Option<&Value>) -> Option<Vec<u8>> {
    decode_image(v, PART_MAX_IMG).filter(|b| b.len() >= 12 && looks_like_image(b))
}

/// `applyParts(store, id, parts, {prot, locked, common})`.
pub fn apply_parts(store: &Store, id: &str, parts: &[Value], prot: bool, locked: bool, common: Option<&Value>) -> Applied {
    let locked = prot && locked;
    let dir = store.dir_of(id);
    let ext = if prot { ".bcp" } else { ".png" };
    let put = |name: &str, b: Option<Vec<u8>>| -> String {
        for e in [".png", ".bcp"] {
            let _ = std::fs::remove_file(dir.join(format!("{name}{e}")));
        }
        match b {
            Some(b) => {
                let f = format!("{name}{ext}");
                let data = if prot { store.rest.seal(&b) } else { b };
                if std::fs::write(dir.join(&f), data).is_ok() { f } else { String::new() }
            }
            None => String::new(),
        }
    };
    let mut res = Applied::default();
    let mut queue: Vec<(Value, Vec<u8>)> = Vec::new();
    for n in parts.iter().take(16) {
        let slot = if js::truthy(n) { js::string_or_empty(n.get("slot")) } else { String::new() };
        if rig::KINDS.contains(&slot.as_str()) {
            match decode_part_img(n.get("image")) {
                Some(b) => queue.push((n.clone(), b)),
                None => res.dropped += 1,
            }
            continue;
        }
        let Some(&(_, prefix, blink, sh)) = PART_SLOTS.iter().find(|p| p.0 == slot) else {
            if !slot.is_empty() {
                res.unknown.push(slot);
            }
            continue;
        };
        let Some(img) = decode_part_img(n.get("image")) else {
            res.dropped += 1;
            continue;
        };
        let mut g = Obj::new();
        let settings = n.get("settings").filter(|v| js::truthy(v));
        for k in PART_KEYS {
            if let Some(v) = settings.and_then(|s| s.get(k)) {
                g.insert(format!("{prefix}{k}"), v.clone());
            }
        }
        g.insert(prefix.into(), put(prefix, Some(img)).into());
        g.insert(sh.into(), put(sh, decode_part_img(n.get("shadowImage"))).into());
        g.insert(blink.into(), put(blink, decode_part_img(n.get("blinkImage"))).into());
        g.insert(format!("{prefix}Name"), js::slice16(&js::string_or_empty(n.get("name")), 40).into());
        g.insert(format!("{prefix}Protected"), prot.into());
        g.insert(format!("{prefix}Locked"), locked.into());
        g.insert(format!("{prefix}On"), true.into());
        let _ = store.write(id, &g, false);
        res.applied.push(slot);
    }
    if !queue.is_empty() {
        let o = store.read(id);
        let mut list = o.get("rig").and_then(Value::as_array).cloned().unwrap_or_default();
        let mut order: Vec<String> =
            o.get("partOrder").and_then(Value::as_array).map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
        for (e, img) in queue {
            if list.len() >= rig::MAX_PARTS {
                break;
            }
            let kind = e["slot"].as_str().unwrap_or("").to_string();
            let nid = rig::new_id(&list);
            list.push(json!({
                "id": nid, "kind": kind, "on": js::not_false(e.get("on")), "img": "", "prot": false, "locked": false,
                "s": Value::Object(rig::norm_settings(&kind, e.get("settings")))
            }));
            let at = match e.get("at").and_then(Value::as_str) {
                Some(a @ ("back" | "mid" | "front")) => a,
                _ => {
                    if kind == "ear" {
                        "mid"
                    } else {
                        "back"
                    }
                }
            };
            order.retain(|x| *x != nid);
            let pos = |o: &Vec<String>, t: &str| o.iter().position(|x| x == t);
            let i = match at {
                "front" => pos(&order, "front").unwrap_or(order.len()),
                "mid" => pos(&order, "head").unwrap_or(0),
                _ => pos(&order, if order.iter().any(|x| x == "hair") { "hair" } else { "body" }).unwrap_or(0),
            };
            order.insert(i, nid.clone());
            let mut patch = Obj::new();
            patch.insert("rig".into(), Value::Array(list.clone()));
            patch.insert("partOrder".into(), Value::Array(order.iter().cloned().map(Value::String).collect()));
            patch.insert(
                "rigCommon".into(),
                common.filter(|v| js::truthy(v)).cloned().unwrap_or_else(|| o.get("rigCommon").cloned().unwrap_or(Value::Null)),
            );
            let _ = store.write(id, &patch, true);
            let _ = store.set_rig_image(id, &nid, &img, prot, locked);
            if let Some(r) = e.get("rigId").filter(|v| js::truthy(v)) {
                res.rig_map.insert(js::string(r), nid.clone().into());
            }
            let now = store.read(id);
            if let Some(p) = now.get("rig").and_then(Value::as_array).and_then(|r| r.iter().find(|p| p["id"].as_str() == Some(&nid))) {
                *list.last_mut().unwrap() = p.clone();
            }
            order = now.get("partOrder").and_then(Value::as_array).map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or(order);
            res.applied.push(kind);
        }
    }
    res
}

/// Build a `.cvpart` payload.
pub fn build_parts(store: &Store, id: &str, filter: Option<&[&str]>) -> Result<Value, BundleError> {
    let n = store.read(id);
    let p = pack_parts(store, id, filter);
    if p.parts.is_empty() {
        return err(if p.held.is_empty() { "There are no parts to export." } else { "These parts are protected from re-export." });
    }
    Ok(json!({
        "format": PART_FORMAT, "version": 1, "exportedAt": now_iso(), "from": n.get("name").cloned().unwrap_or("".into()),
        "parts": p.parts, "rigCommon": p.common
    }))
}

pub fn write_parts(path: &Path, payload: &Value, locked: bool, store: &Store) -> std::io::Result<()> {
    std::fs::write(path, protect::pack(payload, Kind::Part, &PackOptions { locked, owner: None }, &store.ident))
}

pub struct PartFile {
    pub parts: Vec<Value>,
    pub locked: bool,
    pub from: String,
    pub common: Option<Value>,
}

pub fn read_part_file(path: &Path) -> Result<PartFile, BundleError> {
    let size = std::fs::metadata(path).map_err(|_| BundleError::Msg("Couldn't read the file.".into()))?.len();
    if size > MAX_PART_FILE {
        return err("The file is too large (over 40 MB).");
    }
    let b = std::fs::read(path)?;
    if protect::kind_of(&b) == Some(Kind::Clk) {
        return err("This is a character file (.cvclk). Import it from Share instead.");
    }
    if protect::kind_of(&b) != Some(Kind::Part) {
        return err("This is not a part file (.cvpart).");
    }
    let u = protect::unpack(&b)?;
    let v: Value = serde_json::from_str(&u.text).map_err(|_| BundleError::Msg("This is not a part file (.cvpart).".into()))?;
    let parts = v.get("parts").and_then(Value::as_array).cloned().unwrap_or_default();
    if v.get("format").and_then(Value::as_str) != Some(PART_FORMAT) || parts.is_empty() || parts.len() > 16 {
        return err("This is not a part file (.cvpart).");
    }
    Ok(PartFile {
        parts,
        locked: u.locked(),
        from: js::string_or_empty(v.get("from")),
        common: v.get("rigCommon").filter(|x| js::truthy(x)).cloned(),
    })
}

/// Import a `.cvpart` into a character (always stored protected).
pub fn import_part_file(store: &Store, path: &Path, id: &str) -> Result<Applied, BundleError> {
    let f = read_part_file(path)?;
    let r = apply_parts(store, id, &f.parts, true, f.locked, f.common.as_ref());
    if r.applied.is_empty() && !r.unknown.is_empty() {
        return err("These parts can't be used in this version.");
    }
    Ok(r)
}

// ---------------------------------------------------------------------------
// export
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct ExportOptions {
    pub parts: bool,
    pub deco: bool,
    pub line_sounds: bool,
    pub edit_lock: bool,
    /// Let the receiver export it again (unlocked file).
    pub allow_reexport: bool,
    /// Creator password.
    pub owner_code: String,
    pub app_version: String,
}

impl Default for ExportOptions {
    fn default() -> Self {
        ExportOptions {
            parts: true,
            deco: true,
            line_sounds: true,
            edit_lock: false,
            allow_reexport: false,
            owner_code: String::new(),
            app_version: "2.0.0".into(),
        }
    }
}

fn copy(n: &Obj, k: &str) -> Value {
    n.get(k).cloned().unwrap_or(Value::Null)
}

/// `exporter.packOne`. Keys whose value is `undefined` in JS are omitted.
pub fn pack_one(store: &Store, id: &str, o: &ExportOptions) -> Obj {
    let n = store.read(id);
    let mut s = Obj::new();
    let mut put = |k: &str, v: Value| {
        s.insert(k.into(), v);
    };
    put("id", id.into());
    for k in ["name"] {
        put(k, copy(&n, k));
    }
    put("author", n.get("author").filter(|v| js::truthy(v)).cloned().unwrap_or(json!({})));
    for k in ["depth", "hold", "squash", "bubbleMs", "volume", "idleMs", "bubble", "breathe", "breathMs", "breathAmp", "blinkMs", "sound", "noRepeat"] {
        put(k, copy(&n, k));
    }
    put("inOrder", js::is_true(n.get("inOrder")).into());
    let el = js::truthy_opt(n.get("editLocked"));
    put("editLock", (el || o.edit_lock).into());
    if el {
        put("editBase", n.get("editBase").filter(|v| js::truthy(v)).cloned().unwrap_or(json!({})));
        put("editSty", n.get("editSty").filter(|v| js::truthy(v)).cloned().unwrap_or(json!({})));
    }
    for k in [
        "soundType", "soundPitch", "reactStyle", "reactAmp", "beatMotion", "shiverHead", "neckOn", "neckDepth", "neckColor", "neckAlpha",
        "floorOn", "floorDepth", "floorColor", "floorAlpha", "olMode", "olColor", "olWidth", "olAlpha", "shiverBody", "keyMotion",
        "bubbleStyle",
    ] {
        put(k, copy(&n, k));
    }
    put("bubbleStyles", n.get("bubbleStyles").filter(|v| js::truthy(v)).cloned().unwrap_or(json!([])));
    put("lineStyles", n.get("lineStyles").filter(|v| js::truthy(v)).cloned().unwrap_or(json!({})));
    put("lineStyleDef", n.get("lineStyleDef").filter(|v| js::truthy(v)).cloned().unwrap_or(json!({})));
    for k in ["petOn", "petKinds", "dragOn", "dragSwing", "dragBodyY", "dropSquish", "dropWobble", "liftShadow", "liftShadowY", "dragBodyS"] {
        put(k, copy(&n, k));
    }
    for k in ["liftHide", "liftStill"] {
        put(k, n.get(k).filter(|v| js::truthy(v)).cloned().unwrap_or(json!([])));
    }
    put("liftAmt", n.get("liftAmt").filter(|v| js::truthy(v)).cloned().unwrap_or(json!({})));
    for k in ["liftSad", "liftOnly"] {
        put(k, n.get(k).filter(|v| js::truthy(v)).cloned().unwrap_or(json!([])));
    }
    put("liftAux", n.get("liftAux").filter(|v| js::truthy(v)).cloned().unwrap_or(json!({})));
    put("startSize", n.get("startSize").filter(|v| js::truthy(v)).cloned().unwrap_or(json!(0)));
    for k in ["petSizeMode", "petSize", "petFill", "petLine", "petColorMode"] {
        put(k, copy(&n, k));
    }
    put("petKindColors", n.get("petKindColors").filter(|v| js::truthy(v)).cloned().unwrap_or(json!({})));
    put("petLineFollow", copy(&n, "petLineFollow"));
    let edge = n.get("petEdge").and_then(Value::as_str).unwrap_or("");
    put("petLineW", if edge == "line" { copy(&n, "petLineW") } else { json!(0) });
    put("petGlow", (edge == "glow").into());
    for k in ["petEdge", "petGlowSize", "petSway", "bubbleX", "bubbleY"] {
        put(k, copy(&n, k));
    }
    put("bubbleBehind", js::is_true(n.get("bubbleBehind")).into());
    put("soundIdle", js::is_true(n.get("soundIdle")).into());
    put("headBack", js::is_true(n.get("headBack")).into());
    put("headBackSh", js::not_false(n.get("headBackSh")).into());
    put("lineSoundOn", js::not_false(n.get("lineSoundOn")).into());
    put("lineSoundVol", copy(&n, "lineSoundVol"));
    put("partOrder", n.get("partOrder").filter(|v| js::truthy(v)).cloned().unwrap_or(json!([])));
    let mut layers = Obj::new();
    for k in rig::LAYER_KEYS {
        for suf in ["Pos", "Move", "X", "Y"] {
            let kk = format!("{k}{suf}");
            if let Some(v) = n.get(&kk).filter(|v| js::truthy(v)) {
                layers.insert(kk, v.clone());
            }
        }
    }
    put("layers", Value::Object(layers));
    for k in ["petAmount", "petSpeed", "petTilt", "petArea", "petCut", "fontName"] {
        put(k, copy(&n, k));
    }
    for k in LINE_KEYS {
        put(k, n.get(k).filter(|v| js::truthy(v)).cloned().unwrap_or(json!([])));
        if k == "patLines" {
            put("patLineGap", copy(&n, "patLineGap"));
        }
    }
    let mut images = Obj::new();
    for slot in IMPORT_SLOTS {
        let Some(f) = n.get(slot).and_then(Value::as_str).filter(|f| !f.is_empty()) else { continue };
        if let Some(b) = store.read_file(id, f) {
            let mime = if f.to_ascii_lowercase().ends_with(".bcp") { "image/png" } else { mime_of_ext(f) };
            images.insert(slot.into(), data_url(mime, &b).into());
        }
    }
    s.insert("images".into(), Value::Object(images));
    s.insert("imageUrls".into(), json!({}));
    crate::transitions::export_into(&mut s, store, id, &n);
    crate::tweens::export_into(&mut s, store, id, &n);
    if let Some(sf) = n.get("soundFile").and_then(Value::as_str).filter(|f| !f.is_empty()) {
        if let (Some(m), Some(b)) = (audio_mime(sf), store.read_file(id, sf)) {
            s.insert("sound".into(), data_url(m, &b).into());
        }
        let more: Vec<Value> = n
            .get("soundMore")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str())
                    .filter_map(|f| Some(data_url(audio_mime(f)?, &store.read_file(id, f)?)))
                    .map(Value::String)
                    .collect()
            })
            .unwrap_or_default();
        if !more.is_empty() {
            s.insert("soundMore".into(), Value::Array(more));
        }
    }
    if o.line_sounds {
        if let Some(ls) = n.get("lineSounds").and_then(Value::as_object).filter(|m| !m.is_empty()) {
            let mut files = Obj::new();
            let mut out = Obj::new();
            for (k, arr) in ls {
                let mapped: Vec<Value> = arr
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
                    .map(|a| {
                        if !js::truthy(&a) {
                            return Value::Null;
                        }
                        let f = js::string_nullish(a.get("f"));
                        if !files.contains_key(&f) {
                            let url = match (audio_mime(&f), store.read_file(id, &f)) {
                                (Some(m), Some(b)) => data_url(m, &b),
                                _ => String::new(),
                            };
                            files.insert(f.clone(), url.into());
                        }
                        if files[&f].as_str().is_some_and(|u| !u.is_empty()) { a } else { Value::Null }
                    })
                    .collect();
                out.insert(k.clone(), Value::Array(mapped));
            }
            files.retain(|_, v| v.as_str().is_some_and(|u| !u.is_empty()));
            if !files.is_empty() {
                s.insert("lineSounds".into(), Value::Object(out));
                s.insert("lineSoundFiles".into(), Value::Object(files));
            }
        }
    }
    if let Some(ff) = n.get("fontFile").and_then(Value::as_str).filter(|f| !f.is_empty()) {
        let m = match ff.rsplit('.').next().map(|e| e.to_ascii_lowercase()).as_deref() {
            Some("ttf") => Some("font/ttf"),
            Some("otf") => Some("font/otf"),
            Some("woff") => Some("font/woff"),
            Some("woff2") => Some("font/woff2"),
            _ => None,
        };
        if let (Some(m), Some(b)) = (m, store.read_file(id, ff)) {
            s.insert("font".into(), data_url(m, &b).into());
        }
    }
    if o.parts {
        let p = pack_parts(store, id, None);
        if !p.parts.is_empty() {
            let has_rig = p.parts.iter().any(|x| js::truthy_opt(x.get("rigId")));
            s.insert("parts".into(), Value::Array(p.parts));
            if has_rig {
                s.insert("rigCommon".into(), p.common);
            }
        }
    }
    if let Some(Value::Object(bs)) = s.get_mut("bubbleStyle") {
        if !o.deco {
            for k in DECO_KEYS {
                bs.shift_remove(k);
            }
        }
    }
    if !o.deco {
        if let Some(Value::Array(st)) = s.get_mut("bubbleStyles") {
            for e in st.iter_mut() {
                if let Some(Value::Object(oo)) = e.get_mut("o") {
                    for k in DECO_KEYS {
                        oo.shift_remove(k);
                    }
                }
            }
        }
    } else {
        let mut bb = Obj::new();
        for (k, slot) in BB_IMG {
            let u = read_img_url(store, id, n.get(slot));
            if !u.is_empty() {
                bb.insert(k.into(), u.into());
            }
        }
        if !bb.is_empty() {
            s.insert("bubbleImages".into(), Value::Object(bb));
        }
    }
    let mut pi = Obj::new();
    for i in 1..=3 {
        let u = read_img_url(store, id, n.get(&format!("petImg{i}")));
        if !u.is_empty() {
            pi.insert(i.to_string(), u.into());
        }
    }
    if !pi.is_empty() {
        s.insert("petImages".into(), Value::Object(pi));
    }
    s
}

/// Ids whose author credit fails the word check (they must be fixed first).
pub fn rude_authors(store: &Store, ids: &[String]) -> Vec<String> {
    ids.iter()
        .filter(|id| {
            store.exists(id) && {
                let c = store.read(id);
                !js::is_true(c.get("authorLocked")) && !crate::wordcheck::author_bad(c.get("author")).is_empty()
            }
        })
        .cloned()
        .collect()
}

/// `exporter.build`.
pub fn build(store: &Store, ids: &[String], o: &ExportOptions) -> Result<Value, BundleError> {
    if !rude_authors(store, ids).is_empty() {
        return err("The creator credit contains words that can't be used. Fix it under Share, then export.");
    }
    let mut chars = Vec::new();
    let mut held = 0;
    for id in ids {
        if !store.exists(id) {
            continue;
        }
        if js::is_true(store.read(id).get("locked")) {
            held += 1;
        } else {
            let mut entry = pack_one(store, id, o);
            crate::eyes::export(&mut entry, store, id, &store.read(id)).map_err(BundleError::Msg)?;
            chars.push(Value::Object(entry));
        }
    }
    if chars.is_empty() {
        return err(if held > 0 { "This character is protected from re-export." } else { "There are no characters to export." });
    }
    Ok(json!({"format": FORMAT, "version": 1, "app": o.app_version, "exportedAt": now_iso(), "characters": chars}))
}

pub fn export_to(store: &Store, ids: &[String], path: &Path, o: &ExportOptions) -> Result<(), BundleError> {
    let b = build(store, ids, o)?;
    let owner = (!o.owner_code.is_empty()).then(|| js::slice16(&o.owner_code, 64));
    std::fs::write(path, protect::pack(&b, Kind::Clk, &PackOptions { locked: !o.allow_reexport, owner }, &store.ident))?;
    Ok(())
}

pub fn suggest_name(store: &Store, ids: &[String]) -> String {
    if ids.len() != 1 {
        return "clickers.cvclk".into();
    }
    let c = store.read(&ids[0]);
    let name = c.get("name").and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or(&ids[0]);
    let mut out = String::new();
    let mut dash = false;
    for ch in js::trim(name).chars() {
        if ch.is_alphanumeric() || ch == '_' || ch == '-' {
            out.push(ch);
            dash = false;
        } else if !dash {
            out.push('-');
            dash = true;
        }
    }
    let base = js::slice16(out.trim_matches('-'), 40);
    format!("{}.cvclk", if base.is_empty() { ids[0].clone() } else { base })
}

pub fn now_iso() -> String {
    let d = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let secs = d.as_secs() as i64;
    let (y, m, day) = civil_from_days(secs.div_euclid(86400));
    let r = secs.rem_euclid(86400);
    format!("{y:04}-{m:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z", r / 3600, r / 60 % 60, r % 60, d.subsec_millis())
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

// ---------------------------------------------------------------------------
// import
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone)]
pub struct ImportOptions {
    /// Creator password, to take full ownership of a protected file.
    pub owner_code: String,
    pub line_sound_on: Option<bool>,
    pub line_sound_vol: Option<f64>,
}

#[derive(Debug, Default)]
pub struct ImportResult {
    pub added: Vec<String>,
    pub skipped: Vec<(String, String)>,
    pub missing: usize,
    pub unknown_parts: usize,
    pub dropped_parts: usize,
    pub bubble_off: usize,
    /// The creator password matched or this PC exported it.
    pub owned: bool,
}

fn parse_bundle(text: &str) -> Result<Vec<Value>, BundleError> {
    let v: Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|_| BundleError::Msg("This file can't be read. Check that it is a .cvclk exported by a clicker app.".into()))?;
    let f = v.get("format").and_then(Value::as_str).unwrap_or("");
    if f != FORMAT && !OLD_FORMATS.contains(&f) {
        return err("This is not a clicker file.");
    }
    let c = v.get("characters").and_then(Value::as_array).cloned().unwrap_or_default();
    if c.is_empty() {
        return err("The file contains no characters.");
    }
    Ok(c)
}

fn clean_author(v: Option<&Value>) -> Value {
    match v {
        Some(a @ Value::Object(_)) | Some(a @ Value::Array(_)) => {
            if crate::wordcheck::author_bad(Some(a)).is_empty() {
                a.clone()
            } else {
                Value::Null
            }
        }
        _ => Value::Null,
    }
}

fn arr_or_empty(v: Option<&Value>) -> Value {
    match v {
        Some(a @ Value::Array(_)) => a.clone(),
        _ => json!([]),
    }
}
fn obj_or(v: Option<&Value>, d: Value) -> Value {
    match v {
        Some(o) if js::is_obj(Some(o)) => o.clone(),
        _ => d,
    }
}

/// Import a `.cvclk` (or plain JSON bundle) into the store.
/// `fetch` resolves legacy `imageUrls` (return None to skip network access).
pub fn import_file(store: &Store, path: &Path, fetch: &dyn Fn(&str) -> Option<Vec<u8>>, opts: &ImportOptions) -> Result<ImportResult, BundleError> {
    if std::fs::metadata(path)?.len() > MAX_FILE {
        return err("The file is too large (over 200 MB).");
    }
    let buf = std::fs::read(path)?;
    let mut prot = false;
    let mut locked = false;
    let mut owned = false;
    let list = if protect::kind_of(&buf) == Some(Kind::Clk) {
        let u = protect::unpack(&buf)?;
        let l = parse_bundle(&u.text)?;
        prot = true;
        locked = u.locked();
        if (!opts.owner_code.is_empty() && protect::owner_ok(&u.header, &opts.owner_code)) || protect::pc_ok(&u.header, &store.ident) {
            prot = false;
            locked = false;
            owned = true;
        }
        l
    } else {
        parse_bundle(&String::from_utf8_lossy(&buf))?
    };
    let mut res = ImportResult { owned, ..Default::default() };
    for e in &list {
        let g = |k: &str| e.get(k);
        let name = {
            let n = if js::truthy_opt(g("name")) { g("name") } else { g("id") };
            let s = js::trim(&js::string_or_empty(n)).to_string();
            if s.is_empty() { "이름 없음".to_string() } else { s }
        };
        let mut imgs: std::collections::HashMap<&str, Vec<u8>> = Default::default();
        for slot in IMPORT_SLOTS {
            let mut o = decode_image(g("images").and_then(|i| i.get(slot)), MAX_IMG);
            if o.is_none() {
                if let Some(u) = g("imageUrls").and_then(|i| i.get(slot)).filter(|u| js::truthy(u)) {
                    let us = js::string(u);
                    o = if us.starts_with("http://") || us.starts_with("https://") { fetch(&us).filter(|b| !b.is_empty() && b.len() <= MAX_IMG) } else { None };
                    if o.is_none() {
                        res.missing += 1;
                    }
                }
            }
            if let Some(b) = o.filter(|b| b.len() >= 12 && looks_like_image(b)) {
                imgs.insert(slot, b);
            }
        }
        if !imgs.contains_key("body") && !imgs.contains_key("head1") {
            res.skipped.push((name, "Couldn't read the pictures".into()));
            continue;
        }
        for (dst, src) in [("head1", "body"), ("head2", "head1"), ("body", "head1"), ("back2", "back1"), ("side2", "side1")] {
            if !imgs.contains_key(dst) {
                if let Some(b) = imgs.get(src).cloned() {
                    imgs.insert(dst, b);
                }
            }
        }
        let h = store.create(&name)?;
        let dir = store.dir_of(&h);
        let ext = if prot { ".bcp" } else { ".png" };
        for slot in IMPORT_SLOTS {
            if let Some(b) = imgs.get(slot) {
                std::fs::write(dir.join(format!("{slot}{ext}")), if prot { store.rest.seal(b) } else { b.clone() })?;
            }
        }
        let author = clean_author(g("author"));
        let author_named = author.get("name").is_some_and(js::truthy);
        let f = |s: &str| if imgs.contains_key(s) { format!("{s}{ext}") } else { String::new() };
        let mut w = Obj::new();
        let mut put = |k: &str, v: Value| {
            w.insert(k.into(), v);
        };
        put("name", name.clone().into());
        put("protected", prot.into());
        put("locked", locked.into());
        put("author", author.clone());
        put("authorLocked", (!owned && author_named).into());
        for s in ["back1", "back2", "side1", "side2"] {
            put(s, f(s).into());
        }
        put("head1", format!("head1{ext}").into());
        put("head2", format!("head2{ext}").into());
        for s in ["head3", "head4", "head5", "body2", "ex1", "ex1p", "ex2", "ex2p", "ex3", "ex3p", "ex4", "ex4p"] {
            put(s, f(s).into());
        }
        if let Some(Value::Object(l)) = g("layers") {
            for (k, v) in l {
                let base_ok = |suf: &[&str]| rig::LAYER_KEYS.iter().any(|lk| suf.iter().any(|s| *k == format!("{lk}{s}")));
                if (base_ok(&["Pos", "Move"]) && v.is_string()) || (base_ok(&["X", "Y"]) && js::number(Some(v)).is_finite()) {
                    put(k, v.clone());
                }
            }
        }
        put("body", format!("body{ext}").into());
        for k in ["depth", "hold", "squash", "bubbleMs", "volume", "idleMs"] {
            if let Some(v) = g(k) {
                put(k, v.clone());
            }
        }
        put("sound", js::not_false(g("sound")).into());
        put("noRepeat", js::not_false(g("noRepeat")).into());
        put("inOrder", js::is_true(g("inOrder")).into());
        for k in ["lines", "idleLines", "patLines"] {
            put(k, arr_or_empty(g(k)));
        }
        if let Some(v) = g("patLineGap") {
            put("patLineGap", v.clone());
        }
        for k in &LINE_KEYS[3..] {
            put(k, arr_or_empty(g(k)));
        }
        put("bubble", js::not_false(g("bubble")).into());
        put("breathe", js::not_false(g("breathe")).into());
        for k in ["breathMs", "breathAmp", "blinkMs", "soundType", "soundPitch", "reactStyle", "reactAmp"] {
            if let Some(v) = g(k) {
                put(k, v.clone());
            }
        }
        put("beatMotion", g("beatMotion").filter(|v| js::truthy(v)).cloned().unwrap_or(Value::Null));
        for k in [
            "shiverHead", "neckOn", "neckDepth", "neckColor", "neckAlpha", "floorOn", "floorDepth", "floorColor", "floorAlpha", "olMode",
            "olColor", "olWidth", "olAlpha", "shiverBody",
        ] {
            if let Some(v) = g(k) {
                put(k, v.clone());
            }
        }
        put("keyMotion", g("keyMotion").filter(|v| js::truthy(v)).cloned().unwrap_or(Value::Null));
        put("bubbleStyle", g("bubbleStyle").filter(|v| js::truthy(v)).cloned().unwrap_or(Value::Null));
        put("bubbleStyles", arr_or_empty(g("bubbleStyles")));
        put("lineStyles", obj_or(g("lineStyles"), json!({})));
        put("lineStyleDef", obj_or(g("lineStyleDef"), json!({})));
        for k in [
            "petOn", "petKinds", "dragOn", "dragSwing", "dragBodyY", "dropSquish", "dropWobble", "liftShadow", "liftShadowY", "dragBodyS",
            "startSize", "petSizeMode", "petSize", "petFill", "petLine", "petColorMode", "petKindColors", "petLineFollow", "petLineW",
            "petGlow", "petEdge", "petGlowSize", "petSway", "bubbleX", "bubbleY",
        ] {
            if let Some(v) = g(k) {
                put(k, v.clone());
            }
        }
        put("bubbleBehind", js::is_true(g("bubbleBehind")).into());
        put("soundIdle", js::is_true(g("soundIdle")).into());
        put("headBack", js::is_true(g("headBack")).into());
        put("headBackSh", js::not_false(g("headBackSh")).into());
        put("lineSoundOn", opts.line_sound_on.unwrap_or(js::not_false(g("lineSoundOn"))).into());
        match opts.line_sound_vol {
            Some(v) if v.is_finite() => put("lineSoundVol", crate::json::num(v)),
            _ => {
                if let Some(v) = g("lineSoundVol") {
                    put("lineSoundVol", v.clone())
                }
            }
        }
        for k in ["petAmount", "petSpeed", "petTilt", "petArea", "petCut"] {
            if let Some(v) = g(k) {
                put(k, v.clone());
            }
        }
        store.write(&h, &w, false)?;
        if let Value::Object(eo) = e {
            crate::transitions::import_from(store, &h, eo, prot).map_err(|m| std::io::Error::other(m))?;
            crate::tweens::import_from(store, &h, eo, prot).map_err(std::io::Error::other)?;
            crate::eyes::import(store, &h, eo, prot)?;
        }

        if prot && js::is_true(g("editLock")) {
            let cur = store.read(&h);
            let base_in = g("editBase").filter(|v| js::is_obj(Some(v)));
            let sty_in = g("editSty").filter(|v| js::is_obj(Some(v)));
            let mut patch = Obj::new();
            patch.insert("editLocked".into(), true.into());
            let mut eb = Obj::new();
            let mut es = Obj::new();
            for k in LINE_KEYS {
                let t: Vec<Value> = cur.get(k).and_then(Value::as_array).cloned().unwrap_or_default();
                let r: Vec<Value> = match base_in {
                    Some(b) => match b.get(k) {
                        Some(Value::Array(a)) => a.iter().map(|x| js::string_or_empty(Some(x))).filter(|s| !js::trim(s).is_empty()).map(Value::String).collect(),
                        _ => vec![],
                    },
                    None => t.clone(),
                };
                eb.insert(k.into(), Value::Array(r.clone()));
                if !r.iter().enumerate().all(|(i, x)| t.get(i) == Some(x)) {
                    let mut joined = r.clone();
                    joined.extend(t.clone());
                    patch.insert(k.into(), Value::Array(joined));
                }
                let l: Option<Vec<Value>> = match sty_in {
                    Some(s) => s.get(k).and_then(Value::as_array).cloned(),
                    None => Some(cur.get("lineStyles").and_then(|x| x.get(k)).and_then(Value::as_array).map(|a| a.iter().take(r.len()).cloned().collect()).unwrap_or_default()),
                };
                if let Some(l) = l {
                    if l.iter().any(js::truthy) {
                        es.insert(k.into(), Value::Array(l.into_iter().take(r.len()).collect()));
                    }
                }
            }
            patch.insert("editBase".into(), Value::Object(eb));
            patch.insert("editSty".into(), Value::Object(es));
            store.write(&h, &patch, false)?;
        }

        if let (Some(Value::Object(ls)), Some(Value::Object(lf))) = (g("lineSounds"), g("lineSoundFiles")) {
            let mut map: std::collections::HashMap<String, String> = Default::default();
            for (name, url) in lf {
                if map.len() >= 60 || !model::line_sound_name_ok(name) {
                    continue;
                }
                if let Some((b, ext)) = decode_sound(Some(url)) {
                    let f = format!("lsnd_{}{ext}", random_hex5());
                    std::fs::write(dir.join(&f), b)?;
                    map.insert(name.clone(), f);
                }
            }
            if !map.is_empty() {
                let cur = store.read(&h);
                let mut a = Obj::new();
                for k in LINE_SOUND_KEYS {
                    let lines: Vec<String> = match g(k) {
                        Some(Value::Array(x)) => x.iter().map(|y| js::string_or_empty(Some(y))).filter(|s| !js::trim(s).is_empty()).collect(),
                        _ => vec![],
                    };
                    let l = ls.get(k).and_then(Value::as_array).cloned().unwrap_or_default();
                    let mut by_text: Obj = Obj::new();
                    for (i, line) in lines.iter().enumerate() {
                        let r = norm_line_sound_pub(l.get(i));
                        if let Some(Value::Object(mut r)) = r {
                            let f = r["f"].as_str().unwrap_or("").to_string();
                            if let Some(nf) = map.get(&f) {
                                let key = js::trim(line).to_string();
                                if !by_text.contains_key(&key) {
                                    r.insert("f".into(), nf.clone().into());
                                    by_text.insert(key, Value::Object(r));
                                }
                            }
                        }
                    }
                    let d: Vec<Value> = cur
                        .get(k)
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default()
                        .iter()
                        .map(|x| by_text.get(js::trim(&js::string(x))).cloned().unwrap_or(Value::Null))
                        .collect();
                    if d.iter().any(js::truthy) {
                        a.insert(k.into(), Value::Array(d));
                    }
                }
                let mut p = Obj::new();
                p.insert("lineSounds".into(), Value::Object(a));
                store.write(&h, &p, false)?;
            }
        }

        if let Some((b, ext)) = decode_sound(g("sound")) {
            let f = format!("sound{ext}");
            std::fs::write(dir.join(&f), b)?;
            let st = if g("soundType").and_then(Value::as_str) == Some("custom") { "custom".into() } else { store.read(&h)["soundType"].clone() };
            store.write_kv(&h, &[("soundFile", f.into()), ("soundType", st)])?;
            let more: Vec<Value> = g("soundMore")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .take(4)
                        .filter_map(|x| decode_sound(Some(x)))
                        .filter_map(|(b, ext)| {
                            let f = format!("csnd_{}{ext}", random_hex5());
                            std::fs::write(dir.join(&f), b).ok().map(|_| Value::String(f))
                        })
                        .collect()
                })
                .unwrap_or_default();
            if !more.is_empty() {
                store.write_kv(&h, &[("soundMore", Value::Array(more))])?;
            }
        } else if g("soundType").and_then(Value::as_str) == Some("custom") {
            store.write_kv(&h, &[("soundType", "click".into())])?;
        }

        if let Some((b, ext)) = decode_font(g("font")) {
            let f = format!("font{ext}");
            std::fs::write(dir.join(&f), b)?;
            store.write_kv(
                &h,
                &[
                    ("fontFile", f.into()),
                    ("fontName", g("fontName").filter(|v| js::truthy(v)).cloned().unwrap_or("".into())),
                    ("bubbleStyle", g("bubbleStyle").filter(|v| js::truthy(v)).cloned().unwrap_or(Value::Null)),
                ],
            )?;
        }

        let mut rig_map = Obj::new();
        if let Some(Value::Array(parts)) = g("parts").filter(|p| p.as_array().is_some_and(|a| !a.is_empty())) {
            let r = apply_parts(store, &h, parts, prot, locked, g("rigCommon"));
            res.unknown_parts += r.unknown.len();
            res.dropped_parts += r.dropped;
            rig_map = r.rig_map;
        }
        if let Some(Value::Array(order)) = g("partOrder").filter(|p| p.as_array().is_some_and(|a| !a.is_empty())) {
            let keep = |t: &str, body_head: bool| {
                (body_head && (t == "body" || t == "head"))
                    || t.strip_prefix("L:").is_some_and(|k| rig::LAYER_KEYS.contains(&k))
                    || ["top", "top2", "top3"].contains(&t)
            };
            let map_tok = |t: &str, bh: bool| -> Option<String> {
                if keep(t, bh) { Some(t.to_string()) } else { rig_map.get(t).and_then(Value::as_str).map(String::from) }
            };
            let r: Vec<Value> = order.iter().filter_map(|x| map_tok(&js::string_or_empty(Some(x)), true)).map(Value::String).collect();
            let list = |v: Option<&Value>| -> Value {
                match v {
                    Some(Value::Array(a)) => {
                        Value::Array(a.iter().filter_map(|x| map_tok(&js::string_or_empty(Some(x)), false)).map(Value::String).collect())
                    }
                    _ => json!([]),
                }
            };
            let mut amt = Obj::new();
            if let Some(Value::Object(la)) = g("liftAmt") {
                for (k, v) in la {
                    if ["top", "top2", "top3"].contains(&k.as_str()) {
                        amt.insert(k.clone(), v.clone());
                    } else if let Some(m) = rig_map.get(k).and_then(Value::as_str) {
                        amt.insert(m.into(), v.clone());
                    }
                }
            }
            let mut aux = Obj::new();
            if let Some(Value::Object(la)) = g("liftAux") {
                for (k, v) in la {
                    if keep(k, false) {
                        aux.insert(k.clone(), v.clone());
                    } else if let Some(m) = rig_map.get(k).and_then(Value::as_str) {
                        aux.insert(m.into(), v.clone());
                    }
                }
            }
            let mut p = Obj::new();
            p.insert("partOrder".into(), Value::Array(r));
            p.insert("liftHide".into(), list(g("liftHide")));
            p.insert("liftStill".into(), list(g("liftStill")));
            p.insert("liftAmt".into(), Value::Object(amt));
            p.insert("liftSad".into(), list(g("liftSad")));
            p.insert("liftAux".into(), Value::Object(aux));
            p.insert("liftOnly".into(), list(g("liftOnly")));
            let _ = store.write(&h, &p, false);
        }
        for (key, pairs) in [
            ("bubbleImages", vec![("tl", "bbTL"), ("tr", "bbTR"), ("bl", "bbBL"), ("br", "bbBR"), ("skin", "bbSkin")]),
            ("petImages", vec![("1", "petImg1"), ("2", "petImg2"), ("3", "petImg3")]),
        ] {
            let Some(src) = g(key).filter(|v| js::is_obj(Some(v))) else { continue };
            let mut a = Obj::new();
            for (k, slot) in pairs {
                let Some(b) = decode_image(src.get(k), MAX_IMG) else { continue };
                let m = sniff_mime(&b);
                if b.len() > MAX_BB_IMG || (m != "image/png" && m != "image/gif") {
                    continue;
                }
                let f = format!("{slot}{}", if prot { ".bcp" } else if m == "image/gif" { ".gif" } else { ".png" });
                std::fs::write(dir.join(&f), if prot { store.rest.seal(&b) } else { b })?;
                a.insert(slot.into(), f.into());
            }
            if !a.is_empty() {
                store.write(&h, &a, false)?;
            }
        }
        if g("bubble") == Some(&Value::Bool(false)) {
            res.bubble_off += 1;
        }
        res.added.push(h);
    }
    Ok(res)
}

fn norm_line_sound_pub(v: Option<&Value>) -> Option<Value> {
    let Some(Value::Object(o)) = v else { return None };
    let f = js::string_or_empty(o.get("f"));
    if !model::line_sound_name_ok(&f) {
        return None;
    }
    let r100 = |x: f64| js::round(100.0 * x) / 100.0;
    let a = r100(js::num_or(o.get("a"), 0.0, 600.0, 0.0));
    let mut b = r100(js::num_or(o.get("b"), 0.0, 600.0, 0.0));
    if b != 0.0 && b <= a {
        b = 0.0;
    }
    Some(json!({"f": f, "a": crate::json::num(a), "b": crate::json::num(b), "v": crate::json::num(r100(js::num_or(o.get("v"), 0.0, 2.0, 1.0)))}))
}

/// Summary of a file before importing it.
#[derive(Debug, Clone)]
pub struct Peek {
    pub app: String,
    pub prot: bool,
    pub locked: bool,
    pub owner: bool,
    pub mine: bool,
    pub chars: Vec<PeekChar>,
}

#[derive(Debug, Clone)]
pub struct PeekChar {
    pub name: String,
    pub author: Value,
    pub lines: usize,
    pub idle: usize,
    pub parts: usize,
    pub sound: bool,
    pub line_sounds: usize,
    pub edit_lock: bool,
    pub body: Option<Vec<u8>>,
    pub head1: Option<Vec<u8>>,
}

pub fn peek_file(store: &Store, path: &Path) -> Result<Peek, BundleError> {
    if std::fs::metadata(path)?.len() > MAX_FILE {
        return err("The file is too large (over 200 MB).");
    }
    let buf = std::fs::read(path)?;
    let (text, prot, locked, owner, mine) = if protect::kind_of(&buf) == Some(Kind::Clk) {
        let u = protect::unpack(&buf)?;
        let mine = protect::pc_ok(&u.header, &store.ident);
        let (l, o) = (u.locked(), u.has_owner());
        (u.text, !mine, !mine && l, !mine && o, mine)
    } else {
        (String::from_utf8_lossy(&buf).into_owned(), false, false, false, false)
    };
    let list = parse_bundle(&text)?;
    let data: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).unwrap_or(Value::Null);
    let app = data.get("app").and_then(Value::as_str).filter(|s| s.split('.').count() == 3 && s.split('.').all(|p| !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit()))).unwrap_or("").to_string();
    let count = |v: Option<&Value>| v.and_then(Value::as_array).map(|a| a.iter().filter(|x| !js::trim(&js::string(x)).is_empty()).count()).unwrap_or(0);
    let chars = list
        .iter()
        .map(|e| {
            let img = |s: &str| decode_image(e.get("images").and_then(|i| i.get(s)), MAX_IMG).filter(|b| b.len() >= 12 && looks_like_image(b));
            PeekChar {
                name: js::slice16(js::trim(&js::string_or_empty(e.get("name")).replace("", "")), 60).chars().collect::<String>().pipe_or("이름 없음"),
                author: clean_author(e.get("author")),
                lines: count(e.get("lines")),
                idle: count(e.get("idleLines")),
                parts: e.get("parts").and_then(Value::as_array).map(Vec::len).unwrap_or(0),
                sound: e.get("sound").and_then(Value::as_str).is_some_and(|s| s.starts_with("data:")),
                line_sounds: e.get("lineSoundFiles").and_then(Value::as_object).map(|m| m.len()).unwrap_or(0),
                edit_lock: prot && js::is_true(e.get("editLock")),
                body: img("body"),
                head1: img("head1"),
            }
        })
        .collect();
    Ok(Peek { app, prot, locked, owner, mine, chars })
}

trait PipeOr {
    fn pipe_or(self, d: &str) -> String;
}
impl PipeOr for String {
    fn pipe_or(self, d: &str) -> String {
        if self.is_empty() { d.to_string() } else { self }
    }
}
