// SPDX-License-Identifier: GPL-3.0-or-later
//! Reacting to the outside world: key presses (counted only, never read)
//! and the beat of whatever is playing on this computer.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug)]
pub enum Signal {
    Key,
    Beat { strength: f32, interval: f32 },
}

static STATUS: Mutex<String> = Mutex::new(String::new());
static SENSE: AtomicU8 = AtomicU8::new(5);
static GAIN: AtomicU8 = AtomicU8::new(0);
static OFFSET: Mutex<i32> = Mutex::new(0);
static IGNORE_UNTIL: Mutex<Option<Instant>> = Mutex::new(None);

pub fn status() -> String {
    let s = STATUS.lock().unwrap().clone();
    if s.is_empty() { "Music and typing detection start when a character has them switched on.".into() } else { s }
}

fn set_status(part: &str, text: String) {
    let mut s = STATUS.lock().unwrap();
    let mut lines: Vec<String> = s.lines().filter(|l| !l.starts_with(part)).map(String::from).collect();
    lines.push(format!("{part}{text}"));
    lines.sort();
    *s = lines.join("\n");
}

/// Ignore audio for a moment (our own click sounds).
pub fn quiet(ms: u64) {
    let until = Instant::now() + Duration::from_millis(ms.min(15000));
    let mut g = IGNORE_UNTIL.lock().unwrap();
    if g.is_none_or(|t| t < until) {
        *g = Some(until);
    }
}

pub fn set_prefs(sense: u8, gain: u8, offset: i32) {
    SENSE.store(sense.clamp(1, 10), Ordering::Relaxed);
    GAIN.store(gain.min(100), Ordering::Relaxed);
    *OFFSET.lock().unwrap() = offset;
}

pub struct Listener {
    tx: Sender<Signal>,
    pub rx: Receiver<Signal>,
    keys_on: Arc<AtomicBool>,
    music_on: Arc<AtomicBool>,
    keys_started: bool,
    music_started: bool,
    key_n: u32,
    last_key: Option<Instant>,
}

impl Default for Listener {
    fn default() -> Self {
        let (tx, rx) = channel();
        Listener { tx, rx, keys_on: Arc::new(AtomicBool::new(false)), music_on: Arc::new(AtomicBool::new(false)), keys_started: false, music_started: false, key_n: 0, last_key: None }
    }
}

impl Listener {
    /// Switch the detectors on or off as needed (threads start lazily).
    pub fn want(&mut self, keys: bool, music: bool, ctx: &egui::Context) {
        self.keys_on.store(keys, Ordering::Relaxed);
        self.music_on.store(music, Ordering::Relaxed);
        if keys && !self.keys_started {
            self.keys_started = true;
            let tx = self.tx.clone();
            let on = self.keys_on.clone();
            let ctx = ctx.clone();
            std::thread::Builder::new().name("clickling-keys".into()).spawn(move || keys_thread(tx, on, ctx)).ok();
        }
        if music && !self.music_started {
            self.music_started = true;
            let tx = self.tx.clone();
            let on = self.music_on.clone();
            let ctx = ctx.clone();
            std::thread::Builder::new().name("clickling-music".into()).spawn(move || music_thread(tx, on, ctx)).ok();
        }
        if !keys && self.keys_started {
            set_status("Typing: ", "off".into());
        }
    }

    /// Apply `keyEvery` and the 60 ms minimum gap.
    pub fn key_passes(&mut self, every: u8) -> bool {
        self.key_n += 1;
        if self.key_n % every.max(1) as u32 != 0 {
            return false;
        }
        let now = Instant::now();
        if self.last_key.is_some_and(|t| now - t < Duration::from_millis(60)) {
            return false;
        }
        self.last_key = Some(now);
        true
    }
}

// ---------------------------------------------------------------------------
// keys
// ---------------------------------------------------------------------------

