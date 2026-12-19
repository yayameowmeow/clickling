// SPDX-License-Identifier: GPL-3.0-or-later
//! Gaze is computed in head space. Only the range and distance controls
//! are in screen pixels, so resizing a character doesn't change its reach.
use crate::assets::{CharAssets, PAD};
use crate::gfx::{Affine, DrawList, Mode};
use clickling_core::eyes::{Eye, Eyes};
use egui::vec2;

#[cfg(target_os = "linux")]
pub mod tracking;

type Point = [f32; 2];
const WAKE_DISTANCE_PX: f32 = 32.;

fn distance(a: Point, b: Point) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

fn fade(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    1. - t * t * (3. - 2. * t)
}

fn gaze_offset(eye: &Eye, rig: &Eyes, face: Point, point: Point, screen: Affine, cursor: Point) -> Point {
    // Work in a unit circle until the last step, so a tall or narrow
    // travel ellipse doesn't affect the direction of convergence.
    let aim = |origin: Point| {
        let delta = vec2(point[0] - origin[0], point[1] - origin[1]);
        delta.normalized() * (distance(screen.apply(origin), cursor) / rig.full_travel).min(1.)
    };
    let center = eye.center();
    let mut gaze = aim(center);
    let inward = vec2(face[0] - center[0], face[1] - center[1]);
    let half = inward.length();
    if half > 0.001 {
        // Along the eye line, release the inward pull at either pupil.
        // Across it, keep convergence through the mouth, then ease out.
        // Both distances follow the head's rotation, reflection and size.
        let axis = inward / half;
        let offset = vec2(point[0] - face[0], point[1] - face[1]) / half;
        let along = offset.dot(axis).abs();
        let across = offset.dot(axis.rot90()).abs();
        let weight = fade(along) * fade((across - 3.) / 3.);
        if weight > 0. {
            // Replace only the inward component. Preserve vertical aim
            // so following a cursor down the face never reverses near the mouth.
            let natural = (gaze - aim(face)).dot(axis);
            gaze += axis * ((rig.convergence / 100. - natural) * weight);
        }
    }
    let bounded = gaze / gaze.length().max(1.);
    // Draw offsets are relative to the resting sprite. Include this shift
    // only while tracking so the same easing handles returning to rest.
    let [dx, dy] = eye.center_offset();
    [dx + eye.travel[0] * bounded.x, dy + eye.travel[1] * bounded.y]
}

#[derive(Default)]
pub struct Gaze {
    pub cursor: Option<Point>,
    pub center: Point,
    pub moving: bool,
    pub deadline: f64,
    pub offsets: Vec<Point>,
    previous: Option<Point>,
    changed: f64,
    outside: bool,
    lost: Option<f64>,
    last: f64,
}

