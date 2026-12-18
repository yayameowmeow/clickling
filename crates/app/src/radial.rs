// SPDX-License-Identifier: GPL-3.0-or-later
//! The right-click menu: round buttons fanned out around the character
//! (or a plain list when the radial style is off).

use crate::anim::Ease;
use egui::{Align2, Color32, FontId, Painter, Pos2, Rect, Stroke, Vec2, pos2, vec2};
use std::f32::consts::PI;

#[derive(Clone, Debug)]
pub struct Item {
    pub id: String,
    pub label: String,
    pub icon: String,
    pub on: Option<bool>,
    pub radio: bool,
    pub sub: Vec<Item>,
}

impl Item {
    pub fn toggle(id: &str, label: &str, icon: &str, on: bool) -> Item {
        Item { id: id.into(), label: label.into(), icon: icon.into(), on: Some(on), radio: false, sub: vec![] }
    }
    pub fn action(id: &str, label: &str, icon: &str) -> Item {
        Item { id: id.into(), label: label.into(), icon: icon.into(), on: None, radio: false, sub: vec![] }
    }
    pub fn radio(id: &str, label: &str, icon: &str, on: bool) -> Item {
        Item { id: id.into(), label: label.into(), icon: icon.into(), on: Some(on), radio: true, sub: vec![] }
    }
    pub fn sub(id: &str, label: &str, icon: &str, sub: Vec<Item>) -> Item {
        Item { id: id.into(), label: label.into(), icon: icon.into(), on: None, radio: false, sub }
    }
}

#[derive(Default)]
pub struct Menu {
    pub open: bool,
    items: Vec<Item>,
    center: Pos2,
    size: f32,
    radial: bool,
    opened_at: f64,
    closing_at: Option<f64>,
    sub_open: Option<usize>,
    sub_at: f64,
    hover: Option<(usize, Option<usize>)>,
    last_activity: f64,
    /// laid-out positions (top-level, sub)
    pos: Vec<Pos2>,
    sub_pos: Vec<Pos2>,
    area: Option<Rect>,
}

pub(crate) fn button(size: f32) -> f32 {
    2.0 * ((34.0 + 0.08 * size).clamp(40.0, 56.0) / 2.0).round()
}

pub(crate) fn radius(size: f32, b: f32) -> f32 {
    (48.0 + 0.42 * size).clamp(1.75 * b, 230.0).round()
}

fn arc(center: Pos2, n: usize, r: f32, b: f32, offset: f32) -> Vec<Pos2> {
    let span = (1.6 * PI).min((n.saturating_sub(1)) as f32 * (b + 10.0) / r);
    (0..n)
        .map(|i| {
            let t = if n <= 1 { 0.5 } else { i as f32 / (n - 1) as f32 };
            let a = -PI / 2.0 + offset - span / 2.0 + span * t;
            center + vec2(a.cos(), a.sin()) * r
        })
        .collect()
}

fn fits(pts: &[Pos2], area: Rect, b: f32, avoid: &[Pos2]) -> bool {
    let inner = area.shrink(b / 2.0 + 2.0);
    pts.iter().all(|p| inner.contains(*p)) && pts.iter().all(|p| avoid.iter().all(|q| p.distance(*q) >= 0.92 * b))
}

fn place(center: Pos2, n: usize, r: f32, b: f32, area: Rect, avoid: &[Pos2]) -> Vec<Pos2> {
    for m in [1.0, 1.15, 1.3, 1.5, 1.75, 2.0] {
        for off in [0.0, 0.25, -0.25, 0.5, -0.5, 0.8, -0.8, 1.2, -1.2, 1.6, -1.6, 2.2, -2.2, PI] {
            let pts = arc(center, n, r * m, b, off);
            if fits(&pts, area, b, avoid) {
                return pts;
            }
        }
    }
    // At an outer corner the center can be right on the screen edge.
    // Shift the whole arc inwards before clamping so buttons stay distinct.
    let inner = area.shrink(b / 2.0 + 2.0);
    let pts = arc(center, n, r, b, 0.0);
    let shift = clamp_shift(Rect::from_points(&pts), inner);
    pts.into_iter().map(|p| (p + shift).clamp(inner.min, inner.max.max(inner.min))).collect()
}