fn keys_thread(tx: Sender<Signal>, on: Arc<AtomicBool>, ctx: egui::Context) {
    let send = |tx: &Sender<Signal>| {
        let _ = tx.send(Signal::Key);
        ctx.request_repaint_of(egui::ViewportId::ROOT);
    };
    #[cfg(target_os = "linux")]
    {
        match x11_keys(&tx, &on, &send) {
            Ok(()) => return,
            Err(e) => set_status("Typing: ", format!("unavailable ({e})")),
        }
    }
    #[cfg(target_os = "macos")]
    {
        set_status("Typing: ", "listening".into());
        let mut last = mac_key_count();
        loop {
            std::thread::sleep(Duration::from_millis(20));
            if !on.load(Ordering::Relaxed) {
                continue;
            }
            let n = mac_key_count();
            for _ in last..n {
                send(&tx);
            }
            last = n;
        }
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
        set_status("Typing: ", "listening".into());
        let mut down = [false; 256];
        loop {
            std::thread::sleep(Duration::from_millis(12));
            if !on.load(Ordering::Relaxed) {
                continue;
            }
            for vk in 0x08..0xFFi32 {
                // Skip mouse buttons.
                if (1..=6).contains(&vk) {
                    continue;
                }
                let s = unsafe { GetAsyncKeyState(vk) } as u16;
                let d = s & 0x8000 != 0;
                if d && !down[vk as usize] {
                    send(&tx);
                }
                down[vk as usize] = d;
            }
        }
    }
    #[allow(unreachable_code)]
    {
        let _ = (tx, on, send);
    }
}

#[cfg(target_os = "macos")]
fn mac_key_count() -> u32 {
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventSourceCounterForEventType(state: i32, ty: u32) -> u32;
    }
    // kCGEventSourceStateHIDSystemState = 1, kCGEventKeyDown = 10
    unsafe { CGEventSourceCounterForEventType(1, 10) }
}

#[cfg(target_os = "linux")]
fn x11_keys(tx: &Sender<Signal>, on: &AtomicBool, send: &dyn Fn(&Sender<Signal>)) -> Result<(), String> {
    use x11rb::connection::Connection;
    use x11rb::protocol::Event;
    use x11rb::protocol::xinput::{self, ConnectionExt as _, EventMask, XIEventMask};
    let (conn, screen) = crate::platform::x11_connect()?;
    let root = conn.setup().roots[screen].root;
    conn.xinput_xi_query_version(2, 0).map_err(|e| e.to_string())?.reply().map_err(|e| e.to_string())?;
    let mask = EventMask { deviceid: 1 /* XIAllMasterDevices */, mask: vec![XIEventMask::RAW_KEY_PRESS] };
    conn.xinput_xi_select_events(root, &[mask]).map_err(|e| e.to_string())?;
    conn.flush().map_err(|e| e.to_string())?;
    // What a Wayland desktop lets through is explained next to the status.
    set_status("Typing: ", "listening".into());
    loop {
        let ev = conn.wait_for_event().map_err(|e| e.to_string())?;
        if let Event::XinputRawKeyPress(_) = ev {
            if on.load(Ordering::Relaxed) {
                send(tx);
            }
        }
        let _ = xinput::X11_EXTENSION_NAME;
    }
}

// ---------------------------------------------------------------------------
// music
// ---------------------------------------------------------------------------

trait Source {
    fn rate(&self) -> u32;
    /// Blocks until some mono samples are available.
    fn read(&mut self, out: &mut Vec<f32>) -> bool;
}

/// PulseAudio / PipeWire: record the default output's monitor with `parec`.
#[cfg(target_os = "linux")]
struct Parec {
    child: std::process::Child,
    buf: Vec<u8>,
}

