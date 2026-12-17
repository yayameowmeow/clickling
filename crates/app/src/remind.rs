// SPDX-License-Identifier: GPL-3.0-or-later
//! Reminders: alarms, pill times, water and to-do nudges, delivered through
//! a character's speech bubble.

use serde::{Deserialize, Serialize};

fn all_days() -> Vec<u8> {
    vec![0, 1, 2, 3, 4, 5, 6]
}
fn yes() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Alarm {
    pub id: String,
    pub on: bool,
    /// "weekly" | "after"
    pub mode: String,
    pub days: Vec<u8>,
    pub time: String,
    pub after_min: u32,
    pub repeat: bool,
    /// ms since epoch
    pub start_at: i64,
    pub memo: String,
    /// "all" or a pet id
    pub target: String,
    pub chars: Vec<String>,
    pub group: String,
}

impl Default for Alarm {
    fn default() -> Self {
        Alarm {
            id: format!("a{}", now_ms()),
            on: true,
            mode: "weekly".into(),
            days: vec![1, 2, 3, 4, 5],
            time: "09:00".into(),
            after_min: 10,
            repeat: false,
            start_at: now_ms(),
            memo: String::new(),
            target: "all".into(),
            chars: vec![],
            group: String::new(),
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Taken {
    pub date: String,
    pub times: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Pill {
    pub on: bool,
    pub days: Vec<u8>,
    pub times: Vec<String>,
    pub memo: String,
    pub target: String,
    pub chars: Vec<String>,
    #[serde(default = "yes")]
    pub track: bool,
    pub taken: Taken,
}

impl Default for Pill {
    fn default() -> Self {
        Pill { on: false, days: all_days(), times: vec!["08:00".into()], memo: String::new(), target: "all".into(), chars: vec![], track: true, taken: Taken::default() }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Window {
    pub on: bool,
    pub every: u32,
    pub from: String,
    pub to: String,
    pub days: Vec<u8>,
    pub target: String,
    pub chars: Vec<String>,
}

impl Default for Window {
    fn default() -> Self {
        Window { on: false, every: 60, from: "09:00".into(), to: "22:00".into(), days: all_days(), target: "all".into(), chars: vec![] }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct TodoItem {
    pub id: String,
    pub text: String,
    pub done: bool,
    pub done_at: Option<i64>,
}

impl Default for TodoItem {
    fn default() -> Self {
        TodoItem { id: format!("t{}", now_ms()), text: String::new(), done: false, done_at: None }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Todo {
    pub items: Vec<TodoItem>,
    #[serde(flatten)]
    pub win: Window,
    #[serde(default = "yes")]
    pub cheer: bool,
}

impl Default for Todo {
    fn default() -> Self {
        Todo { items: vec![], win: Window::default(), cheer: true }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct AlertSound {
    pub on: bool,
    /// chime | bell | marimba | soft
    #[serde(rename = "type")]
    pub kind: String,
    pub vol: f32,
}

impl Default for AlertSound {
    fn default() -> Self {
        AlertSound { on: false, kind: "chime".into(), vol: 0.6 }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Group {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Sounds {
    pub alarm: AlertSound,
    pub pill: AlertSound,
    pub water: AlertSound,
    pub todo: AlertSound,
}

/// All reminder settings.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Reminder {
    pub groups: Vec<Group>,
    pub alarms: Vec<Alarm>,
    pub pill: Pill,
    pub water: Window,
    pub todo: Todo,
    pub sound: Sounds,
}

/// Local `YYYY-MM-DD-HHMMSS` for file names.
pub fn local_stamp(t: i64) -> String {
    const DAY: i64 = 86_400_000;
    let (ds, _) = local_day_start(t);
    // Local midnight in UTC tells the offset (in (-12h, +14h]).
    let mut off = -(ds.rem_euclid(DAY));
    if off <= -12 * 3_600_000 {
        off += DAY;
    }
    let lt = t + off;
    let days = lt.div_euclid(DAY);
    let sod = lt.rem_euclid(DAY) / 1000;
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}-{d:02}-{:02}{:02}{:02}", sod / 3600, sod / 60 % 60, sod % 60)
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

fn hm(s: &str) -> Option<u32> {
    let (h, m) = s.split_once(':')?;
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}

fn clean(s: &str, n: usize) -> String {
    s.chars().filter(|c| !c.is_control()).take(n).collect::<String>().trim().to_string()
}

impl Reminder {
    pub fn normalize(&mut self) {
        self.groups.truncate(12);
        self.groups.retain(|g| g.id.strip_prefix('g').is_some_and(|d| (1..=6).contains(&d.len()) && d.bytes().all(|c| c.is_ascii_digit())));
        for g in &mut self.groups {
            g.name = clean(&g.name, 20);
        }
        self.alarms.truncate(20);
        let gids: Vec<String> = self.groups.iter().map(|g| g.id.clone()).collect();
        for a in &mut self.alarms {
            if a.mode != "after" {
                a.mode = "weekly".into();
            }
            a.days.retain(|d| *d < 7);
            if hm(&a.time).is_none() {
                a.time = "09:00".into();
            }
            a.after_min = a.after_min.clamp(1, 1440);
            a.memo = clean(&a.memo, 40);
            a.chars.truncate(20);
            if !gids.contains(&a.group) {
                a.group.clear();
            }
        }
        let p = &mut self.pill;
        p.times.retain(|t| hm(t).is_some());
        p.times.sort();
        p.times.dedup();
        p.times.truncate(8);
        p.memo = clean(&p.memo, 40);
        for w in [&mut self.water, &mut self.todo.win] {
            w.every = w.every.clamp(10, 720);
            if hm(&w.from).is_none() {
                w.from = "09:00".into();
            }
            if hm(&w.to).is_none() {
                w.to = "22:00".into();
            }
        }
        self.todo.items.truncate(50);
        for i in &mut self.todo.items {
            i.text = clean(&i.text, 60);
        }
        for s in [&mut self.sound.alarm, &mut self.sound.pill, &mut self.sound.water, &mut self.sound.todo] {
            if !["chime", "bell", "marimba", "soft"].contains(&s.kind.as_str()) {
                s.kind = "chime".into();
            }
            s.vol = s.vol.clamp(0.05, 1.0);
        }
    }

    pub fn group_name(&self, id: &str) -> Option<&str> {
        self.groups.iter().find(|g| g.id == id).map(|g| g.name.as_str())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    /// alarm | pill | water | todo
    pub kind: &'static str,
    pub id: String,
    pub at: i64,
    pub key: String,
    pub memo: String,
    pub slot: String,
    pub group: String,
    pub left: usize,
    pub once: bool,
    pub target: String,
    pub chars: Vec<String>,
}

/// Local midnight (ms) of the day containing `t`, and its weekday (0 = Sunday).
pub trait Clock {
    fn day_start(&self, t: i64) -> (i64, u8);
}

/// Local time zone via the C library.
pub struct LocalClock;

impl Clock for LocalClock {
    fn day_start(&self, t: i64) -> (i64, u8) {
        local_day_start(t)
    }
}

#[cfg(unix)]
fn local_day_start(t: i64) -> (i64, u8) {
    unsafe {
        let secs = (t.div_euclid(1000)) as libc::time_t;
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&secs, &mut tm);
        let wd = tm.tm_wday as u8;
        tm.tm_hour = 0;
        tm.tm_min = 0;
        tm.tm_sec = 0;
        tm.tm_isdst = -1;
        (libc::mktime(&mut tm) as i64 * 1000, wd)
    }
}

#[cfg(windows)]
fn local_day_start(t: i64) -> (i64, u8) {
    // Windows: use the C runtime's localtime_s/mktime.
    unsafe extern "C" {
        fn _localtime64_s(tm: *mut Tm, t: *const i64) -> i32;
        fn _mktime64(tm: *mut Tm) -> i64;
    }
    #[repr(C)]
    #[derive(Default)]
    struct Tm {
        sec: i32,
        min: i32,
        hour: i32,
        mday: i32,
        mon: i32,
        year: i32,
        wday: i32,
        yday: i32,
        isdst: i32,
    }
    let secs = t.div_euclid(1000);
    let mut tm = Tm::default();
    unsafe { _localtime64_s(&mut tm, &secs) };
    let wd = tm.wday as u8;
    tm.hour = 0;
    tm.min = 0;
    tm.sec = 0;
    tm.isdst = -1;
    (unsafe { _mktime64(&mut tm) } * 1000, wd)
}

/// Time of `minutes` after the local midnight of the day `day_start` (DST-safe enough).
fn at(c: &dyn Clock, day_start: i64, minutes: u32) -> i64 {
    // Re-anchor on the actual midnight in case DST shifts the day length.
    let (d, _) = c.day_start(day_start + 3 * 3600_000);
    d + minutes as i64 * 60_000
}

/// Events in (from, to].
pub fn due(r: &Reminder, from: i64, to: i64, c: &dyn Clock) -> Vec<Event> {
    let mut out = Vec::new();
    if to <= from {
        return out;
    }
    // Days covering [from - 1 day, to].
    let mut days = Vec::new();
    let (mut d, _) = c.day_start(from - 86_400_000);
    while d <= to {
        let (ds, wd) = c.day_start(d + 3 * 3600_000);
        days.push((ds, wd));
        d = ds + 30 * 3600_000;
        d = c.day_start(d).0;
    }
    let ev = |kind: &'static str, id: &str, at: i64, memo: &str, slot: &str, target: &str, chars: &[String]| Event {
        kind,
        id: id.to_string(),
        at,
        key: format!("{id}@{at}"),
        memo: memo.to_string(),
        slot: slot.to_string(),
        group: String::new(),
        left: 0,
        once: false,
        target: target.to_string(),
        chars: chars.to_vec(),
    };
    let inr = |t: i64| t > from && t <= to;
    for a in r.alarms.iter().filter(|a| a.on) {
        if a.mode == "after" {
            let iv = a.after_min.max(1) as i64 * 60_000;
            if a.repeat {
                let n0 = ((from - a.start_at) / iv).max(1);
                let mut n = n0;
                loop {
                    let t = a.start_at + n * iv;
                    if t > to {
                        break;
                    }
                    if inr(t) {
                        let mut e = ev("alarm", &a.id, t, &a.memo, "", &a.target, &a.chars);
                        e.group = a.group.clone();
                        out.push(e);
                    }
                    n += 1;
                }
            } else {
                let t = a.start_at + iv;
                if inr(t) {
                    let mut e = ev("alarm", &a.id, t, &a.memo, "", &a.target, &a.chars);
                    e.group = a.group.clone();
                    e.once = true;
                    out.push(e);
                }
            }
            continue;
        }
        let Some(m) = hm(&a.time) else { continue };
        for &(ds, wd) in &days {
            if a.days.contains(&wd) {
                let t = at(c, ds, m);
                if inr(t) {
                    let mut e = ev("alarm", &a.id, t, &a.memo, &a.time, &a.target, &a.chars);
                    e.group = a.group.clone();
                    out.push(e);
                }
            }
        }
    }
    if r.pill.on {
        for &(ds, wd) in &days {
            if !r.pill.days.contains(&wd) {
                continue;
            }
            for tm in &r.pill.times {
                if let Some(m) = hm(tm) {
                    let t = at(c, ds, m);
                    if inr(t) {
                        out.push(ev("pill", "pill", t, &r.pill.memo, tm, &r.pill.target, &r.pill.chars));
                    }
                }
            }
        }
    }
    let windowed = |w: &Window, kind: &'static str, first_offset: bool, memo: &str, left: usize, out: &mut Vec<Event>| {
        let (Some(f), Some(t_)) = (hm(&w.from), hm(&w.to)) else { return };
        let span = if t_ <= f { t_ + 1440 - f } else { t_ - f };
        for &(ds, wd) in &days {
            if !w.days.contains(&wd) {
                continue;
            }
            let mut m = if first_offset { w.every } else { 0 };
            while m <= span {
                let t = at(c, ds, f) + m as i64 * 60_000;
                if inr(t) {
                    let mut e = ev(kind, kind, t, memo, "", &w.target, &w.chars);
                    e.left = left;
                    out.push(e);
                }
                m += w.every.max(10);
            }
        }
    };
    if r.water.on {
        windowed(&r.water, "water", false, "", 0, &mut out);
    }
    let undone: Vec<&TodoItem> = r.todo.items.iter().filter(|i| !i.done).collect();
    if r.todo.win.on && !undone.is_empty() {
        windowed(&r.todo.win, "todo", true, &undone[0].text, undone.len(), &mut out);
    }
    out.sort_by_key(|e| e.at);
    out
}

pub fn today_str(c: &dyn Clock) -> String {
    let now = now_ms();
    let (d, _) = c.day_start(now);
    // Count days since epoch at local midnight → civil date.
    let days = (d + 12 * 3600_000).div_euclid(86_400_000);
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let dd = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}-{dd:02}")
}

#[cfg(test)]
mod tests {
    use super::*;
    /// UTC clock for deterministic tests.
    struct Utc;
    impl Clock for Utc {
        fn day_start(&self, t: i64) -> (i64, u8) {
            let d = t.div_euclid(86_400_000);
            (d * 86_400_000, ((d + 4).rem_euclid(7)) as u8)
        }
    }
    #[test]
    fn weekly_and_water() {
        let mut r = Reminder::default();
        // 2026-01-05 is a Monday.
        let mon = 1_767_571_200_000i64;
        r.alarms.push(Alarm { id: "a1".into(), time: "09:30".into(), days: vec![1], ..Default::default() });
        r.water = Window { on: true, every: 60, from: "09:00".into(), to: "11:00".into(), days: all_days(), ..Default::default() };
        let ev = due(&r, mon, mon + 86_400_000, &Utc);
        let kinds: Vec<(&str, i64)> = ev.iter().map(|e| (e.kind, (e.at - mon) / 60_000)).collect();
        assert_eq!(kinds, vec![("water", 540), ("alarm", 570), ("water", 600), ("water", 660)]);
    }
    #[test]
    fn after_once() {
        let mut r = Reminder::default();
        r.alarms.push(Alarm { id: "a2".into(), mode: "after".into(), after_min: 10, start_at: 0, ..Default::default() });
        let ev = due(&r, 0, 3_600_000, &Utc);
        assert_eq!(ev.len(), 1);
        assert!(ev[0].once && ev[0].at == 600_000);
    }
}