const OPEN_MS: f64 = 0.32;
const STAGGER: f64 = 0.035;

impl Menu {
    pub fn open_at(&mut self, items: Vec<Item>, center: Pos2, size: f32, now: f64, radial: bool) {
        self.items = items;
        self.center = center;
        self.size = size;
        self.radial = radial;
        self.open = true;
        self.opened_at = now;
        self.closing_at = None;
        self.sub_open = None;
        self.last_activity = now;
        self.pos.clear();
    }

    pub fn refresh(&mut self, items: Vec<Item>) {
        self.items = items;
    }

    pub fn close(&mut self, now: f64) {
        if self.open && self.closing_at.is_none() {
            self.closing_at = Some(now);
        }
    }

    pub fn tick(&mut self, now: f64) {
        if self.open && self.closing_at.is_none() && now - self.last_activity > 10.0 {
            self.close(now);
        }
        if let Some(t) = self.closing_at {
            if now - t > self.close_dur() + STAGGER * self.items.len() as f64 {
                self.open = false;
                self.closing_at = None;
            }
        }
    }

    fn close_dur(&self) -> f64 {
        if crate::app::lite() || crate::app::reduce_motion() { 0.1 } else { (0.55 * OPEN_MS).max(0.08) }
    }

    pub fn animating(&self, now: f64) -> bool {
        self.open && (now - self.opened_at < OPEN_MS + STAGGER * 12.0 || self.closing_at.is_some() || now - self.sub_at < OPEN_MS + STAGGER * 12.0)
    }