#[cfg(target_os = "linux")]
impl Parec {
    fn start() -> Option<Parec> {
        let child = std::process::Command::new("parec")
            .args(["--device=@DEFAULT_MONITOR@", "--format=float32le", "--rate=22050", "--channels=1", "--raw", "--latency-msec=20", "--client-name=Clickling"])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .ok()?;
        Some(Parec { child, buf: vec![0; 4096] })
    }
}

#[cfg(target_os = "linux")]
impl Source for Parec {
    fn rate(&self) -> u32 {
        22050
    }
    fn read(&mut self, out: &mut Vec<f32>) -> bool {
        use std::io::Read;
        let Some(so) = self.child.stdout.as_mut() else { return false };
        match so.read(&mut self.buf) {
            Ok(0) | Err(_) => false,
            Ok(n) => {
                let n = n / 4 * 4;
                out.extend(self.buf[..n].chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])));
                true
            }
        }
    }
}

#[cfg(target_os = "linux")]
impl Drop for Parec {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// cpal capture (WASAPI loopback on Windows, an input device elsewhere).
#[cfg(not(target_os = "linux"))]
struct Cpal {
    _stream: cpal::Stream,
    rx: Receiver<Vec<f32>>,
    rate: u32,
}

#[cfg(not(target_os = "linux"))]
impl Cpal {
    fn start() -> Option<Cpal> {
        use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
        let host = cpal::default_host();
        // On Windows an output device opened for input records what it plays.
        #[cfg(windows)]
        let dev = host.default_output_device()?;
        #[cfg(not(windows))]
        let dev = host.default_input_device()?;
        #[cfg(windows)]
        let cfg = dev.default_output_config().ok()?;
        #[cfg(not(windows))]
        let cfg = dev.default_input_config().ok()?;
        let ch = cfg.channels().max(1) as usize;
        let rate = cfg.sample_rate();
        let (tx, rx) = channel::<Vec<f32>>();
        let stream = dev
            .build_input_stream::<f32, _, _>(
                cfg.into(),
                move |data: &[f32], _| {
                    let mono: Vec<f32> = data.chunks(ch).map(|c| c.iter().sum::<f32>() / ch as f32).collect();
                    let _ = tx.send(mono);
                },
                |e| log::warn!("audio capture: {e}"),
                None,
            )
            .ok()?;
        stream.play().ok()?;
        Some(Cpal { _stream: stream, rx, rate: rate as u32 })
    }
}

#[cfg(not(target_os = "linux"))]
impl Source for Cpal {
    fn rate(&self) -> u32 {
        self.rate
    }
    fn read(&mut self, out: &mut Vec<f32>) -> bool {
        match self.rx.recv_timeout(Duration::from_secs(3)) {
            Ok(v) => {
                out.extend(v);
                true
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => true,
            Err(_) => false,
        }
    }
}

fn open_source() -> Option<Box<dyn Source>> {
    #[cfg(target_os = "linux")]
    {
        Parec::start().map(|p| Box::new(p) as Box<dyn Source>)
    }
    #[cfg(not(target_os = "linux"))]
    {
        Cpal::start().map(|p| Box::new(p) as Box<dyn Source>)
    }
}

fn music_thread(tx: Sender<Signal>, on: Arc<AtomicBool>, ctx: egui::Context) {
    let mut ends: VecDeque<Instant> = VecDeque::new();
    loop {
        while !on.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(300));
        }
        let Some(mut src) = open_source() else {
            set_status("Music: ", "can't listen to this computer's sound (no capture device)".into());
            std::thread::sleep(Duration::from_secs(10));
            continue;
        };
        set_status("Music: ", "listening".into());
        let mut an = Analyzer::new(src.rate());
        let mut buf = Vec::new();
        let hop = hop_size(src.rate());
        let mut samples = 0u64;
        while on.load(Ordering::Relaxed) {
            if !src.read(&mut buf) {
                break;
            }
            let consumed = buf.len() / hop * hop;
            for chunk in buf[..consumed].chunks_exact(hop) {
                samples += hop as u64;
                let t = samples as f64 / src.rate() as f64;
                if let Some(sig) = an.push(chunk, t) {
                    let _ = tx.send(sig);
                    ctx.request_repaint_of(egui::ViewportId::ROOT);
                }
            }
            buf.drain(..consumed);
        }
        drop(src);
        // Pausing for idle pets is intentional. Only failures need backoff.
        if !on.load(Ordering::Relaxed) {
            set_status("Music: ", "off".into());
            continue;
        }
        let now = Instant::now();
        ends.push_back(now);
        while ends.front().is_some_and(|t| now - *t > Duration::from_secs(60)) {
            ends.pop_front();
        }
        if ends.len() >= 3 {
            set_status("Music: ", "capture keeps stopping; retrying later".into());
            std::thread::sleep(Duration::from_secs(30));
        } else {
            std::thread::sleep(Duration::from_millis(1500));
        }
    }
}

