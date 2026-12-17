// SPDX-License-Identifier: GPL-3.0-or-later
//! Head-top dolls (partTop, partTop2, partTop3): small pictures sitting on
//! the head that hop, squash and blink.

use crate::anim::{Ease, Track, key};
use crate::assets::CharAssets;
use crate::gfx::{Affine, DrawList, Mode, TexId, Textures, premul};
use clickling_core::js::Obj;
use serde_json::Value;
use std::collections::HashMap;

pub const PREFIXES: [&str; 3] = ["partTop", "partTop2", "partTop3"];
pub const TOKENS: [&str; 3] = ["top", "top2", "top3"];

#[derive(Clone)]
struct Cfg {
    on: bool,
    size: f32,
    x: f32,
    y: f32,
    hop: f32,
    soft: f32,
    squish: f32,
    every: f32,
    press: bool,
    when_up: bool,
    beat: bool,
    typ: bool,
    sh_on: bool,
    sh_shape: String,
    sh_color: [f32; 3],
    sh_alpha: f32,
    sh_size: f32,
    sh_blur: f32,
    sh_y: f32,
    sh_float: bool,
}

fn cfg(c: &Obj, p: &str) -> Cfg {
    let f = |k: &str, d: f64| c.get(&format!("{p}{k}")).and_then(Value::as_f64).unwrap_or(d) as f32;
    let b = |k: &str, d: bool| c.get(&format!("{p}{k}")).and_then(Value::as_bool).unwrap_or(d);
    let s = |k: &str, d: &str| c.get(&format!("{p}{k}")).and_then(Value::as_str).unwrap_or(d).to_string();
    let col = crate::bubble::color(&s("ShColor", "#000000")).unwrap_or(egui::Color32::BLACK);
    Cfg {
        on: b("On", true),
        size: f("Size", 100.0),
        x: f("X", 0.0),
        y: f("Y", 0.0),
        hop: f("Hop", 14.0),
        soft: f("Soft", 30.0),
        squish: f("Squish", 35.0),
        every: f("Every", 1600.0),
        press: b("Press", true),
        when_up: s("When", "down") == "up",
        beat: b("Beat", true),
        typ: b("Type", false),
        sh_on: b("ShOn", true),
        sh_shape: s("ShShape", "oval"),
        sh_color: [col.r() as f32 / 255.0, col.g() as f32 / 255.0, col.b() as f32 / 255.0],
        sh_alpha: f("ShAlpha", 0.3),
        sh_size: f("ShSize", 100.0),
        sh_blur: f("ShBlur", 3.0),
        sh_y: f("ShY", 0.0),
        sh_float: b("ShFloat", true),
    }
}

#[derive(Default)]
struct Doll {
    /// (y, sx, sy)
    anim: Option<Track<3>>,
    /// held pose while pressed (when = up) or after a down squash
    pose: Option<[f32; 3]>,
    /// (scale, opacity-mult)
    sh_anim: Option<Track<2>>,
    next_idle: f64,
    next_blink: f64,
    blink_until: f64,
    blink2: Option<f64>,
    squish_held: f32,
    pending_hop: Option<(f64, f32)>,
}

#[derive(Default)]
pub struct Dolls {
    d: [Doll; 3],
    sh_tex: HashMap<(u8, u32, u32, u32), TexId>,
    pressed: bool,
}

pub struct Env<'a> {
    pub c: &'a Obj,
    pub assets: &'a CharAssets,
    pub size: f32,
    pub now: f64,
    pub ms: f64,
    pub blink_ms: f32,
}

impl Dolls {
    fn present(env: &Env, i: usize) -> bool {
        let p = PREFIXES[i];
        env.assets.imgs.contains_key(p) && cfg(env.c, p).on
    }

    fn w(env: &Env, cf: &Cfg) -> f32 {
        0.56 * env.size * cf.size / 100.0
    }

    fn cur(&self, i: usize, now: f64) -> [f32; 3] {
        self.d[i].anim.as_ref().and_then(|a| a.sample(now)).or(self.d[i].pose).unwrap_or([0.0, 1.0, 1.0])
    }