    fn layout(&mut self, area: Rect) {
        let b = button(self.size);
        if self.radial {
            let r = radius(self.size, b);
            self.pos = place(self.center, self.items.len(), r, b, area, &[]);
            self.sub_pos = match self.sub_open {
                Some(i) => {
                    let n = self.items[i].sub.len();
                    let parent = self.pos[i];
                    let dir = (parent - self.center).normalized();
                    let mut best = Vec::new();
                    'outer: for m in [1.45, 1.7, 2.0, 2.3] {
                        for off in [0.0, 0.3, -0.3, 0.6, -0.6, 1.0, -1.0] {
                            let base_ang = dir.y.atan2(dir.x) + PI / 2.0 + off;
                            let pts = arc(self.center, n, r * m, b, base_ang);
                            if fits(&pts, area, b, &self.pos) {
                                best = pts;
                                break 'outer;
                            }
                        }
                    }
                    if best.is_empty() {
                        best = place(parent, n, 1.2 * b, b, area, &self.pos);
                    }
                    best
                }
                None => Vec::new(),
            };
        } else {
            // Plain list next to the character.
            let h = 28.0;
            let w = 210.0;
            let mut y = (self.center.y - h * self.items.len() as f32 / 2.0).clamp(area.min.y + 4.0, (area.max.y - h * self.items.len() as f32 - 4.0).max(area.min.y));
            let x = (self.center.x + 20.0).min(area.max.x - w - 4.0).max(area.min.x + 4.0);
            self.pos = self
                .items
                .iter()
                .map(|_| {
                    let p = pos2(x + w / 2.0, y + h / 2.0);
                    y += h;
                    p
                })
                .collect();
            self.sub_pos = match self.sub_open {
                Some(i) => {
                    let n = self.items[i].sub.len();
                    let sx = if x + 2.0 * w + 8.0 < area.max.x { x + w + 4.0 } else { x - w - 4.0 };
                    let mut sy = (self.pos[i].y - h / 2.0).min(area.max.y - h * n as f32 - 4.0).max(area.min.y + 4.0);
                    (0..n)
                        .map(|_| {
                            let p = pos2(sx + w / 2.0, sy + h / 2.0);
                            sy += h;
                            p
                        })
                        .collect()
                }
                None => Vec::new(),
            };
        }
    }

    fn item_rect(&self, p: Pos2) -> Rect {
        if self.radial {
            let b = button(self.size);
            Rect::from_center_size(p, vec2(b, b))
        } else {
            Rect::from_center_size(p, vec2(210.0, 28.0))
        }
    }

    fn hit(&self, p: Pos2) -> Option<(usize, Option<usize>)> {
        for (j, q) in self.sub_pos.iter().enumerate() {
            if self.item_rect(*q).contains(p) && (!self.radial || q.distance(p) <= button(self.size) / 2.0 + 2.0) {
                return Some((self.sub_open?, Some(j)));
            }
        }
        for (i, q) in self.pos.iter().enumerate() {
            if self.item_rect(*q).contains(p) && (!self.radial || q.distance(p) <= button(self.size) / 2.0 + 2.0) {
                return Some((i, None));
            }
        }
        None
    }

    /// Handle a click; returns the chosen action id.
    pub fn click(&mut self, p: Pos2, now: f64) -> Option<String> {
        self.last_activity = now;
        match self.hit(p) {
            Some((i, None)) => {
                let it = &self.items[i];
                if !it.sub.is_empty() {
                    self.sub_open = if self.sub_open == Some(i) { None } else { Some(i) };
                    self.sub_at = now;
                    return None;
                }
                Some(it.id.clone())
            }
            Some((i, Some(j))) => Some(self.items[i].sub[j].id.clone()),
            None => {
                self.close(now);
                None
            }
        }
    }

    fn appear(&self, idx: usize, n: usize, now: f64, since: f64) -> f32 {
        let quick = crate::app::lite() || crate::app::reduce_motion();
        if let Some(t) = self.closing_at {
            let d = self.close_dur();
            let el = now - t - STAGGER * (n.saturating_sub(1 + idx)) as f64;
            let x = (el / d).clamp(0.0, 1.0) as f32;
            return 1.0 - if quick { x } else { Ease::IN.at(x) };
        }
        let dur = if quick { 0.12 } else { OPEN_MS };
        let el = now - since - if quick { 0.0 } else { STAGGER * idx as f64 };
        (el / dur).clamp(0.0, 1.0) as f32
    }

    /// Paint; returns the menu's bounding rect for the input region.
    pub fn paint(&mut self, painter: &Painter, area: Rect, now: f64) -> Option<Rect> {
        if !self.open {
            return None;
        }
        if self.area != Some(area) || self.pos.len() != self.items.len() || self.sub_open.is_some_and(|i| self.sub_pos.len() != self.items[i].sub.len()) || self.sub_open.is_none() && !self.sub_pos.is_empty() {
            self.area = Some(area);
            self.layout(area);
        }
        let hover = painter.ctx().input(|i| i.pointer.hover_pos());
        self.hover = hover.and_then(|p| self.hit(p));
        if hover.is_some() {
            self.last_activity = self.last_activity.max(now - 0.0);
        }
        let quick = crate::app::lite() || crate::app::reduce_motion();
        let mut bounds = Rect::NOTHING;
        let n = self.items.len();
        let springy = Ease(0.34, 1.56, 0.64, 1.0);
        let draw_one = |painter: &Painter, it: &Item, target: Pos2, origin: Pos2, t: f32, hovered: bool, bounds: &mut Rect, radial: bool, size: f32| {
            if t <= 0.0 {
                return;
            }
            let (p, sc, alpha) = if quick { (target, 1.0, t) } else {
                let e = springy.at(t);
                (origin + (target - origin) * e, 0.3 + 0.7 * e, t.min(1.0))
            };
            if radial {
                let b = button(size) * sc;
                let bg = if hovered { Color32::from_rgb(0x3a, 0x3a, 0x40) } else { Color32::from_rgb(0x24, 0x24, 0x28) };
                painter.circle(p, b / 2.0, bg.gamma_multiply(alpha * 0.96), Stroke::new(1.0, Color32::from_white_alpha((40.0 * alpha) as u8)));
                if it.on == Some(true) {
                    painter.circle_stroke(p, b / 2.0 - 2.0, Stroke::new(2.0, Color32::from_rgb(0x8e, 0xd1, 0xff).gamma_multiply(alpha)));
                }
                icon(painter, &it.icon, p, 2.0 * (0.42 * b / 2.0).round(), Color32::from_gray(235).gamma_multiply(alpha));
                *bounds = bounds.union(Rect::from_center_size(p, vec2(b, b)));
            } else {
                let r = Rect::from_center_size(p, vec2(210.0, 28.0));
                let bg = if hovered { Color32::from_rgb(0x3a, 0x3a, 0x40) } else { Color32::from_rgb(0x24, 0x24, 0x28) };
                painter.rect_filled(r, 4.0, bg.gamma_multiply(alpha));
                icon(painter, &it.icon, pos2(r.min.x + 16.0, r.center().y), 14.0, Color32::from_gray(235).gamma_multiply(alpha));
                let mut label = it.label.clone();
                if !it.sub.is_empty() {
                    label.push_str("  ›");
                }
                painter.text(pos2(r.min.x + 32.0, r.center().y), Align2::LEFT_CENTER, label, FontId::proportional(13.0), Color32::from_gray(235).gamma_multiply(alpha));
                if let Some(on) = it.on {
                    let c = pos2(r.max.x - 14.0, r.center().y);
                    if it.radio {
                        painter.circle_stroke(c, 5.0, Stroke::new(1.2, Color32::from_gray(200)));
                        if on {
                            painter.circle_filled(c, 2.8, Color32::from_gray(235));
                        }
                    } else if on {
                        painter.line(vec![c + vec2(-5.0, 0.0), c + vec2(-1.5, 3.5), c + vec2(5.0, -4.0)], Stroke::new(1.6, Color32::from_gray(235)));
                    }
                }
                *bounds = bounds.union(r);
            }
        };
        for (i, it) in self.items.iter().enumerate() {
            let t = self.appear(i, n, now, self.opened_at);
            draw_one(painter, it, self.pos[i], self.center, t, self.hover == Some((i, None)) || self.sub_open == Some(i), &mut bounds, self.radial, self.size);
        }
        if let Some(si) = self.sub_open {
            let sub = &self.items[si].sub;
            for (j, it) in sub.iter().enumerate() {
                let t = self.appear(j, sub.len(), now, self.sub_at);
                draw_one(painter, it, self.sub_pos[j], self.pos[si], t, self.hover == Some((si, Some(j))), &mut bounds, self.radial, self.size);
            }
        }
        // Tooltip
        if self.radial && self.closing_at.is_none() {
            if let Some((i, j)) = self.hover {
                let it = match j {
                    Some(j) => &self.items[i].sub[j],
                    None => &self.items[i],
                };
                let p = match j {
                    Some(j) => self.sub_pos[j],
                    None => self.pos[i],
                };
                let mut text = it.label.clone();
                if let Some(on) = it.on {
                    if !it.radio {
                        text += if on { " · On" } else { " · Off" };
                    }
                }
                let galley = painter.layout_no_wrap(text, FontId::proportional(12.5), Color32::from_gray(240));
                let b = button(self.size);
                let sz = galley.size() + vec2(16.0, 8.0);
                let mut r = Rect::from_center_size(p + vec2(0.0, b / 2.0 + 6.0 + sz.y / 2.0), sz);
                r = r.translate(clamp_shift(r, area.shrink(2.0)));
                painter.rect_filled(r, 6.0, Color32::from_rgba_unmultiplied(16, 16, 18, 235));
                painter.galley(r.min + vec2(8.0, 4.0), galley, Color32::from_gray(240));
                bounds = bounds.union(r);
            }
        }
        if bounds.is_positive() { Some(bounds.expand(4.0)) } else { None }
    }
}