// --- analysis -------------------------------------------------------------

const N: usize = 2048;

fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let ang = -2.0 * std::f32::consts::PI / len as f32;
        let (wr, wi) = (ang.cos(), ang.sin());
        for i in (0..n).step_by(len) {
            let (mut cr, mut ci) = (1.0f32, 0.0f32);
            for k in 0..len / 2 {
                let (ar, ai) = (re[i + k], im[i + k]);
                let (br, bi) = (re[i + k + len / 2], im[i + k + len / 2]);
                let (tr, ti) = (br * cr - bi * ci, br * ci + bi * cr);
                re[i + k] = ar + tr;
                im[i + k] = ai + ti;
                re[i + k + len / 2] = ar - tr;
                im[i + k + len / 2] = ai - ti;
                let ncr = cr * wr - ci * wi;
                ci = cr * wi + ci * wr;
                cr = ncr;
            }
        }
        len <<= 1;
    }
}

/// Eight seconds of onset strengths, never the audio itself. The six bands
/// share the capture FFT. A period is one visible sway (half-time for fast music).
const BANDS: usize = 6;
const HISTORY: usize = 500;
const COAST_BEATS: f64 = 7.0;
const MIN_BPM: usize = 70;
const MAX_BPM: usize = 143;
type Frame = [f32; BANDS];

struct Tracker {
    hop: f64,
    history: VecDeque<Frame>,
    last_estimate: f64,
    period: f64,
    next: f64,
    last_match: f64,
    count: u32,
    scores: [f32; MAX_BPM + 1],
    last_sent: f64,
}

impl Tracker {
    fn new(hop: f64) -> Self {
        Self {
            hop,
            history: VecDeque::with_capacity(HISTORY),
            last_estimate: 0.0,
            period: 0.0,
            next: 0.0,
            last_match: -10.0,
            count: 0,
            scores: [0.0; MAX_BPM + 1],
            last_sent: -10.0,
        }
    }

    // Goertzel evaluates a single rhythmic frequency across all bands.
    // It only runs on the low-rate onset history, never the audio samples.
    fn periodicity(x: &[Frame], weights: Frame, angle: f32) -> f32 {
        let c = 2.0 * angle.cos();
        let mut a = [0.0; BANDS];
        let mut b = a;
        for v in x {
            for j in 0..BANDS {
                let y = v[j] + c * a[j] - b[j];
                b[j] = a[j];
                a[j] = y;
            }
        }
        (0..BANDS)
            .map(|j| {
                let energy = a[j] * a[j] + b[j] * b[j] - c * a[j] * b[j];
                energy.max(0.0).sqrt() * weights[j]
            })
            .sum()
    }