impl Gaze {
    pub fn step(&mut self, rig: &Eyes, now: f64, origin: Point, art: Affine, still: bool) {
        let dt = (now - self.last).clamp(0., 0.05) as f32;
        self.last = now;
        self.moving = false;
        self.deadline = f64::INFINITY;
        self.offsets.resize(rig.eyes.len(), [0.; 2]);
        if still || !rig.follow {
            self.offsets.fill([0.; 2]);
            self.previous = None;
            self.lost = None;
            self.outside = false;
            return;
        }
        let screen = Affine::translate(origin[0], origin[1]).then_apply(&art);
        let mut sum = [0.; 2];
        let mut count = 0.;
        for e in &rig.eyes {
            if !e.pupil.file.is_empty() && e.poses.contains(&true) {
                let [x, y] = e.center();
                sum[0] += x;
                sum[1] += y;
                count += 1.;
            }
        }
        if count == 0. {
            return;
        }
        let face = sum.map(|x| x / count);
        self.center = screen.apply(face);
        let idle_after = rig.idle_ms as f64 / 1000.;
        // After inactivity, keep the last accepted cursor position fixed.
        // Small steps can move 32 px away, but jitter in place cannot.
        let idle_jitter = idle_after > 0.
            && !self.outside
            && now >= self.changed + idle_after
            && self.previous.zip(self.cursor).is_some_and(|(at, p)| distance(at, p) < WAKE_DISTANCE_PX);
        if self.previous != self.cursor && !idle_jitter {
            self.previous = self.cursor;
            self.changed = now;
        }
        let mut target = self.previous;
        if let Some(p) = target {
            let radius = rig.radius * if self.outside { 0.95 } else { 1. };
            self.outside = radius > 0. && distance(self.center, p) > radius;
            let timeout = self.changed + idle_after;
            if self.outside || (rig.idle_ms > 0. && now >= timeout) {
                target = None;
            } else if rig.idle_ms > 0. {
                self.deadline = timeout;
            }
        }
        let smoothing = if target.is_some() {
            self.lost = None;
            rig.follow_ms
        } else {
            let until = *self.lost.get_or_insert(now) + rig.delay_ms as f64 / 1000.;
            if now < until {
                if self.offsets.iter().any(|p| *p != [0.; 2]) {
                    self.deadline = until;
                }
                return;
            }
            rig.return_ms
        };
        let gain = if smoothing <= 0. {
            1.
        } else {
            1. - (-dt * 1000. / smoothing).exp()
        };
        let local = target.map(|p| screen.invert().apply(p));
        let scale = art.0[0].hypot(art.0[1]).max(0.01);
        for (e, cur) in rig.eyes.iter().zip(&mut self.offsets) {
            let dest = match (target, local) {
                (Some(p), Some(point)) => gaze_offset(e, rig, face, point, screen, p),
                _ => [0.; 2],
            };
            for j in 0..2 {
                cur[j] += (dest[j] - cur[j]) * gain;
            }
            if distance(dest, *cur) * scale < 0.08 {
                *cur = dest;
            } else {
                self.moving = true;
            }
        }
    }

