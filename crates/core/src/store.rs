// SPDX-License-Identifier: GPL-3.0-or-later
//! The on-disk character store: `<data>/characters/<id>/character.json` plus
//! image/sound files, the same layout BUG Clicker uses.

use crate::js::{self, Obj};
use crate::model::{self, normalize, safe_id};
use crate::protect::{LocalIdentity, RestKey};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub fn sniff_mime(b: &[u8]) -> &'static str {
    if b.len() < 12 {
        ""
    } else if b[0] == 0x89 && b[1] == b'P' {
        "image/png"
    } else if b[0] == 0xff && b[1] == 0xd8 {
        "image/jpeg"
    } else if &b[0..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        "image/webp"
    } else if &b[0..4] == b"GIF8" {
        "image/gif"
    } else {
        ""
    }
}

pub fn is_apng(b: &[u8]) -> bool {
    if b.len() < 33 || &b[..8] != b"\x89PNG\r\n\x1a\n" {
        return false;
    }
    let mut t = 8;
    while t + 8 <= b.len() {
        let len = u32::from_be_bytes(b[t..t + 4].try_into().unwrap()) as usize;
        match &b[t + 4..t + 8] {
            b"acTL" => return true,
            b"IDAT" | b"IEND" => return false,
            _ => {}
        }
        t += 12 + len;
    }
    false
}

pub fn gif_frames(e: &[u8]) -> usize {
    if e.len() < 13 || &e[..4] != b"GIF8" {
        return 0;
    }
    let mut t = 13;
    if e[10] & 128 != 0 {
        t += 3 * (1 << (1 + (e[10] & 7)));
    }
    let skip = |t: &mut usize| {
        while *t < e.len() {
            let r = e[*t] as usize;
            *t += 1;
            if r == 0 {
                return;
            }
            *t += r;
        }
    };
    let mut n = 0;
    while t < e.len() {
        let r = e[t];
        t += 1;
        match r {
            59 => break,
            33 => {
                t += 1;
                skip(&mut t);
            }
            44 => {
                n += 1;
                if t + 9 > e.len() {
                    break;
                }
                let f = e[t + 8];
                t += 9;
                if f & 128 != 0 {
                    t += 3 * (1 << (1 + (f & 7)));
                }
                t += 1;
                skip(&mut t);
            }
            _ => break,
        }
    }
    n
}

pub fn is_animated(b: &[u8]) -> bool {
    gif_frames(b) > 1 || is_apng(b)
}

/// Max size of an animated character image, and of a static one before it is shrunk.
pub const MAX_IMG: usize = 8 * 1024 * 1024;
pub const MAX_SOUND: usize = 2 * 1024 * 1024;
pub const MAX_FONT: usize = 12 * 1024 * 1024;
pub const MAX_BB_IMG: usize = 2 * 1024 * 1024;

pub struct Store {
    pub data_dir: PathBuf,
    pub dir: PathBuf,
    pub rest: RestKey,
    pub ident: LocalIdentity,
    cache: Mutex<HashMap<String, Obj>>,
}

impl Store {
    pub fn open(data_dir: &Path) -> std::io::Result<Store> {
        let dir = data_dir.join("characters");
        std::fs::create_dir_all(&dir)?;
        let ident = LocalIdentity::detect();
        let rest = RestKey::init(data_dir, &ident);
        Ok(Store { data_dir: data_dir.to_path_buf(), dir, rest, ident, cache: Mutex::new(HashMap::new()) })
    }

    /// A store over an existing directory with a given key (e.g. another app's data).
    pub fn with_key(data_dir: &Path, rest: RestKey) -> Store {
        Store {
            data_dir: data_dir.to_path_buf(),
            dir: data_dir.join("characters"),
            rest,
            ident: LocalIdentity::detect(),
            cache: Mutex::new(HashMap::new()),
        }
    }