    fn estimate(&mut self, t: f64, sense: u8) -> Option<(f64, f64)> {
        let n = self.history.len();
        let mut frames = [[0.0; BANDS]; HISTORY];
        let x = &mut frames[..n];
        let mut mean = [0.0; BANDS];
        for row in &self.history {
            for j in 0..BANDS {
                mean[j] += row[j] / n as f32;
            }
        }
        // Normalize each band's variations independently. A quiet but
        // regular hi-hat has as much say as a loud syncopated bass line.
        let mut weights = [0.0; BANDS];
        for (v, raw) in x.iter_mut().zip(self.history.iter().rev()) {
            for j in 0..BANDS {
                v[j] = raw[j] - mean[j];
                weights[j] += v[j] * v[j];
            }
        }
        let mut active = 0;
        for w in &mut weights {
            if *w > 1e-6 {
                active += 1;
                *w = 1.0 / (*w * n as f32).sqrt();
            } else {
                *w = 0.0;
            }
        }
        if active == 0 {
            return None;
        }
        // Score the pulse and its two binary subdivisions together. A dotted
        // eighth pattern can win a single-lag search but lacks this support.
        let scores = &mut self.scores;
        for (bpm, score) in scores.iter_mut().enumerate().skip(MIN_BPM) {
            let angle = (std::f64::consts::TAU * self.hop * bpm as f64 / 60.0) as f32;
            let current = (0.7 * Self::periodicity(x, weights, angle)
                + Self::periodicity(x, weights, 2.0 * angle)
                + 1.25 * Self::periodicity(x, weights, 4.0 * angle))
                / active as f32;
            // Warm up for the first two evaluations, then smooth over adjacent estimates.
            *score = if n <= 116 { current } else { 0.55 * *score + 0.45 * current };
        }
        let mut peaks = [(0.0, 0); 4];
        for bpm in MIN_BPM..=MAX_BPM {
            let score = scores[bpm];
            if score < scores[bpm - 1] || (bpm < MAX_BPM && score < scores[bpm + 1]) {
                continue;
            }
            if score > peaks[3].0 {
                peaks[3] = (score, bpm);
                peaks.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
            }
        }

        let mut pulse = [0.0; HISTORY];
        for (p, v) in pulse.iter_mut().zip(x.iter()) {
            for j in 0..BANDS {
                let attack = (v[j] * weights[j] * n as f32).clamp(0.0, 4.0);
                *p += attack * attack;
            }
            *p = (*p / active as f32).sqrt();
        }
        self.align(t, sense, &pulse[..n], peaks)
    }

    fn align(&self, t: f64, sense: u8, pulse: &[f32], peaks: [(f32, usize); 4]) -> Option<(f64, f64)> {
        let n = pulse.len();
        let mut best = 0.0;
        let mut result = None;
        for (score, bpm) in peaks {
            // Wait for the strongest tempo to establish its phase before
            // starting. Faster subdivisions accumulate four hits sooner.
            if self.period == 0.0 && bpm != peaks[0].1 {
                break;
            }
            if bpm == 0 {
                break;
            }
            let period = 60.0 / bpm as f64;
            let following = self.period > 0.0 && (period - self.period).abs() < 0.05 * self.period;
            let threshold = if following { 0.24 } else { 0.345 } + (5.0 - sense as f32) * 0.009;
            // Short histories need stronger evidence to rule out a few syllables.
            if score < threshold * (320.0 / n as f32).sqrt().max(1.0) {
                continue;
            }
            let lag = period / self.hop;
            // Align to actual attacks. Short-term evidence gets a vote even
            // when the older portion of the history still has the old tempo.
            for i in 0..lag.round() as usize {
                let age = i as f64 * self.hop;
                let error = (t - age - self.next + period * 0.5).rem_euclid(period) - period * 0.5;
                if following && error.abs() > 0.12 * period {
                    continue;
                }
                let mut sum = 0.0;
                let mut hits = 0;
                let mut recent = None;
                let mut total = 0;
                for k in 0..12 {
                    let j = (i as f64 + k as f64 * lag).round() as usize;
                    if j >= n {
                        break;
                    }
                    let strength =
                        pulse[j] + 0.5 * (pulse[j.saturating_sub(1)] + pulse.get(j + 1).copied().unwrap_or_default());
                    if strength > 1.35 {
                        hits += 1;
                        if k < 2 {
                            recent.get_or_insert(k);
                        }
                    }
                    sum += strength;
                    total += 1;
                }
                let Some(k) = recent else { continue };
                if hits < (if following { 2 } else { 4 }) {
                    continue;
                }
                let rank = score + 0.025 * sum / total as f32 + if following { 0.12 } else { 0.0 };
                if rank > best {
                    best = rank;
                    result = Some((period, age + k as f64 * period));
                }
            }
        }
        result
    }