    pub fn busy(&self, now: f64) -> bool {
        self.d.iter().any(|d| d.anim.as_ref().is_some_and(|a| !a.done(now)) || d.pending_hop.is_some())
    }

    fn hop(&mut self, i: usize, env: &Env, t: f32) {
        let cf = cfg(env.c, PREFIXES[i]);
        if t < 0.01 && cf.hop <= 0.0 {
            self.d[i].pose = None;
            return;
        }
        let k = env.size / 200.0;
        let w = Self::w(env, &cf);
        let o = (2.6 * cf.hop * k).min(1.8 * w);
        let r = cf.soft / 100.0;
        let l = (620.0 + 14.0 * cf.hop).clamp(560.0, 1300.0) as f64;
        let c0 = self.cur(i, env.now);
        let keys = vec![
            key(0.0, c0, Ease(0.2, 0.7, 0.4, 1.0)),
            key(0.08, [0.12 * o, 1.0 - 0.3 * t, 1.0 + 0.45 * t], Ease(0.2, 0.7, 0.4, 1.0)),
            key(0.40, [o, 1.0 - 0.1 * r, 1.0 + 0.14 * r], Ease(0.5, 0.0, 0.9, 0.5)),
            key(0.66, [0.0, 1.0 + 0.7 * r, 1.0 - 0.8 * r], Ease::OUT),
            key(0.80, [0.22 * o, 1.0 - 0.08 * r, 1.0 + 0.1 * r], Ease::IN),
            key(0.92, [0.0, 1.0 + 0.3 * r, 1.0 - 0.32 * r], Ease::EASE),
            key(1.0, [0.0, 1.0, 1.0], Ease::LINEAR),
        ];
        self.d[i].pose = None;
        self.d[i].anim = Some(Track::new(keys, env.now, l / 1000.0));
        if cf.sh_on && cf.sh_float && o > 0.5 {
            let m = 8f32.max(0.6 * w);
            let t2 = (1.0 - o / m).max(0.4);
            let e2 = (1.0 - 0.22 * o / m).max(0.7);
            self.d[i].sh_anim = Some(Track::new(
                vec![
                    key(0.0, [1.0, 1.0], Ease::EASE),
                    key(0.4, [t2, 0.35 + 0.5 * t2], Ease::EASE),
                    key(0.66, [1.08, 1.0], Ease::EASE),
                    key(0.8, [e2, 1.0], Ease::EASE),
                    key(1.0, [1.0, 1.0], Ease::EASE),
                ],
                env.now,
                l / 1000.0,
            ));
        }
    }

    fn bounce(&mut self, i: usize, env: &Env, kind: &str, strength: f32) {
        if self.pressed {
            return;
        }
        let cf = cfg(env.c, PREFIXES[i]);
        let k = env.size / 200.0;
        let mult = match kind {
            "press" => 1.15,
            "beat" => 0.55 * strength.clamp(0.5, 1.4),
            "key" => 0.35,
            _ => 1.0,
        };
        let o = cf.hop * k * mult;
        let r = cf.soft / 100.0 * if kind == "key" { 0.5 } else { 1.0 };
        if o < 0.5 && r < 0.01 {
            return;
        }
        if self.d[i].anim.as_ref().is_some_and(|a| !a.done(env.now)) {
            return;
        }
        let dur = (360.0 + 9.0 * cf.hop).clamp(300.0, 900.0)
            * match kind {
                "key" => 0.6,
                "beat" => 0.75,
                _ => 1.0,
            };
        let keys = vec![
            key(0.0, [0.0, 1.0, 1.0], Ease::LINEAR),
            key(0.14, [0.0, 1.0 + 0.5 * r, 1.0 - r], Ease::LINEAR),
            key(0.46, [o, 1.0 - 0.22 * r, 1.0 + 0.3 * r], Ease(0.4, 0.0, 0.8, 0.6)),
            key(0.78, [0.0, 1.0 + 0.6 * r, 1.0 - 0.7 * r], Ease::LINEAR),
            key(0.9, [0.0, 1.0 - 0.12 * r, 1.0 + 0.12 * r], Ease::LINEAR),
            key(1.0, [0.0, 1.0, 1.0], Ease::LINEAR),
        ];
        self.d[i].anim = Some(Track::new(keys, env.now, dur as f64 / 1000.0).timing(Ease::OUT));
        let w = Self::w(env, &cf);
        let t = (1.0 - o / 8f32.max(0.6 * w)).max(0.45);
        if cf.sh_on && cf.sh_float {
            self.d[i].sh_anim = Some(Track::new(
                vec![key(0.0, [1.0, 1.0], Ease::LINEAR), key(0.14, [1.06, 1.0], Ease::LINEAR), key(0.46, [t, 0.35 + 0.5 * t], Ease::LINEAR), key(0.78, [1.08, 1.0], Ease::LINEAR), key(1.0, [1.0, 1.0], Ease::LINEAR)],
                env.now,
                dur as f64 / 1000.0,
            ));
        }
    }

