// SPDX-License-Identifier: GPL-3.0-or-later
//! Animation helpers: CSS easing curves, keyframe tracks, tweens.

/// CSS `cubic-bezier(x1, y1, x2, y2)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ease(pub f32, pub f32, pub f32, pub f32);

impl Ease {
    pub const LINEAR: Ease = Ease(0.0, 0.0, 1.0, 1.0);
    pub const EASE: Ease = Ease(0.25, 0.1, 0.25, 1.0);
    pub const IN: Ease = Ease(0.42, 0.0, 1.0, 1.0);
    pub const OUT: Ease = Ease(0.0, 0.0, 0.58, 1.0);
    pub const IN_OUT: Ease = Ease(0.42, 0.0, 0.58, 1.0);

    pub fn at(&self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        if *self == Ease::LINEAR || t == 0.0 || t == 1.0 {
            return t;
        }
        let Ease(x1, y1, x2, y2) = *self;
        let bx = |s: f32| 3.0 * x1 * s * (1.0 - s) * (1.0 - s) + 3.0 * x2 * s * s * (1.0 - s) + s * s * s;
        let by = |s: f32| 3.0 * y1 * s * (1.0 - s) * (1.0 - s) + 3.0 * y2 * s * s * (1.0 - s) + s * s * s;
        let dx = |s: f32| 3.0 * x1 * (1.0 - s) * (1.0 - s) + 6.0 * (x2 - x1) * s * (1.0 - s) + 3.0 * (1.0 - x2) * s * s;
        // Newton, then bisection fallback.
        let mut s = t;
        for _ in 0..8 {
            let e = bx(s) - t;
            if e.abs() < 1e-5 {
                return by(s);
            }
            let d = dx(s);
            if d.abs() < 1e-6 {
                break;
            }
            s = (s - e / d).clamp(0.0, 1.0);
        }
        let (mut lo, mut hi) = (0.0f32, 1.0f32);
        for _ in 0..30 {
            s = 0.5 * (lo + hi);
            if bx(s) < t { lo = s } else { hi = s }
        }
        by(s)
    }
}

pub fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
pub fn smoother(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * t * (t * (6.0 * t - 15.0) + 10.0)
}
pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// A keyframe: offset 0..1, values, easing used from this frame to the next.
#[derive(Clone, Debug)]
pub struct Key<const N: usize> {
    pub at: f32,
    pub v: [f32; N],
    pub ease: Ease,
}

pub fn key<const N: usize>(at: f32, v: [f32; N], ease: Ease) -> Key<N> {
    Key { at, v, ease }
}

/// A one-shot keyframe animation (Web Animations style, fill none).
#[derive(Clone, Debug)]
pub struct Track<const N: usize> {
    pub keys: Vec<Key<N>>,
    pub start: f64,
    pub dur: f64,
    /// Overall timing function applied to progress before keyframe lookup.
    pub timing: Ease,
    pub looped: bool,
}

impl<const N: usize> Track<N> {
    pub fn new(keys: Vec<Key<N>>, start: f64, dur: f64) -> Self {
        // The caller supplies seconds, including sub-second taps and bobs.
        Track { keys, start, dur: dur.max(0.001), timing: Ease::LINEAR, looped: false }
    }
    pub fn timing(mut self, e: Ease) -> Self {
        self.timing = e;
        self
    }
    pub fn looped(mut self) -> Self {
        self.looped = true;
        self
    }
    pub fn done(&self, now: f64) -> bool {
        !self.looped && now >= self.start + self.dur
    }
    pub fn progress(&self, now: f64) -> f32 {
        let p = (now - self.start) / self.dur;
        if self.looped { p.rem_euclid(1.0) as f32 } else { p.clamp(0.0, 1.0) as f32 }
    }
    /// Values at `now`; `None` once finished (or before start).
    pub fn sample(&self, now: f64) -> Option<[f32; N]> {
        if now < self.start || self.done(now) || self.keys.is_empty() {
            return None;
        }
        let p = self.timing.at(self.progress(now));
        Some(sample_keys(&self.keys, p))
    }
}

pub fn sample_keys<const N: usize>(keys: &[Key<N>], p: f32) -> [f32; N] {
    if p <= keys[0].at {
        return keys[0].v;
    }
    for w in keys.windows(2) {
        let (a, b) = (&w[0], &w[1]);
        if p <= b.at {
            let span = (b.at - a.at).max(1e-6);
            let t = a.ease.at((p - a.at) / span);
            let mut out = [0.0; N];
            for i in 0..N {
                out[i] = lerp(a.v[i], b.v[i], t);
            }
            return out;
        }
    }
    keys[keys.len() - 1].v
}

/// A tween between two values with an easing curve.
#[derive(Clone, Copy, Debug)]
pub struct Tween {
    pub from: f32,
    pub to: f32,
    pub start: f64,
    pub dur: f64,
    pub ease: Ease,
}

impl Default for Tween {
    fn default() -> Self {
        Tween::fixed(0.0)
    }
}

impl Tween {
    pub fn fixed(v: f32) -> Tween {
        Tween { from: v, to: v, start: 0.0, dur: 1.0, ease: Ease::LINEAR }
    }
    pub fn value(&self, now: f64) -> f32 {
        if self.dur <= 0.0 || now >= self.start + self.dur {
            return self.to;
        }
        let t = ((now - self.start) / self.dur).clamp(0.0, 1.0) as f32;
        lerp(self.from, self.to, self.ease.at(t))
    }
    /// Retarget from the current value.
    pub fn go(&mut self, to: f32, now: f64, dur: f64, ease: Ease) {
        let cur = self.value(now);
        *self = Tween { from: cur, to, start: now, dur, ease };
    }
    pub fn moving(&self, now: f64) -> bool {
        now < self.start + self.dur && self.from != self.to
    }
}

/// `F(x) = frac(43758.5453·sin(91.731x+7.3))`, the original's deterministic noise.
pub fn noise(x: f32) -> f32 {
    let v = (43758.5453f64 * (91.731f64 * x as f64 + 7.3).sin()).fract();
    (if v < 0.0 { v + 1.0 } else { v }) as f32
}

pub fn rand_pm() -> f32 {
    rand::random::<f32>() * 2.0 - 1.0
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn short_tracks_use_seconds() {
        let t = Track::new(vec![key(0.0, [0.0], Ease::LINEAR), key(1.0, [1.0], Ease::LINEAR)], 2.0, 0.16);
        assert!((t.sample(2.08).unwrap()[0] - 0.5).abs() < 0.001);
        assert!(t.done(2.16));
        assert!((t.looped().progress(2.2) - 0.25).abs() < 0.001);
    }
    #[test]
    fn ease_endpoints() {
        for e in [Ease::EASE, Ease::IN_OUT, Ease(0.3, 1.4, 0.5, 1.0)] {
            assert!(e.at(0.0).abs() < 1e-4 && (e.at(1.0) - 1.0).abs() < 1e-4);
        }
        assert!((Ease::IN_OUT.at(0.5) - 0.5).abs() < 1e-3);
    }
}
