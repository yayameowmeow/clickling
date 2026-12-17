// SPDX-License-Identifier: GPL-3.0-or-later
//! Sound: synthesized click voices, custom click files, per-line sounds and
//! reminder chimes. Audio failures are never fatal: without an output device
//! everything is silently skipped.

use rodio::buffer::SamplesBuffer;
use rodio::{Decoder, MixerDeviceSink, Player, Source};
use std::collections::HashMap;
use std::num::NonZero;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const SR: u32 = 48000;

/// Decoded PCM (interleaved).
#[derive(Clone)]
pub struct Pcm {
    pub channels: u16,
    pub rate: u32,
    pub data: Arc<Vec<f32>>,
}

impl Pcm {
    pub fn duration(&self) -> f64 {
        self.data.len() as f64 / self.channels.max(1) as f64 / self.rate.max(1) as f64
    }
    fn slice(&self, a: f64, b: f64, gain: f32) -> SamplesBuffer {
        let ch = self.channels.max(1) as usize;
        let frames = self.data.len() / ch;
        let fa = ((a * self.rate as f64) as usize).min(frames);
        let fb = if b > a { ((b * self.rate as f64) as usize).min(frames) } else { frames };
        let v: Vec<f32> = self.data[fa * ch..fb.max(fa) * ch].iter().map(|s| s * gain).collect();
        SamplesBuffer::new(NonZero::new(self.channels.max(1)).unwrap(), NonZero::new(self.rate.max(1)).unwrap(), v)
    }
}

pub fn decode_file(path: &Path) -> Option<Pcm> {
    let bytes = std::fs::read(path).ok()?;
    decode_bytes(bytes)
}

pub fn decode_bytes(bytes: Vec<u8>) -> Option<Pcm> {
    let dec = Decoder::new(std::io::Cursor::new(bytes)).ok()?;
    let channels = dec.channels().get();
    let rate = dec.sample_rate().get();
    let data: Vec<f32> = dec.take(rate as usize * channels as usize * 600).collect();
    Some(Pcm { channels, rate, data: Arc::new(data) })
}

// ---------------------------------------------------------------------------
// synthesis (mirrors the WebAudio voices of the original)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
enum Wave {
    Sine,
    Square,
    Triangle,
}

struct Voice {
    wave: Wave,
    f0: f32,
    f1: Option<f32>,
    dur: f32,
    gain: f32,
    attack: f32,
    at: f32,
}

fn v(wave: Wave, f0: f32, f1: Option<f32>, dur: f32, gain: f32, attack: f32) -> Voice {
    Voice { wave, f0, f1, dur, gain, attack, at: 0.0 }
}

fn poly_blep(t: f32, dt: f32) -> f32 {
    if t < dt {
        let t = t / dt;
        t + t - t * t - 1.0
    } else if t > 1.0 - dt {
        let t = (t - 1.0) / dt;
        t * t + t + t + 1.0
    } else {
        0.0
    }
}

/// Exponential ramp from a to b over [t0, t1] (WebAudio semantics).
fn exp_ramp(a: f32, b: f32, t: f32, t0: f32, t1: f32) -> f32 {
    if t1 <= t0 {
        return b;
    }
    a * (b / a).powf(((t - t0) / (t1 - t0)).clamp(0.0, 1.0))
}

fn render_voice(out: &mut Vec<f32>, vc: &Voice) {
    let n_end = ((vc.at + vc.dur + 0.02) * SR as f32) as usize;
    if out.len() < n_end {
        out.resize(n_end, 0.0);
    }
    let start = (vc.at * SR as f32) as usize;
    let peak = vc.gain.max(2e-4);
    let mut phase = 0.0f32;
    for i in start..n_end {
        let t = (i - start) as f32 / SR as f32;
        let f = match vc.f1 {
            Some(f1) if t < vc.dur => exp_ramp(vc.f0, f1, t, 0.0, vc.dur),
            Some(f1) => f1,
            None => vc.f0,
        };
        let g = if t < vc.attack { exp_ramp(1e-4, peak, t, 0.0, vc.attack) } else { exp_ramp(peak, 1e-4, t, vc.attack, vc.dur) };
        let dt = f / SR as f32;
        let s = match vc.wave {
            Wave::Sine => (phase * std::f32::consts::TAU).sin(),
            Wave::Square => {
                let mut s = if phase < 0.5 { 1.0 } else { -1.0 };
                s += poly_blep(phase, dt);
                s -= poly_blep((phase + 0.5).fract(), dt);
                s
            }
            Wave::Triangle => 1.0 - 4.0 * (phase - 0.5).abs(),
        };
        out[i] += s * g;
        phase = (phase + dt).fract();
    }
}