    pub fn press(&mut self, env: &Env) {
        self.pressed = true;
        for i in 0..3 {
            if !Self::present(env, i) {
                continue;
            }
            self.d[i].blink_until = env.now + 9.0;
            let cf = cfg(env.c, PREFIXES[i]);
            if !cf.press {
                continue;
            }
            let s = (cf.squish / 100.0).clamp(0.0, 0.5);
            let pose = [0.0, 1.0 + 0.9 * s, 1.0 - s];
            let c0 = self.cur(i, env.now);
            self.d[i].squish_held = s;
            if !cf.when_up {
                self.d[i].anim = Some(Track::new(vec![key(0.0, c0, Ease::OUT), key(1.0, pose, Ease::LINEAR)], env.now, 0.06));
                self.d[i].pose = Some(pose);
                self.d[i].pending_hop = Some((env.now + 0.06, s));
            } else {
                let k = env.size / 200.0;
                let w = Self::w(env, &cf);
                if c0[0] > 1.0 {
                    let s2 = 1f32.max((2.6 * cf.hop * k).min(1.8 * w));
                    let r = (80.0 + 160.0 * (c0[0] / s2).min(1.0).sqrt()).clamp(80.0, 240.0).round();
                    let tot = r + 70.0;
                    self.d[i].anim = Some(Track::new(
                        vec![key(0.0, c0, Ease(0.5, 0.0, 1.0, 0.6)), key(r / tot, [0.0, 1.0, 1.0], Ease::OUT), key(1.0, pose, Ease::LINEAR)],
                        env.now,
                        tot as f64 / 1000.0,
                    ));
                } else {
                    self.d[i].anim = Some(Track::new(vec![key(0.0, c0, Ease::OUT), key(1.0, pose, Ease::LINEAR)], env.now, 0.07));
                }
                self.d[i].pose = Some(pose);
            }
        }
    }

    pub fn release(&mut self, env: &Env) {
        self.pressed = false;
        for i in 0..3 {
            if !Self::present(env, i) {
                continue;
            }
            self.d[i].blink_until = env.now + 0.09;
            self.d[i].next_blink = 0.0;
            let cf = cfg(env.c, PREFIXES[i]);
            if cf.press {
                if self.d[i].pending_hop.take().is_some() || cf.when_up {
                    let s = self.d[i].squish_held;
                    self.hop(i, env, s);
                }
            }
        }
    }

    pub fn cancel_press(&mut self, env: &Env) {
        self.pressed = false;
        for i in 0..3 {
            let c0 = self.cur(i, env.now);
            self.d[i].pending_hop = None;
            self.d[i].pose = None;
            self.d[i].blink_until = 0.0;
            self.d[i].anim = Some(Track::new(vec![key(0.0, c0, Ease::OUT), key(1.0, [0.0, 1.0, 1.0], Ease::LINEAR)], env.now, 0.14));
        }
    }

    pub fn beat(&mut self, env: &Env, strength: f32) {
        for i in 0..3 {
            if Self::present(env, i) && cfg(env.c, PREFIXES[i]).beat {
                self.bounce(i, env, "beat", strength);
            }
        }
    }

