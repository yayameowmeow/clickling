// SPDX-License-Identifier: GPL-3.0-or-later
//! Pose frames survive a .cvclk round trip; characters without them export
//! exactly as before.

use clickling_core::{bundle, store::Store, tweens};
use std::path::PathBuf;

fn tmp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("clickling-test-{tag}-{}-{}", std::process::id(), rand::random::<u32>()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A tiny valid PNG (1x1) of one gray level, so frames can be told apart.
fn png(v: u8) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut e = png::Encoder::new(&mut out, 1, 1);
        e.set_color(png::ColorType::Rgba);
        e.write_header().unwrap().write_image_data(&[v, v, v, 255]).unwrap();
    }
    out
}

fn make_char(st: &Store, name: &str) -> String {
    let id = st.create(name).unwrap();
    for slot in ["head1", "head2", "body", "body2"] {
        st.put_slot_image(&id, slot, &png(0), false).unwrap();
    }
    id
}

#[test]
fn round_trip() {
    let st = Store::open(&tmp_dir("tw-a")).unwrap();
    let id = make_char(&st, "Hopper");
    tweens::add(&st, &id, "body2", "in", &[(png(1), 40.0), (png(2), 70.0)], false).unwrap();
    tweens::add(&st, &id, "body2", "out", &[(png(3), 90.0)], false).unwrap();
    tweens::add(&st, &id, "head3", "in", &[(png(4), 30.0)], false).unwrap();
    let c = st.read(&id);
    let list = tweens::parse(c.get(tweens::KEY));
    let l = tweens::with(list, "head3", tweens::Tween { reverse: true, ..tweens::of(&c, "head3") });
    st.write_kv(&id, &[(tweens::KEY, tweens::to_value(&l))]).unwrap();

    let out = st.data_dir.join("hopper.cvclk");
    bundle::export_to(&st, &[id.clone()], &out, &bundle::ExportOptions { allow_reexport: true, ..Default::default() }).unwrap();
    let st2 = Store::open(&tmp_dir("tw-b")).unwrap();
    let r = bundle::import_file(&st2, &out, &|_| None, &Default::default()).unwrap();
    let id2 = r.added[0].clone();
    let c2 = st2.read(&id2);

    let b = tweens::of(&c2, "body2");
    assert_eq!(b.in_.iter().map(|f| f.ms).collect::<Vec<_>>(), [40.0, 70.0]);
    assert_eq!(b.out.len(), 1);
    assert!(!b.reverse);
    for (f, v) in b.in_.iter().chain(&b.out).zip([1, 2, 3]) {
        assert_eq!(st2.read_file(&id2, &f.file).unwrap(), png(v));
    }
    let h = tweens::of(&c2, "head3");
    assert!(h.reverse && h.out.is_empty() && h.in_.len() == 1);

    tweens::remove_frame(&st2, &id2, "body2", "in", 0).unwrap();
    let b = tweens::of(&st2.read(&id2), "body2");
    assert_eq!(b.in_.len(), 1);
    assert_eq!(st2.read_file(&id2, &b.in_[0].file).unwrap(), png(2));
    // A new frame never reuses a file still in the list.
    tweens::add(&st2, &id2, "body2", "in", &[(png(5), 60.0)], false).unwrap();
    let b = tweens::of(&st2.read(&id2), "body2");
    assert_ne!(b.in_[0].file, b.in_[1].file);
    tweens::clear(&st2, &id2, "body2").unwrap();
    assert!(tweens::of(&st2.read(&id2), "body2").is_empty());
    assert!(!st2.dir_of(&id2).join(&b.in_[0].file).exists());
}

#[test]
fn no_frames_no_extension_keys() {
    let st = Store::open(&tmp_dir("tw-c")).unwrap();
    let id = make_char(&st, "Plain");
    let b = bundle::build(&st, &[id], &Default::default()).unwrap().to_string();
    assert!(!b.contains(tweens::KEY));
    assert!(!b.contains(tweens::IMG_KEY));
}