    fn push(&mut self, t: f64, flux: Frame, sense: u8) {
        if self.history.len() == HISTORY {
            self.history.pop_front();
        }
        self.history.push_back(flux);
        if self.period > 0.0 && t - self.last_match > self.period * COAST_BEATS {
            self.period = 0.0;
        }
        if t - self.last_estimate < 0.32 || self.history.len() < 96 {
            return;
        }
        self.last_estimate = t;
        let Some((p, age)) = self.estimate(t, sense) else { return };
        if self.period == 0.0 || (p - self.period).abs() >= 0.05 * self.period {
            self.period = p;
            self.next = t - age.rem_euclid(p) + p;
            self.count = 0;
        } else {
            let error = (t - age - self.next + 0.5 * p).rem_euclid(p) - 0.5 * p;
            self.period += 0.25 * (p - self.period);
            self.next += 0.25 * error;
        }
        self.last_match = t - age;
    }

    fn due(&mut self, t: f64, lead: f64, strength: f32) -> Option<Signal> {
        if self.period == 0.0 || t + lead + 0.3 * self.period < self.next {
            return None;
        }
        self.next += self.period;
        if t - self.last_sent < 0.6 * self.period {
            return None;
        }
        self.last_sent = t;
        self.count += 1;
        let accent = if self.count % 4 == 1 { 1.0 } else { 0.8 };
        let fade = ((COAST_BEATS - (t - self.last_match) / self.period) / (COAST_BEATS - 2.0)).clamp(0.0, 1.0);
        Some(Signal::Beat { strength: strength * accent * fade as f32, interval: self.period as f32 })
    }
}

struct Analyzer {
    rate: u32,
    ring: VecDeque<f32>,
    window: Vec<f32>,
    real: Vec<f32>,
    imag: Vec<f32>,
    previous: Vec<f32>,
    level: f32,
    tracker: Tracker,
    last_meter: f64,
    quiet_since: Option<f64>,
}

fn hop_size(rate: u32) -> usize {
    (rate as f32 * 0.016).round().max(1.0) as usize
}