fn render_noise(out: &mut Vec<f32>, dur: f32, freq: f32, gain: f32) {
    let n = (dur * SR as f32) as usize;
    if out.len() < n + (0.02 * SR as f32) as usize {
        out.resize(n + (0.02 * SR as f32) as usize, 0.0);
    }
    // RBJ highpass; WebAudio interprets Q for highpass in dB.
    let q = 10f32.powf(0.8 / 20.0);
    let w0 = std::f32::consts::TAU * freq / SR as f32;
    let alpha = w0.sin() / (2.0 * q);
    let cw = w0.cos();
    let (b0, b1, b2) = ((1.0 + cw) / 2.0, -(1.0 + cw), (1.0 + cw) / 2.0);
    let (a0, a1, a2) = (1.0 + alpha, -2.0 * cw, 1.0 - alpha);
    let (mut x1, mut x2, mut y1, mut y2) = (0.0, 0.0, 0.0, 0.0);
    for i in 0..n {
        let x = (rand::random::<f32>() * 2.0 - 1.0) * (1.0 - i as f32 / n as f32);
        let y = (b0 * x + b1 * x1 + b2 * x2 - a1 * y1 - a2 * y2) / a0;
        x2 = x1;
        x1 = x;
        y2 = y1;
        y1 = y;
        out[i] += y * gain;
    }
}

/// Synthesize a click voice. `kind` is a soundType; `up` the release phase.
pub fn synth(kind: &str, up: bool, vol: f32) -> Option<Vec<f32>> {
    use Wave::*;
    let l = vol * if up { 0.65 } else { 1.0 };
    let mut out = Vec::new();
    let voices: Vec<Voice> = match (kind, up) {
        ("tock", false) => vec![v(Sine, 900.0, Some(520.0), 0.06, 0.5 * l, 0.002)],
        ("tock", true) => vec![v(Sine, 620.0, Some(420.0), 0.06, 0.5 * l, 0.002)],
        ("pop", false) => vec![v(Sine, 380.0, Some(1300.0), 0.045, 0.45 * l, 0.002)],
        ("pop", true) => vec![v(Sine, 900.0, Some(500.0), 0.03, 0.18 * l, 0.002)],
        ("beep", false) => vec![v(Triangle, 1320.0, None, 0.06, 0.32 * l, 0.004)],
        ("beep" | "bell" | "blip", true) => return None,
        ("wood", false) => vec![v(Sine, 980.0, Some(880.0), 0.09, 0.55 * l, 0.002), v(Triangle, 2450.0, None, 0.03, 0.12 * l, 0.002)],
        ("wood", true) => vec![v(Sine, 760.0, Some(700.0), 0.05, 0.55 * l, 0.002), v(Triangle, 1900.0, None, 0.03, 0.12 * l, 0.002)],
        ("type", false) => {
            render_noise(&mut out, 0.03, 2200.0, 0.7 * l);
            vec![v(Square, 180.0, None, 0.02, 0.08 * l, 0.002)]
        }
        ("type", true) => {
            render_noise(&mut out, 0.018, 3500.0, 0.35 * l);
            vec![]
        }
        ("bell", false) => vec![v(Sine, 2093.0, None, 0.45, 0.22 * l, 0.003), v(Sine, 3136.0, None, 0.3, 0.1 * l, 0.003)],
        ("blip", false) => vec![v(Square, 300.0, Some(980.0), 0.07, 0.14 * l, 0.002)],
        ("soft", false) => vec![v(Sine, 230.0, Some(140.0), 0.09, 0.7 * l, 0.006)],
        ("soft", true) => vec![v(Sine, 180.0, Some(130.0), 0.09, 0.7 * l, 0.006)],
        (_, false) => vec![v(Square, 1750.0, Some(962.5), 0.035, 0.16 * vol, 0.0005)],
        (_, true) => vec![v(Square, 1150.0, Some(632.5), 0.028, 0.11 * vol, 0.0005)],
    };
    for vc in &voices {
        render_voice(&mut out, vc);
    }
    Some(out)
}

/// A random playback speed for one click with up to ±`percent` % pitch
/// variation (the soundPitch setting, 0-30).
pub fn random_pitch(percent: f64) -> f32 {
    let n = (percent / 100.0).clamp(0.0, 0.5) as f32;
    if n <= 0.0 { 1.0 } else { 1.0 + rand::random_range(-n..=n) }
}

/// Reminder alert melodies (SoundKit.alert).
pub fn alert(kind: &str, vol: f32) -> Vec<f32> {
    use Wave::*;
    let mut out = Vec::new();
    let mut note = |wave: Wave, f: f32, at: f32, dur: f32, gain: f32, attack: f32| {
        let at = at + 0.02;
        render_voice(&mut out, &Voice { at, ..v(wave, f, None, dur, gain * vol, attack) });
        render_voice(&mut out, &Voice { at, ..v(wave, 2.0 * f, None, 0.6 * dur, 0.18 * gain * vol, attack) });
    };
    match kind {
        "bell" => {
            for at in [0.0, 0.42] {
                note(Sine, 1568.0, at, 1.1, 0.26, 0.003);
                note(Sine, 3951.0, at, 0.6, 0.07, 0.003);
            }
        }
        "marimba" => {
            for (i, f) in [523.0, 659.0, 784.0].iter().enumerate() {
                note(Triangle, *f, 0.14 * i as f32, 0.32, 0.42, 0.002);
            }
        }
        "soft" => {
            for (i, f) in [440.0, 554.0, 659.0].iter().enumerate() {
                note(Sine, *f, 0.32 * i as f32, 0.75, 0.3, 0.09);
            }
        }
        _ => {
            note(Sine, 1319.0, 0.0, 0.7, 0.32, 0.003);
            note(Sine, 1047.0, 0.34, 0.95, 0.32, 0.003);
        }
    }
    out
}