fn clamp_shift(r: Rect, area: Rect) -> Vec2 {
    let mut d = Vec2::ZERO;
    if r.min.x < area.min.x {
        d.x = area.min.x - r.min.x;
    } else if r.max.x > area.max.x {
        d.x = area.max.x - r.max.x;
    }
    if r.min.y < area.min.y {
        d.y = area.min.y - r.min.y;
    } else if r.max.y > area.max.y {
        d.y = area.max.y - r.max.y;
    }
    d
}

/// Simple vector icons.
fn icon(p: &Painter, name: &str, c: Pos2, s: f32, col: Color32) {
    let st = Stroke::new((s / 11.0).max(1.4), col);
    let h = s / 2.0;
    match name {
        "pin" => {
            p.circle_stroke(c + vec2(0.0, -h * 0.35), h * 0.45, st);
            p.line_segment([c + vec2(0.0, h * 0.1), c + vec2(0.0, h)], st);
        }
        "doll" => {
            p.circle_stroke(c + vec2(0.0, -h * 0.35), h * 0.4, st);
            p.rect_stroke(Rect::from_center_size(c + vec2(0.0, h * 0.5), vec2(h * 1.1, h * 0.7)), 3.0, st, egui::StrokeKind::Middle);
        }
        "parts" | "all" => {
            for (dx, dy) in [(-0.45, -0.45), (0.45, -0.45), (-0.45, 0.45), (0.45, 0.45)] {
                p.circle_stroke(c + vec2(dx * h, dy * h), h * 0.3, st);
            }
        }
        "ear" => {
            p.line(vec![c + vec2(-h, h * 0.6), c + vec2(-h * 0.5, -h), c + vec2(0.0, h * 0.2), c + vec2(h * 0.5, -h), c + vec2(h, h * 0.6)], st);
        }
        "tail" => {
            let pts: Vec<Pos2> = (0..=12).map(|i| {
                let t = i as f32 / 12.0;
                c + vec2(-h + 2.0 * h * t, h * 0.6 - h * 1.4 * t * t + 0.3 * h * (t * 6.0).sin())
            }).collect();
            p.line(pts, st);
        }
        "wing" => {
            p.line(vec![c + vec2(-h, -h * 0.3), c + vec2(0.0, -h * 0.8), c + vec2(h, -h * 0.3), c + vec2(h * 0.5, h * 0.2), c + vec2(0.0, h * 0.7), c + vec2(-h * 0.5, h * 0.2), c + vec2(-h, -h * 0.3)], st);
        }
        "prop" => {
            p.circle_stroke(c, h * 0.8, st);
            p.circle_filled(c, h * 0.2, col);
        }
        "cam" => {
            p.rect_stroke(Rect::from_center_size(c + vec2(0.0, h * 0.1), vec2(s * 0.9, s * 0.6)), 3.0, st, egui::StrokeKind::Middle);
            p.circle_stroke(c + vec2(0.0, h * 0.1), h * 0.3, st);
        }
        "rec" => {
            // film frame with a record dot
            p.rect_stroke(Rect::from_center_size(c, vec2(s * 0.9, s * 0.62)), 3.0, st, egui::StrokeKind::Middle);
            p.circle_filled(c, h * 0.26, egui::Color32::from_rgb(0xe8, 0x4a, 0x5f));
        }
        "gear" => {
            p.circle_stroke(c, h * 0.55, st);
            for i in 0..8 {
                let a = i as f32 / 8.0 * 2.0 * PI;
                let d = vec2(a.cos(), a.sin());
                p.line_segment([c + d * h * 0.6, c + d * h * 0.95], st);
            }
        }
        "off" => {
            p.circle_stroke(c, h * 0.8, st);
            p.line_segment([c + vec2(-h * 0.55, -h * 0.55), c + vec2(h * 0.55, h * 0.55)], st);
        }
        "quit" => {
            let pts: Vec<Pos2> = (0..=20).map(|i| {
                let a = -PI / 2.0 + 0.35 + (2.0 * PI - 0.7) * i as f32 / 20.0;
                c + vec2(a.cos(), a.sin()) * h * 0.8
            }).collect();
            p.line(pts, st);
            p.line_segment([c + vec2(0.0, -h), c + vec2(0.0, -h * 0.1)], st);
        }
        "none" => {
            p.rect_stroke(Rect::from_center_size(c, vec2(s * 0.8, s * 0.8)), 2.0, Stroke::new(st.width, col.gamma_multiply(0.7)), egui::StrokeKind::Middle);
        }
        "green" => {
            p.circle_filled(c, h * 0.7, Color32::from_rgb(0, 255, 0));
        }
        "blue" => {
            p.circle_filled(c, h * 0.7, Color32::from_rgb(0, 0, 255));
        }
        "pink" => {
            p.circle_filled(c, h * 0.7, Color32::from_rgb(255, 0, 255));
        }
        _ => {
            p.circle_filled(c, h * 0.3, col);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buttons_remain_distinct_with_pet_in_a_corner() {
        let area = Rect::from_min_size(Pos2::ZERO, vec2(420.0, 480.0));
        let b = button(160.0);
        for center in [area.left_top(), area.right_top(), area.left_bottom(), area.right_bottom()] {
            let pts = place(center, 6, radius(160.0, b), b, area, &[]);
            assert!(fits(&pts, area, b, &[]));
            for (i, p) in pts.iter().enumerate() {
                assert!(pts[..i].iter().all(|q| q.distance(*p) >= b));
            }
        }
    }
}
