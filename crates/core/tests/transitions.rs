// SPDX-License-Identifier: GPL-3.0-or-later
//! Transitions survive a .cvclk round trip; characters without them export
//! exactly as before.

use clickling_core::{bundle, store::Store, transitions};
use std::path::PathBuf;

fn tmp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("clickling-test-{tag}-{}-{}", std::process::id(), rand::random::<u32>()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A tiny valid PNG (1x1, transparent).
fn png() -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut e = png::Encoder::new(&mut out, 1, 1);
        e.set_color(png::ColorType::Rgba);
        e.write_header().unwrap().write_image_data(&[0, 0, 0, 0]).unwrap();
    }
    out
}

fn make_char(st: &Store, name: &str) -> String {
    let id = st.create(name).unwrap();
    for slot in ["head1", "head2", "body"] {
        st.put_slot_image(&id, slot, &png(), false).unwrap();
    }
    id
}

#[test]
fn round_trip() {
    let st = Store::open(&tmp_dir("tr-a")).unwrap();
    let id = make_char(&st, "Hopper");
    transitions::put(&st, &id, "pickup", &png(), false, None).unwrap();
    transitions::set_opts(&st, &id, "pickup", "head", 150.0, false).unwrap();
    let out = st.data_dir.join("hopper.cvclk");
    bundle::export_to(&st, &[id.clone()], &out, &bundle::ExportOptions { allow_reexport: true, ..Default::default() }).unwrap();

    let st2 = Store::open(&tmp_dir("tr-b")).unwrap();
    let r = bundle::import_file(&st2, &out, &|_| None, &Default::default()).unwrap();
    let id2 = r.added[0].clone();
    let c = st2.read(&id2);
    let list = transitions::parse(c.get(transitions::KEY));
    assert_eq!(list.len(), 1);
    let (ev, t) = &list[0];
    assert_eq!(ev, "pickup");
    assert_eq!(t.target, "head");
    assert_eq!(t.speed, 150.0);
    assert!(!t.hold);
    assert!(st2.read_file(&id2, &t.file).is_some_and(|b| b == png()));

    transitions::remove(&st2, &id2, "pickup").unwrap();
    assert!(transitions::parse(st2.read(&id2).get(transitions::KEY)).is_empty());
}

#[test]
fn no_transitions_no_extension_keys() {
    let st = Store::open(&tmp_dir("tr-c")).unwrap();
    let id = make_char(&st, "Plain");
    let b = bundle::build(&st, &[id], &Default::default()).unwrap().to_string();
    assert!(!b.contains(transitions::KEY));
    assert!(!b.contains(transitions::IMG_KEY));
}