    pub fn draw(&self, list: &mut DrawList, assets: &CharAssets, rig: &Eyes, pose: usize, art: Affine, ms: f64) {
        let unit = [0., 0., 1., 1.];
        rig.layers(pose, &self.offsets, |s, d, mask| {
            let Some(im) = assets.imgs.get(&s.file) else { return };
            let xf = art.then_apply(&Affine(s.matrix(d)));
            let uv;
            let clip = if let Some(m) = mask {
                let Some(pic) = assets.imgs.get(&m.file) else { return };
                let [x, y, w, h] = pic.expand(unit, PAD as f32);
                uv = art
                    .then_apply(&Affine(m.matrix([0.; 2])))
                    .then_apply(&Affine::translate(x, y))
                    .then_apply(&Affine::scale(w, h))
                    .invert();
                Some((pic.tex_at(ms), &uv))
            } else {
                None
            };
            list.quad(im.tex_at(ms), Mode::Image, im.expand(unit, PAD as f32), unit, &xf, [1.; 4], clip);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn pair() -> Eyes {
        let mut e = Eye::default();
        e.pupil.file = "eye_p.png".into();
        e.pupil.x = 260.;
        e.travel = [12., 8.];
        Eyes {
            eyes: vec![e.clone(), e.mirrored(true)],
            follow_ms: 0.,
            full_travel: 100.,
            ..Default::default()
        }
    }
    #[test]
    fn eyes_converge_and_stay_in_ellipse() {
        let r = pair();
        let mut g = Gaze {
            cursor: Some([300., 300.]),
            ..Default::default()
        };
        g.step(&r, 1., [0.; 2], Affine::IDENTITY, false);
        assert!(g.offsets[0][0] > 0. && g.offsets[1][0] < 0.);
        for i in 0..360 {
            let (s, c) = (i as f32).to_radians().sin_cos();
            g.cursor = Some([300. + 500. * s, 300. + 500. * c]);
            g.step(&r, 2., [0.; 2], Affine::IDENTITY, false);
            for [x, y] in &g.offsets {
                assert!(((x / 12.).hypot(y / 8.) - 1.).abs() < 1e-5);
            }
        }
    }
    #[test]
    fn convergence_strength_is_size_independent_and_local_to_the_face() {
        let mut rig = pair();
        for scale in [0.25, 2. / 3., 1., 2.] {
            let art = Affine::scale(-scale, scale);
            let mut g = Gaze::default();
            for strength in [0., 25., 50., 100.] {
                rig.convergence = strength;
                g.cursor = Some(art.apply([300., 300.]));
                g.step(&rig, 1., [0.; 2], art, false);
                let x = 12. * strength / 100.;
                assert!((g.offsets[0][0] - x).abs() < 0.001 && (g.offsets[1][0] + x).abs() < 0.001);
                g.cursor = Some(art.apply([500., 300.]));
                g.step(&rig, 2., [0.; 2], art, false);
                assert!((g.offsets[0][0] - 12. * (2.4 * scale).min(1.)).abs() < 0.001);
                for i in 0..100 {
                    let a = i as f32 * 0.37;
                    g.cursor = Some(art.apply([300. + a.cos() * i as f32, 300. + a.sin() * i as f32]));
                    g.step(&rig, 3., [0.; 2], art, false);
                    for [x, y] in &g.offsets {
                        assert!((x / 12.).hypot(y / 8.) <= 1.00001);
                    }
                }
            }
        }
    }

    #[test]
    fn sproutling_stays_converged_from_above_eyes_to_mouth() {
        let c = serde_json::from_str(include_str!("../assets/sproutling/eyes/overrides.json")).unwrap();
        let mut rig = Eyes::parse(&c).unwrap();
        rig.follow_ms = 0.;
        assert_eq!(rig.convergence, 70.);
        let mut g = Gaze::default();
        for art in [
            Affine::scale(2. / 3., 2. / 3.),
            Affine::rotate(0.18).then_apply(&Affine::scale(-0.6, 0.72)),
        ] {
            let mut previous = f32::NEG_INFINITY;
            for y in 190..=300 {
                g.cursor = Some(art.apply([300., y as f32]));
                g.step(&rig, 1., [0.; 2], art, false);
                let [left, right] = g.offsets[..] else {
                    panic!("Expected two pupils")
                };
                let [lx, ly] = rig.eyes[0].center_offset();
                let [rx, ry] = rig.eyes[1].center_offset();
                assert!((left[0] - lx - 9.8).abs() < 0.001 && (right[0] - rx + 9.8).abs() < 0.001, "y={y}");
                let vertical = left[1] - ly;
                assert!((vertical - (right[1] - ry)).abs() < 0.001);
                assert!(vertical > previous, "y={y}");
                if y == 240 {
                    assert!(vertical.abs() < 0.001);
                }
                previous = vertical;
            }
            assert!(previous > 0.);
        }
    }

    #[test]
    fn sproutling_aims_from_eye_centers_and_returns_to_the_painted_expression() {
        let c = serde_json::from_str(include_str!("../assets/sproutling/eyes/overrides.json")).unwrap();
        let mut rig = Eyes::parse(&c).unwrap();
        rig.follow_ms = 0.;
        rig.delay_ms = 0.;
        rig.return_ms = 0.;
        let mut g = Gaze::default();
        let mut positions = |cursor| {
            g.cursor = Some(cursor);
            g.step(&rig, 1., [0.; 2], Affine::IDENTITY, false);
            assert_eq!(g.center, [300., 240.]);
            [0, 1].map(|i| {
                let s = &rig.eyes[i].pupil;
                [s.x + g.offsets[i][0], s.y + g.offsets[i][1]]
            })
        };
        assert_eq!(positions([0., 240.]), [[248., 240.], [324., 240.]]);
        assert_eq!(positions([600., 240.]), [[276., 240.], [352., 240.]]);
        for [_, y] in positions([300., 300.]) {
            assert!(y > 240.);
        }
        assert_eq!(positions([300., 641.]), [[268., 233.], [332., 233.]]);
    }

    #[test]
    fn follows_rotated_flipped_head_across_negative_origin() {
        let r = pair();
        let art = Affine::rotate(0.8).then_apply(&Affine::scale(-0.8, 1.4));
        let [x, y] = art.apply([500., 300.]);
        let mut g = Gaze {
            cursor: Some([x - 1920., y - 20.]),
            ..Default::default()
        };
        g.step(&r, 1., [-1920., -20.], art, false);
        for [x, y] in &g.offsets {
            assert!((x - 12.).abs() < 0.001 && y.abs() < 0.001);
        }
    }
    #[test]
    fn inactivity_wakes_at_32_screen_pixels_from_a_fixed_point() {
        let mut rig = pair();
        rig.idle_ms = 2000.;
        rig.delay_ms = 300.;
        rig.return_ms = 0.;
        for scale in [0.25, 1., 2.] {
            let art = Affine::scale(-scale, scale);
            let origin = [-1200., -780.];
            let mut g = Gaze::default();
            let step = |g: &mut Gaze, t, x: f32, y: f32| {
                g.cursor = Some([origin[0] - 300. * scale + x, origin[1] + 300. * scale + y]);
                g.step(&rig, t, origin, art, false);
            };
            step(&mut g, 0., -1., 0.);
            step(&mut g, 1., 0., 0.);
            assert_eq!(g.deadline, 3.); // Even a 1 px move counts while active.
            let first = g.offsets.clone();
            step(&mut g, 3., 0., 0.);
            step(&mut g, 3.1, 1., 0.);
            assert_eq!(g.offsets, first);
            assert_eq!(g.deadline, 3.3); // Jitter doesn't restart the return delay.
            for x in [-24., 24., -24., 0., 8., 16., 24., 31.] {
                step(&mut g, 4., x, 0.);
                assert_eq!(g.offsets, [[0.; 2]; 2]);
                assert!(!g.moving && g.deadline.is_infinite());
            }
            step(&mut g, 5., 32., 0.);
            assert_ne!(g.offsets, [[0.; 2]; 2]);
            assert_eq!(g.deadline, 7.);
            step(&mut g, 7., 32., 0.);
            step(&mut g, 8., 54., 22.); // 31.1 px from the new idle point.
            assert_eq!(g.offsets, [[0.; 2]; 2]);
            step(&mut g, 9., 55., 23.);
            assert_ne!(g.offsets, [[0.; 2]; 2]);
        }
    }

    #[test]
    fn inactivity_threshold_does_not_block_range_reentry_or_disabled_timeout() {
        let mut rig = pair();
        rig.radius = 100.;
        rig.idle_ms = 500.;
        rig.delay_ms = 0.;
        rig.return_ms = 0.;
        let mut g = Gaze::default();
        g.cursor = Some([401., 300.]);
        g.step(&rig, 1., [0.; 2], Affine::IDENTITY, false);
        g.cursor = Some([394., 300.]);
        g.step(&rig, 2., [0.; 2], Affine::IDENTITY, false);
        assert_ne!(g.offsets, [[0.; 2]; 2]);
        g.step(&rig, 3., [0.; 2], Affine::IDENTITY, false);
        assert_eq!(g.offsets, [[0.; 2]; 2]);
        rig.idle_ms = 0.;
        g.cursor = Some([395., 300.]);
        g.step(&rig, 4., [0.; 2], Affine::IDENTITY, false);
        assert_ne!(g.offsets, [[0.; 2]; 2]);
    }

    #[test]
    fn delay_reentry_inactivity_and_settling() {
        let mut r = pair();
        r.radius = 100.;
        let mut g = Gaze::default();
        let step = |g: &mut Gaze, t, x: f32| {
            g.cursor = Some([x, 300.]);
            g.step(&r, t, [0.; 2], Affine::IDENTITY, false);
        };
        step(&mut g, 1., 390.);
        let first = g.offsets.clone();
        step(&mut g, 2., 410.);
        assert_eq!(g.offsets, first);
        assert_eq!(g.deadline, 2.3);
        step(&mut g, 2.4, 398.);
        assert!(g.moving && g.offsets[0][0] < first[0][0]);
        step(&mut g, 2.45, 390.);
        assert_eq!(g.offsets, first);
        r.idle_ms = 500.;
        g.step(&r, 2.5, [0.; 2], Affine::IDENTITY, false);
        assert_eq!(g.deadline, 2.95);
        for t in 0..150 {
            g.step(&r, 3. + t as f64 * 0.05, [0.; 2], Affine::IDENTITY, false);
        }
        assert!(!g.moving && g.deadline.is_infinite());
        assert_eq!(g.offsets, [[0.; 2]; 2]);
        r.radius = 0.;
        g.cursor = Some([2000., 0.]);
        g.step(&r, 11., [0.; 2], Affine::IDENTITY, false);
        assert!(g.offsets[0][0] > 0.);
        g.cursor = None;
        g.step(&r, 11.1, [0.; 2], Affine::IDENTITY, false);
        assert!(g.deadline.is_finite());
        g.step(&r, 11.2, [0.; 2], Affine::IDENTITY, true);
        assert_eq!(g.offsets, [[0.; 2]; 2]);
    }
}
