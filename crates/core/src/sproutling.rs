// SPDX-License-Identifier: GPL-3.0-or-later
//! Pictures shared by the two bundled Sproutlings. The store resolves these
//! for both the desktop renderer and standalone .cvclk exports. See the art
//! license in crates/app/assets/sproutling/LICENSE.md.

macro_rules! pictures {
    ($($name:literal),* $(,)?) => {
        &[$(($name, include_bytes!(concat!("../../app/assets/sproutling/", $name)))),*]
    };
}

pub const SHARED: &[(&str, &[u8])] = pictures!(
    "body.png",
    "body2.png",
    "head2.png",
    "head3.png",
    "rig_r1.png",
    "tw_body2_in1.png",
    "tw_body2_in2.png",
    "tw_body2_out1.png",
);