    pub fn ids(&self) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(&self.dir)
            .map(|rd| {
                rd.filter_map(|e| e.ok())
                    .filter(|e| e.path().is_dir())
                    .filter_map(|e| e.file_name().into_string().ok())
                    .collect()
            })
            .unwrap_or_default();
        v.sort();
        v
    }

    pub fn list(&self) -> Vec<(String, String)> {
        self.ids().into_iter().map(|id| (id.clone(), self.read(&id).get("name").and_then(Value::as_str).unwrap_or("").to_string())).collect()
    }

    pub fn exists(&self, id: &str) -> bool {
        safe_id(id) && self.dir.join(id).is_dir()
    }

    pub fn dir_of(&self, id: &str) -> PathBuf {
        self.dir.join(id)
    }

    pub fn invalidate(&self, id: &str) {
        self.cache.lock().unwrap().remove(id);
    }

    pub fn read(&self, id: &str) -> Obj {
        if !safe_id(id) {
            return normalize(None);
        }
        if let Some(c) = self.cache.lock().unwrap().get(id) {
            return c.clone();
        }
        let p = self.dir.join(id).join("character.json");
        let parse = |p: &Path| std::fs::read_to_string(p).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok());
        let mut broken = false;
        let raw = if p.exists() {
            let mut v = None;
            for _ in 0..4 {
                v = parse(&p);
                if v.is_some() {
                    break;
                }
            }
            v.or_else(|| parse(&p.with_extension("json.bak"))).or_else(|| {
                broken = true;
                None
            })
        } else {
            parse(&p.with_extension("json.bak"))
        };
        let mut o = normalize(raw.as_ref());
        if !raw.as_ref().is_some_and(|r| js::truthy_opt(r.get("name"))) {
            o.insert("name".into(), id.into());
        }
        if !broken {
            self.cache.lock().unwrap().insert(id.to_string(), o.clone());
        }
        o
    }

    /// Merge `patch` into the character and save. With `raw == false`, rig
    /// entries keep their stored image/protection (callers can't forge them).
    pub fn write(&self, id: &str, patch: &Obj, raw: bool) -> std::io::Result<Obj> {
        if !safe_id(id) {
            return Err(std::io::Error::other(format!("invalid character id: {id}")));
        }
        let cur = self.read(id);
        let mut patch = patch.clone();
        if !raw {
            if let Some(Value::Array(rig)) = patch.get("rig").cloned() {
                let cur_rig = cur.get("rig").and_then(Value::as_array).cloned().unwrap_or_default();
                let fixed: Vec<Value> = rig
                    .into_iter()
                    .map(|mut p| {
                        let prev = cur_rig.iter().find(|q| q.get("id") == p.get("id") && q.get("kind") == p.get("kind"));
                        if let Value::Object(o) = &mut p {
                            o.insert("img".into(), prev.and_then(|q| q.get("img")).cloned().unwrap_or("".into()));
                            o.insert("prot".into(), prev.and_then(|q| q.get("prot")).cloned().unwrap_or(false.into()));
                            o.insert("locked".into(), prev.and_then(|q| q.get("locked")).cloned().unwrap_or(false.into()));
                        }
                        p
                    })
                    .collect();
                patch.insert("rig".into(), Value::Array(fixed));
            }
        }
        let mut n = cur.clone();
        for (k, v) in &patch {
            n.insert(k.clone(), v.clone());
        }
        if !patch.contains_key("partOrder") && crate::rig::LAYER_KEYS.iter().any(|k| patch.contains_key(&format!("{k}Pos"))) {
            if let Some(Value::Array(order)) = cur.get("partOrder") {
                let mut e: Vec<String> = order.iter().filter_map(|x| x.as_str().map(String::from)).collect();
                for k in crate::rig::LAYER_KEYS {
                    let tok = format!("L:{k}");
                    let Some(pos) = patch.get(&format!("{k}Pos")).and_then(Value::as_str) else { continue };
                    if !e.contains(&tok) || cur.get(&format!("{k}Pos")).and_then(Value::as_str) == Some(pos) {
                        continue;
                    }
                    e.retain(|x| *x != tok);
                    let at = |e: &Vec<String>, t: &str| e.iter().position(|x| x == t).unwrap_or(e.len());
                    match pos {
                        "behindBody" => {
                            let i = at(&e, "body");
                            e.insert(i, tok)
                        }
                        "behindHead" => {
                            let i = at(&e, "head");
                            e.insert(i, tok)
                        }
                        "front" => e.push(tok),
                        _ => {}
                    }
                }
                n.insert("partOrder".into(), Value::Array(e.into_iter().map(Value::String).collect()));
            }
        }
        let o = normalize(Some(&Value::Object(n)));
        let dir = self.dir.join(id);
        std::fs::create_dir_all(&dir)?;
        if patch.contains_key("lineSounds") {
            let used: Vec<String> = o
                .get("lineSounds")
                .and_then(Value::as_object)
                .map(|m| m.values().flat_map(|a| a.as_array().cloned().unwrap_or_default()).filter_map(|x| x.get("f").and_then(Value::as_str).map(String::from)).collect())
                .unwrap_or_default();
            for f in list_files(&dir) {
                if model::line_sound_name_ok(&f) && !used.contains(&f) {
                    let _ = std::fs::remove_file(dir.join(&f));
                }
            }
        }
        let path = dir.join("character.json");
        let text = crate::json::stringify_pretty(&Value::Object(o.clone()));
        let tmp = dir.join("character.json.tmp");
        std::fs::write(&tmp, &text)?;
        if path.exists() {
            let _ = std::fs::copy(&path, dir.join("character.json.bak"));
        }
        if std::fs::rename(&tmp, &path).is_err() {
            std::fs::write(&path, &text)?;
            let _ = std::fs::remove_file(&tmp);
        }
        self.cache.lock().unwrap().insert(id.to_string(), o.clone());
        if patch.contains_key("rig") {
            self.drop_rig_files(id, &o);
        }
        Ok(o)
    }

    pub fn write_kv(&self, id: &str, pairs: &[(&str, Value)]) -> std::io::Result<Obj> {
        let mut p = Obj::new();
        for (k, v) in pairs {
            p.insert((*k).into(), v.clone());
        }
        self.write(id, &p, false)
    }

    fn drop_rig_files(&self, id: &str, o: &Obj) {
        let keep: Vec<String> = o
            .get("rig")
            .and_then(Value::as_array)
            .map(|r| r.iter().filter_map(|p| p.get("img").and_then(Value::as_str)).filter(|s| !s.is_empty()).map(String::from).collect())
            .unwrap_or_default();
        let dir = self.dir.join(id);
        for f in list_files(&dir) {
            if f.starts_with("rig_") && (f.ends_with(".png") || f.ends_with(".bcp")) && !keep.contains(&f) {
                let _ = std::fs::remove_file(dir.join(f));
            }
        }
    }

    /// Create a character folder named after `name`; returns its id.
    pub fn create(&self, name: &str) -> std::io::Result<String> {
        let mut base: String = String::new();
        let mut dash = false;
        for c in js::trim(name).chars() {
            if c.is_alphanumeric() || c == '_' || c == '-' {
                base.push(c);
                dash = false;
            } else if !dash {
                base.push('-');
                dash = true;
            }
        }
        let base = js::slice16(base.trim_matches('-'), 40);
        let mut base = if base.is_empty() { "char".to_string() } else { base };
        let reserved = ["con", "prn", "aux", "nul"];
        let lower = base.to_ascii_lowercase();
        if reserved.contains(&lower.as_str())
            || ((lower.starts_with("com") || lower.starts_with("lpt")) && lower.len() == 4 && lower.as_bytes()[3].is_ascii_digit() && lower.as_bytes()[3] != b'0')
        {
            base.push_str("-1");
        }
        let mut id = base.clone();
        let mut n = 2;
        while self.exists(&id) {
            id = format!("{base}-{n}");
            n += 1;
        }
        std::fs::create_dir(self.dir.join(&id))?;
        let nm = js::trim(name);
        self.write_kv(&id, &[("name", (if nm.is_empty() { id.as_str() } else { nm }).into()), ("lines", Value::Array(vec![]))])?;
        Ok(id)
    }

    pub fn remove(&self, id: &str) -> std::io::Result<()> {
        if !self.exists(id) {
            return Ok(());
        }
        self.invalidate(id);
        std::fs::remove_dir_all(self.dir.join(id))
    }

    /// Read a file of a character, opening `.bcp` sealed images.
    pub fn read_file(&self, id: &str, name: &str) -> Option<Vec<u8>> {
        if !safe_id(id) || name.is_empty() || name.contains(['/', '\\']) || name.contains("..") {
            return None;
        }
        let b = match std::fs::read(self.dir.join(id).join(name)) {
            Ok(b) => b,
            // A local edit always wins. Resolve only the bundled pictures,
            // never files from another character's editable directory.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let (_, bytes) = crate::sproutling::SHARED.iter().find(|(file, _)| *file == name)?;
                return (self.read(id).get("clkBase")?.as_str()? == "sproutling").then(|| bytes.to_vec());
            }
            Err(_) => return None,
        };
        if name.to_ascii_lowercase().ends_with(".bcp") { self.rest.open(&b) } else { Some(b) }
    }

    /// Image bytes of a slot (`body`, `head1`, `partTop`, `bbTL`, …).
    pub fn slot_image(&self, id: &str, c: &Obj, slot: &str) -> Option<Vec<u8>> {
        let f = c.get(slot).and_then(Value::as_str)?;
        self.read_file(id, f)
    }

    /// Store image bytes into a slot as `<slot>.<ext>` (or sealed `.bcp`).
    pub fn put_slot_image(&self, id: &str, slot: &str, bytes: &[u8], sealed: bool) -> std::io::Result<Obj> {
        let mime = sniff_mime(bytes);
        let ext = if sealed {
            "bcp"
        } else {
            match mime {
                "image/gif" => "gif",
                "image/jpeg" => "jpg",
                "image/webp" => "webp",
                _ => "png",
            }
        };
        let dir = self.dir.join(id);
        for e in ["png", "gif", "jpg", "jpeg", "webp", "bcp"] {
            let _ = std::fs::remove_file(dir.join(format!("{slot}.{e}")));
        }
        let name = format!("{slot}.{ext}");
        std::fs::write(dir.join(&name), if sealed { self.rest.seal(bytes) } else { bytes.to_vec() })?;
        self.write_kv(id, &[(slot, name.into())])
    }

    pub fn clear_slot(&self, id: &str, slot: &str) -> std::io::Result<Obj> {
        let c = self.read(id);
        if let Some(f) = c.get(slot).and_then(Value::as_str) {
            if !f.is_empty() && !f.contains(['/', '\\']) {
                let _ = std::fs::remove_file(self.dir.join(id).join(f));
            }
        }
        self.write_kv(id, &[(slot, "".into())])
    }

    /// Set the picture of a rig part (PNG only, <= 8 MiB).
    pub fn set_rig_image(&self, id: &str, rig_id: &str, png: &[u8], prot: bool, locked: bool) -> Result<(), String> {
        let c = self.read(id);
        let mut rig = c.get("rig").and_then(Value::as_array).cloned().unwrap_or_default();
        if !rig.iter().any(|p| p["id"].as_str() == Some(rig_id)) {
            return Err("no such part".into());
        }
        if sniff_mime(png) != "image/png" {
            return Err("only transparent PNG images can be used".into());
        }
        if png.len() > MAX_IMG {
            return Err("PNG images up to 8 MB only".into());
        }
        let dir = self.dir.join(id);
        for e in ["png", "bcp"] {
            let _ = std::fs::remove_file(dir.join(format!("rig_{rig_id}.{e}")));
        }
        let name = format!("rig_{rig_id}.{}", if prot { "bcp" } else { "png" });
        std::fs::write(dir.join(&name), if prot { self.rest.seal(png) } else { png.to_vec() }).map_err(|e| e.to_string())?;
        for p in rig.iter_mut() {
            if p["id"].as_str() == Some(rig_id) {
                p["img"] = name.clone().into();
                p["prot"] = prot.into();
                p["locked"] = (prot && locked).into();
            }
        }
        let mut patch = Obj::new();
        patch.insert("rig".into(), Value::Array(rig));
        self.write(id, &patch, true).map_err(|e| e.to_string())?;
        Ok(())
    }
}

pub fn list_files(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .map(|rd| rd.filter_map(|e| e.ok()).filter_map(|e| e.file_name().into_string().ok()).collect())
        .unwrap_or_default()
}

/// Default data directory (`~/.config/Clickling`, `%APPDATA%\Clickling`, …).
pub fn default_data_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    let base = std::env::var_os("APPDATA").map(PathBuf::from);
    #[cfg(target_os = "macos")]
    let base = std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support"));
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")));
    base.unwrap_or_else(|| PathBuf::from(".")).join("Clickling")
}

/// Where BUG Clicker keeps its data on this OS (for migrating characters).
pub fn bug_clicker_data_dir() -> PathBuf {
    default_data_dir().with_file_name("BUG Clicker")
}