    pub fn key(&mut self, env: &Env) {
        for i in 0..3 {
            if Self::present(env, i) && cfg(env.c, PREFIXES[i]).typ {
                self.bounce(i, env, "key", 1.0);
            }
        }
    }

    pub fn petting(&mut self, env: &Env) {
        for i in 0..3 {
            self.d[i].blink_until = self.d[i].blink_until.max(env.now + 0.52);
        }
    }

    /// Timers: idle hops, blinks, delayed hops. Returns the next wake time.
    pub fn tick(&mut self, env: &Env, busy: bool) -> f64 {
        let mut wake = f64::INFINITY;
        for i in 0..3 {
            if !Self::present(env, i) {
                continue;
            }
            if let Some((t, s)) = self.d[i].pending_hop {
                if env.now >= t && !self.pressed {
                    self.d[i].pending_hop = None;
                    self.hop(i, env, s);
                } else {
                    wake = wake.min(t);
                }
            }
            let cf = cfg(env.c, PREFIXES[i]);
            if cf.every >= 200.0 {
                if self.d[i].next_idle == 0.0 {
                    self.d[i].next_idle = env.now + (cf.every * (0.75 + 0.5 * rand::random::<f32>())) as f64 / 1000.0;
                }
                if env.now >= self.d[i].next_idle {
                    if !busy {
                        self.bounce(i, env, "idle", 1.0);
                    }
                    self.d[i].next_idle = env.now + (cf.every * (0.75 + 0.5 * rand::random::<f32>())) as f64 / 1000.0;
                }
                wake = wake.min(self.d[i].next_idle);
            }
            if env.assets.imgs.contains_key(&format!("{}Blink", PREFIXES[i])) {
                let d = &mut self.d[i];
                let base = env.blink_ms.max(1200.0);
                if d.next_blink == 0.0 {
                    d.next_blink = env.now + (base * (0.55 + 0.9 * rand::random::<f32>())) as f64 / 1000.0;
                }
                if !self.pressed && env.now >= d.next_blink {
                    d.blink_until = env.now + 0.12;
                    if rand::random::<f32>() < 0.25 {
                        d.blink2 = Some(env.now + 0.26);
                    }
                    d.next_blink = env.now + (base * (0.55 + 0.9 * rand::random::<f32>())) as f64 / 1000.0;
                }
                if let Some(t) = d.blink2 {
                    if env.now >= t {
                        d.blink_until = env.now + 0.11;
                        d.blink2 = None;
                    } else {
                        wake = wake.min(t);
                    }
                }
                wake = wake.min(d.next_blink).min(if d.blink_until > env.now { d.blink_until } else { f64::INFINITY });
            }
        }
        wake
    }

    fn sh_tex(&mut self, tx: &Textures, shape: u8, w: f32, h: f32, blur: f32) -> TexId {
        let key = (shape, (w.round() as u32).max(1), (h.round() as u32).max(1), (blur * 4.0).round() as u32);
        if let Some(t) = self.sh_tex.get(&key) {
            return *t;
        }
        let pad = (3.0 * blur).ceil() as u32 + 2;
        let (iw, ih) = (key.1 + 2 * pad, key.2 + 2 * pad);
        let mut a = vec![0.0f32; (iw * ih) as usize];
        let (cx, cy) = (iw as f32 / 2.0, ih as f32 / 2.0);
        for y in 0..ih {
            for x in 0..iw {
                let dx = (x as f32 + 0.5 - cx) / (key.1 as f32 / 2.0);
                let dy = (y as f32 + 0.5 - cy) / (key.2 as f32 / 2.0);
                let d = (dx * dx + dy * dy).sqrt();
                a[(y * iw + x) as usize] = if shape == 2 {
                    // radial-gradient(closest-side, #000 15%, transparent 100%)
                    (1.0 - ((d - 0.15) / 0.85).clamp(0.0, 1.0)).clamp(0.0, 1.0)
                } else if d <= 1.0 {
                    1.0
                } else {
                    0.0
                };
            }
        }
        let a = crate::img::blur(&a, iw as usize, ih as usize, blur);
        let t = tx.add(crate::img::to_pixels(crate::img::from_alpha(iw, ih, &a)), true);
        self.sh_tex.insert(key, t);
        t
    }