pub struct Audio {
    sink: Option<MixerDeviceSink>,
    tried: bool,
    cache: HashMap<PathBuf, Pcm>,
    order: Vec<PathBuf>,
    line: Option<Player>,
    pub muted: bool,
}

impl Default for Audio {
    fn default() -> Self {
        Audio { sink: None, tried: false, cache: HashMap::new(), order: Vec::new(), line: None, muted: false }
    }
}

impl Audio {
    fn mixer(&mut self) -> Option<&rodio::mixer::Mixer> {
        if !self.tried {
            self.tried = true;
            match rodio::DeviceSinkBuilder::open_default_sink() {
                Ok(mut s) => {
                    s.log_on_drop(false);
                    self.sink = Some(s);
                }
                Err(e) => log::info!("no audio output: {e}"),
            }
        }
        self.sink.as_ref().map(|s| s.mixer())
    }

    fn play_buf<S: Source + Send + 'static>(&mut self, buf: S) {
        if self.muted {
            return;
        }
        if let Some(m) = self.mixer() {
            m.add(buf);
        }
    }

    pub fn play_mono(&mut self, samples: Vec<f32>) {
        self.play_buf(SamplesBuffer::new(NonZero::new(1).unwrap(), NonZero::new(SR).unwrap(), samples));
    }

    /// Play at `pitch` times the speed (a record played faster or slower).
    fn play_pitched(&mut self, buf: SamplesBuffer, pitch: f32) {
        if (pitch - 1.0).abs() < 1e-3 {
            self.play_buf(buf);
        } else {
            self.play_buf(buf.speed(pitch));
        }
    }

    /// Play a click voice; `pitch` as from `random_pitch`.
    pub fn click(&mut self, kind: &str, up: bool, vol: f32, pitch: f32) {
        if let Some(s) = synth(kind, up, vol) {
            self.play_pitched(SamplesBuffer::new(NonZero::new(1).unwrap(), NonZero::new(SR).unwrap(), s), pitch);
        }
    }

    pub fn load(&mut self, path: &Path) -> Option<Pcm> {
        if let Some(p) = self.cache.get(path) {
            return Some(p.clone());
        }
        let pcm = decode_file(path)?;
        self.cache.insert(path.to_path_buf(), pcm.clone());
        self.order.push(path.to_path_buf());
        if self.order.len() > 80 {
            let old = self.order.remove(0);
            self.cache.remove(&old);
        }
        Some(pcm)
    }

    /// Play a custom click file at `pitch` (as from `random_pitch`); returns
    /// its duration in seconds.
    pub fn file(&mut self, path: &Path, vol: f32, pitch: f32) -> Option<f64> {
        let pcm = self.load(path)?;
        let d = pcm.duration() / pitch.max(0.1) as f64;
        self.play_pitched(pcm.slice(0.0, 0.0, vol.clamp(0.0, 1.0)), pitch);
        Some(d)
    }

    /// Play a line sound from `a` to `b` seconds (b = 0: to the end); stops
    /// the previous line sound. Returns the played duration in seconds.
    pub fn line(&mut self, path: &Path, a: f64, b: f64, gain: f32) -> Option<f64> {
        let pcm = self.load(path)?;
        let end = if b > a { b.min(pcm.duration()) } else { pcm.duration() };
        let dur = (end - a).max(0.0);
        if let Some(p) = self.line.take() {
            p.stop();
        }
        if self.muted {
            return Some(dur);
        }
        let m = self.mixer()?;
        let p = Player::connect_new(m);
        p.append(pcm.slice(a, end, gain.clamp(0.0, 4.0)));
        self.line = Some(p);
        Some(dur)
    }

    pub fn chime(&mut self, kind: &str, vol: f32) {
        let s = alert(kind, vol);
        self.play_mono(s);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn synth_lengths() {
        let s = super::synth("click", false, 0.45).unwrap();
        assert!((s.len() as f32 / 48000.0 - 0.055).abs() < 0.002);
        assert!(s.iter().all(|x| x.abs() <= 1.0));
        assert!(super::synth("beep", true, 1.0).is_none());
    }

    #[test]
    fn pitch_variation() {
        use rodio::Source;
        assert_eq!(super::random_pitch(0.0), 1.0);
        let p: Vec<f32> = (0..200).map(|_| super::random_pitch(30.0)).collect();
        assert!(p.iter().all(|x| (0.7..=1.3).contains(x)));
        assert!(p.iter().any(|x| *x < 0.9) && p.iter().any(|x| *x > 1.1));
        let s = super::synth("click", false, 0.45).unwrap();
        let buf = rodio::buffer::SamplesBuffer::new(std::num::NonZero::new(1).unwrap(), std::num::NonZero::new(super::SR).unwrap(), s);
        assert_eq!(buf.speed(1.25).sample_rate().get(), 60000);
    }
}
