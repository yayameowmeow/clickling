// SPDX-License-Identifier: GPL-3.0-or-later
//! App state saved between runs (`clickling.json` in the data directory).

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// One character window on the desktop.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PetCfg {
    /// Instance id ("pet1", "pet2", …).
    pub id: String,
    pub char_id: String,
    /// Window top-left in points; `None` = resting spot.
    pub x: Option<f32>,
    pub y: Option<f32>,
    /// Scale at the last placement. Older profiles use the launch scale.
    pub position_ppp: Option<f32>,
    pub size: f32,
    pub flip: bool,
    pub lock: bool,
    pub always_on_top: bool,
    pub click_through: bool,
    pub mute: bool,
    pub music: bool,
    pub typing: bool,
    /// OBS chroma-key background `#rrggbb`, or "".
    pub key_bg: String,
}

impl Default for PetCfg {
    fn default() -> Self {
        PetCfg {
            id: String::new(),
            char_id: "default".into(),
            x: None,
            y: None,
            position_ppp: None,
            size: 160.0,
            flip: false,
            lock: false,
            always_on_top: true,
            click_through: true,
            mute: false,
            music: false,
            typing: false,
            key_bg: String::new(),
        }
    }
}

/// Per-character remembered pet settings (no position).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Remembered {
    pub size: Option<f32>,
    pub flip: bool,
    pub lock: bool,
    pub always_on_top: bool,
    pub click_through: bool,
    pub mute: bool,
    pub music: bool,
    pub typing: bool,
    pub key_bg: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct React {
    /// Beat sensitivity 1–10.
    pub sense: u8,
    /// React on every Nth key.
    pub key_every: u8,
    /// ms; positive = earlier
    pub beat_offset: i32,
    /// Input device name ("" = system output loopback/monitor).
    pub device: String,
    /// 0 = auto
    pub gain: u8,
}