    /// Draw doll `i` with the head transform `hx` (stack-local → window px).
    /// `head_mask` maps window px → head1 texture uv for shadow masking.
    pub fn draw(&mut self, i: usize, env: &Env, tx: &Textures, list: &mut DrawList, hx: &Affine, head_mask: Option<(TexId, Affine)>, opacity: f32) {
        if !Self::present(env, i) {
            return;
        }
        let p = PREFIXES[i];
        let cf = cfg(env.c, p);
        let a = &env.assets;
        let k = env.size / 200.0;
        let w = Self::w(env, &cf);
        let ax = a.top_anchor[0] * env.size + cf.x * k;
        let ay = a.top_anchor[1] * env.size + cf.y * k;
        let [y, sx, sy] = self.cur(i, env.now);
        // Shadow
        if cf.sh_on {
            let ps = cf.sh_size / 100.0;
            let (shape, sw, sh) = match cf.sh_shape.as_str() {
                "png" => (3u8, w * ps, w * ps),
                "dot" => (1, 0.3 * w * ps, 0.36 * 0.3 * w * ps),
                "soft" => (2, 0.95 * w * ps, 0.34 * 0.95 * w * ps),
                _ => (0, 0.62 * w * ps, 0.27 * 0.62 * w * ps),
            };
            let top = if shape == 3 { ay - 0.85 * sh } else { ay - sh / 2.0 } + cf.sh_y * k;
            let blur = cf.sh_blur
                * k
                * match shape {
                    2 => 1.6,
                    1 => 0.5,
                    _ => 1.0,
                };
            let [ssc, sop] = self.d[i].sh_anim.as_ref().and_then(|t| t.sample(env.now)).unwrap_or([1.0, 1.0]);
            let color = premul(cf.sh_color, cf.sh_alpha * sop * opacity);
            let rect = [ax - sw / 2.0, top, sw, sh];
            let center = [ax, top + sh / 2.0];
            let xf = hx.then_apply(&Affine::about(center, &Affine::scale(ssc, ssc)));
            let mask = head_mask.as_ref().map(|(t, m)| (*t, m));
            if shape == 3 {
                if let Some(im) = a.imgs.get(&format!("{p}Sh")) {
                    let r = im.fit_rect(rect[0], rect[1], sw);
                    let r = im.expand(r, crate::assets::PAD as f32);
                    list.quad(im.tex_at(env.ms), Mode::Silhouette, r, [0.0, 0.0, 1.0, 1.0], &xf, color, mask);
                }
            } else {
                let scale = 2.0;
                let t = self.sh_tex(tx, shape, sw * scale, sh * scale, blur * scale);
                let pad = ((3.0 * blur * scale).ceil() + 2.0) / scale;
                list.quad(t, Mode::Silhouette, [rect[0] - pad, rect[1] - pad, sw + 2.0 * pad, sh + 2.0 * pad], [0.0, 0.0, 1.0, 1.0], &xf, color, mask);
            }
        }
        // Image
        let blink = self.d[i].blink_until > env.now || self.pressed;
        let im = if blink { a.imgs.get(&format!("{p}Blink")).filter(|b| !b.frames.is_empty()).or(a.imgs.get(p)) } else { a.imgs.get(p) };
        let Some(im) = im else { return };
        if im.frames.is_empty() {
            return;
        }
        let local = Affine::translate(ax, ay).then_apply(&Affine::translate(0.0, -y)).then_apply(&Affine::scale(sx, sy));
        let xf = hx.then_apply(&local);
        let r = im.fit_rect(-w / 2.0, -0.85 * w, w);
        let r = im.expand(r, crate::assets::PAD as f32);
        list.quad(im.tex_at(env.ms), Mode::Image, r, [0.0, 0.0, 1.0, 1.0], &xf, [opacity; 4], None);
    }

}