impl Analyzer {
    fn new(rate: u32) -> Self {
        // Keep roughly the same time and bass resolution on PulseAudio
        // (22.05 kHz) and loopback devices (typically 44.1 or 48 kHz).
        let n = if rate >= 36000 { N * 2 } else { N };
        let window = (0..n).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / n as f32).cos()).collect();
        Analyzer {
            rate, level: 0.0, ring: VecDeque::with_capacity(n), previous: vec![0.0; n / 2],
            window, real: vec![0.0; n], imag: vec![0.0; n],
            tracker: Tracker::new(hop_size(rate) as f64 / rate as f64),
            last_meter: 0.0, quiet_since: None,
        }
    }

    fn push(&mut self, chunk: &[f32], t: f64) -> Option<Signal> {
        let n = self.window.len();
        for &s in chunk {
            if self.ring.len() == n { self.ring.pop_front(); }
            self.ring.push_back(s);
        }
        if self.ring.len() < n { return None; }

        let sense = SENSE.load(Ordering::Relaxed);
        let gain = GAIN.load(Ordering::Relaxed);
        let rms = (self.ring.iter().map(|x| x * x).sum::<f32>() / n as f32).sqrt();
        let floor = if gain == 0 { 0.00004 } else { 0.003 / gain as f32 };
        let quiet = rms < floor;
        // Fast attack and slow release prevent a volume change from
        // erasing the preceding beats or amplifying the gaps between them.
        self.level = rms.max(0.985 * self.level).max(floor);
        let ignoring = IGNORE_UNTIL.lock().unwrap().is_some_and(|u| Instant::now() < u);
        if quiet && t - *self.quiet_since.get_or_insert(t) > 0.45 {
            if !self.tracker.history.is_empty() {
                self.tracker.period = 0.0;
                self.tracker.history.clear();
                self.tracker.scores.fill(0.0);
                self.previous.fill(0.0);
                set_status("Music: ", "quiet".into());
            }
            return None;
        }
        if !quiet { self.quiet_since = None; }
        // Positive changes per FFT bin retain a kick over a sustained bass
        // note. Compress after measuring the change, not before. The old
        // clipped dB average lost attacks in already loud mixes.
        for (i, x) in self.ring.iter().enumerate() {
            self.real[i] = x * self.window[i];
        }
        self.imag.fill(0.0);
        fft(&mut self.real, &mut self.imag);
        let mut bands = [0.0; BANDS];
        let mut band = 0;
        let edges = [80.0, 160.0, 500.0, 1500.0, 4200.0, 10000.0];
        for (i, prev) in self.previous.iter_mut().enumerate() {
            let hz = i as f32 * self.rate as f32 / n as f32;
            if hz < 30.0 { continue; }
            while band < BANDS && hz >= edges[band] { band += 1; }
            if band == BANDS { break; }
            let mag = (self.real[i].powi(2) + self.imag[i].powi(2)).sqrt() / n as f32;
            bands[band] += (mag - *prev).max(0.0).powi(2);
            *prev = mag;
        }
        let scale = if gain == 0 { self.level } else { 1.0 / gain as f32 };
        let flux = bands.map(|energy| {
            let rise = energy.sqrt();
            if quiet || ignoring || rise < self.level * 0.001 { 0.0 } else { (rise / scale).sqrt() }
        });
        self.tracker.push(t, flux, sense);
        if t - self.last_meter > 0.5 {
            self.last_meter = t;
            let st = if self.tracker.period > 0.0 { format!("beat locked at {:.0} BPM", 60.0 / self.tracker.period) } else if quiet { "quiet".into() } else { "hearing sound".into() };
            set_status("Music: ", st);
        }
        let strength = 0.6 + 0.08 * sense as f32;
        // Capture latency plus the distance to the center of the FFT window.
        let lead = 0.02 + n as f64 / (2.0 * self.rate as f64) + *OFFSET.lock().unwrap() as f64 / 1000.0;
        self.tracker.due(t, lead, strength)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    fn replay(rate: u32, seconds: u32, sample: impl Fn(f32) -> f32) -> Vec<(f64, f32)> {
        let mut analyzer = Analyzer::new(rate);
        let hop = hop_size(rate);
        let mut beats = Vec::new();
        for i in (0..(rate * seconds) as usize).step_by(hop) {
            let t = (i + hop) as f64 / rate as f64;
            let frame: Vec<_> = (i..i + hop).map(|n| sample(n as f32 / rate as f32)).collect();
            if let Some(Signal::Beat { interval, .. }) = analyzer.push(&frame, t) {
                beats.push((t, interval));
            }
        }
        beats
    }

    #[test]
    fn finds_quiet_kicks_under_a_sustained_note_and_stops_in_silence() {
        for rate in [22050, 48000] {
            let beats = replay(rate, 10, |t| {
                if t >= 8.0 { return 0.0; }
                let phase = t % 0.5;
                let kick = (-24.0 * phase).exp() * (TAU * 65.0 * phase).sin();
                let volume = if t < 4.0 { 0.0008 } else { 0.04 };
                volume * (kick + 2.0 * (TAU * 196.0 * t).sin())
            });
            assert!(beats.len() >= 11, "{rate} Hz: {beats:?}");
            assert!(beats.iter().all(|&(t, p)| (p - 0.5).abs() < 0.03 && t < 8.6));
            // The nod should peak near the pulse after allowing for capture latency.
            assert!(beats.iter().all(|&(t, p)| ((t + 0.3 * p as f64 + 0.02 + 0.25) % 0.5 - 0.25).abs() < 0.08));
        }
    }

    #[test]
    fn steady_tone_and_irregular_bursts_do_not_start_a_dance() {
        let beats = replay(22050, 10, |t| {
            let onset = [4.2, 4.55, 5.43, 5.67, 6.91, 7.13, 8.35, 8.92, 9.67];
            let voice = onset.iter().any(|&s| t >= s && t < s + 0.12);
            if t < 4.0 { 0.2 * (TAU * 196.0 * t).sin() }
            else if voice { 0.1 * (TAU * 102.0 * t).sin() }
            else { 0.0 }
        });
        assert!(beats.is_empty(), "{beats:?}");
    }

    #[test]
    fn follows_quiet_hats_over_syncopated_bass() {
        for period in [0.48, 0.60, 0.72] {
            let beats = replay(22050, 12, |t| {
                let tick = period / 4.0;
                let step = (t / tick) as usize;
                let phase = t % tick;
                let accent = if step % 4 == 0 { 1.0 } else { 0.65 };
                let hat = 0.04 * accent * (-80.0 * phase).exp() * (TAU * 5770.0 * t).sin();
                let kick = match step % 32 {
                    0 | 3 | 6 | 10 | 12 | 15 | 17 | 22 | 24 | 27 | 28 => 0.36 * (-18.0 * phase).exp() * (TAU * 60.0 * t).sin(),
                    _ => 0.0,
                };
                hat + kick
            });
            assert!(beats.len() as f32 * period > 8.0, "{period}: {beats:?}");
            assert!(beats.iter().all(|&(_, interval)| (interval - period).abs() < 0.025), "{period}: {beats:?}");
        }
    }

    #[test]
    fn coasts_through_a_drum_break_and_fades_on_sustained_audio() {
        let mut analyzer = Analyzer::new(22050);
        let hop = hop_size(22050);
        let mut beats = Vec::new();
        for i in (0..22050 * 17).step_by(hop) {
            let t = (i + hop) as f64 / 22050.0;
            let frame: Vec<_> = (i..i + hop).map(|n| {
                let s = n as f32 / 22050.0;
                let phase = s % 0.5;
                let kick = if s < 6.0 || (8.0..12.0).contains(&s) {
                    (-24.0 * phase).exp() * (TAU * 65.0 * phase).sin()
                } else { 0.0 };
                0.08 * (kick + (TAU * 196.0 * s).sin())
            }).collect();
            if let Some(Signal::Beat { strength, .. }) = analyzer.push(&frame, t) {
                beats.push((t, strength));
            }
        }
        let middle: Vec<_> = beats.iter().filter(|(t, _)| (6.0..8.0).contains(t)).collect();
        assert_eq!(middle.len(), 4, "{beats:?}");
        assert!(middle[3].1 < middle[0].1, "{beats:?}");
        assert!(beats.iter().any(|&(t, s)| t > 9.0 && s > 0.75));
        assert!(beats.last().unwrap().0 < 15.6, "{beats:?}");
    }

    #[test]
    fn fast_music_keeps_half_time_sway() {
        let beats = replay(22050, 8, |t| {
            let phase = t % 0.375;
            0.1 * (-24.0 * phase).exp() * (TAU * 63.0 * phase).sin()
        });
        assert!(beats.len() >= 7, "{beats:?}");
        assert!(beats.iter().all(|&(_, p)| (p - 0.75).abs() < 0.04));
    }
}