impl Default for React {
    fn default() -> Self {
        React { sense: 5, key_every: 1, beat_offset: 0, device: String::new(), gain: 0 }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Ui {
    /// "dark" | "light"
    pub bubble_theme: String,
    /// "radial" | "native"
    pub menu_style: String,
    pub lite: bool,
    /// Most frames per second a window draws; 0 = no limit (heavy).
    pub fps_limit: u32,
    /// Limit each window to its monitor's refresh rate instead of `fps_limit`.
    pub fps_monitor: bool,
    pub reduce_motion: bool,
    pub rest_idle: bool,
    pub rest_min: u32,
    /// Ghost mode: every pet is click-through.
    pub ghost: bool,
    pub confirm_quit: bool,
    pub lock_tap: bool,
    /// "manual" | "click"
    pub order: String,
    /// Capture folder ("" = Pictures/Clickling).
    pub cap_dir: String,
    /// GIF length in seconds (3 or 5).
    pub gif_len: u32,
    /// "dark" | "clear"
    pub gif_bg: String,
    pub gif_square: bool,
    /// Also save each GIF frame as a PNG.
    pub gif_frames: bool,
    pub lang: String,
    /// "dark" | "light" | "system"
    pub theme: String,
    /// Show the settings window at startup.
    pub open_on_start: bool,
    pub last_dir: String,
}

impl Default for Ui {
    fn default() -> Self {
        Ui {
            bubble_theme: "dark".into(),
            menu_style: "radial".into(),
            lite: false,
            fps_limit: 60,
            fps_monitor: false,
            reduce_motion: false,
            rest_idle: true,
            rest_min: 5,
            ghost: false,
            confirm_quit: false,
            lock_tap: true,
            order: "manual".into(),
            cap_dir: String::new(),
            gif_len: 3,
            gif_bg: "dark".into(),
            gif_square: true,
            gif_frames: false,
            lang: String::new(),
            theme: "system".into(),
            open_on_start: true,
            last_dir: String::new(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Rotate {
    pub on: bool,
    pub pool: Vec<String>,
    pub count: u8,
    /// "start" | "hour" | "6h" | "day"
    pub every: String,
    pub pairs: BTreeMap<String, String>,
    pub slot: String,
    pub shown: Vec<String>,
}

impl Default for Rotate {
    fn default() -> Self {
        Rotate { on: false, pool: Vec::new(), count: 1, every: "start".into(), pairs: BTreeMap::new(), slot: String::new(), shown: Vec::new() }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Prefs {
    pub react: React,
    pub ui: Ui,
    pub rotate: Rotate,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct State {
    pub pets: Vec<PetCfg>,
    pub next_id: u32,
    pub launch_at_login: bool,
    pub onboarded: bool,
    /// Remember the one-time addition even after the user deletes or renames it.
    pub sproutling_eyes: Option<String>,
    pub prefs: Prefs,
    pub reminders: crate::remind::Reminder,
    pub char_pet: BTreeMap<String, Remembered>,
}

impl Default for State {
    fn default() -> Self {
        State {
            pets: Vec::new(),
            next_id: 1,
            launch_at_login: false,
            onboarded: false,
            sproutling_eyes: None,
            prefs: Prefs::default(),
            reminders: Default::default(),
            char_pet: BTreeMap::new(),
        }
    }
}

impl State {
    pub fn path(data_dir: &Path) -> PathBuf {
        data_dir.join("clickling.json")
    }

    pub fn load(data_dir: &Path) -> State {
        let p = Self::path(data_dir);
        let read = |p: &Path| std::fs::read_to_string(p).ok().and_then(|s| serde_json::from_str::<State>(&s).ok());
        let mut s = read(&p).or_else(|| read(&p.with_extension("json.bak"))).unwrap_or_default();
        s.normalize();
        s
    }

    pub fn normalize(&mut self) {
        for p in &mut self.pets {
            p.size = p.size.round().clamp(48.0, 640.0);
            if !p.key_bg.is_empty() && !is_hex6(&p.key_bg) {
                p.key_bg.clear();
            }
        }
        self.reminders.normalize();
        let r = &mut self.prefs.react;
        r.sense = r.sense.clamp(1, 10);
        r.key_every = r.key_every.clamp(1, 10);
        r.beat_offset = r.beat_offset.clamp(-200, 200);
        r.gain = r.gain.min(100);
        let u = &mut self.prefs.ui;
        if ![1, 3, 5, 10, 30].contains(&u.rest_min) {
            u.rest_min = 5;
        }
        if u.menu_style != "native" {
            u.menu_style = "radial".into();
        }
        let ro = &mut self.prefs.rotate;
        ro.count = ro.count.clamp(1, 10);
        if !["start", "hour", "6h", "day"].contains(&ro.every.as_str()) {
            ro.every = "day".into();
        }
        let mut max = 0;
        for p in &self.pets {
            if let Some(n) = p.id.strip_prefix("pet").and_then(|n| n.parse::<u32>().ok()) {
                max = max.max(n);
            }
        }
        self.next_id = self.next_id.max(max + 1);
    }

    pub fn save(&self, data_dir: &Path) -> std::io::Result<()> {
        let p = Self::path(data_dir);
        let text = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        let tmp = p.with_extension("json.tmp");
        std::fs::write(&tmp, text)?;
        if p.exists() {
            let _ = std::fs::copy(&p, p.with_extension("json.bak"));
        }
        std::fs::rename(tmp, p)
    }

    pub fn new_pet(&mut self, char_id: &str, start_size: f32) -> PetCfg {
        let id = format!("pet{}", self.next_id);
        self.next_id += 1;
        let mut p = PetCfg { id, char_id: char_id.to_string(), ..Default::default() };
        self.recall_into(&mut p, start_size);
        p
    }

    /// Apply the remembered settings of `p.char_id` (never the position).
    pub fn recall_into(&self, p: &mut PetCfg, start_size: f32) {
        if let Some(r) = self.char_pet.get(&p.char_id) {
            p.flip = r.flip;
            p.lock = r.lock;
            p.always_on_top = r.always_on_top;
            p.click_through = r.click_through;
            p.mute = r.mute;
            p.music = r.music;
            p.typing = r.typing;
            p.key_bg = r.key_bg.clone();
            if let Some(s) = r.size {
                p.size = s;
            } else if start_size > 0.0 {
                p.size = start_size;
            }
        } else if start_size > 0.0 {
            p.size = start_size;
        }
    }

    pub fn remember(&mut self, p: &PetCfg) {
        self.char_pet.insert(
            p.char_id.clone(),
            Remembered {
                size: Some(p.size),
                flip: p.flip,
                lock: p.lock,
                always_on_top: p.always_on_top,
                click_through: p.click_through,
                mute: p.mute,
                music: p.music,
                typing: p.typing,
                key_bg: p.key_bg.clone(),
            },
        );
    }
}

pub fn is_hex6(s: &str) -> bool {
    s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|c| c.is_ascii_hexdigit())
}
