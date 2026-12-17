// SPDX-License-Identifier: GPL-3.0-or-later
//! Regression tests against outputs recorded from BUG Clicker 2.0.0 itself
//! (see `tests/fixtures/README.md`).

use clickling_core::{bundle, json, model, store::Store};
use serde_json::Value;
use std::path::{Path, PathBuf};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
}

#[test]
fn normalize_matches_original() {
    let raw = std::fs::read_to_string(fixture("normalize-raw.jsonl")).unwrap();
    let exp = std::fs::read_to_string(fixture("normalize-expected.jsonl")).unwrap();
    let mut n = 0;
    for (i, (r, e)) in raw.lines().zip(exp.lines()).enumerate() {
        let v: Value = serde_json::from_str(r).unwrap();
        let got = json::stringify(&Value::Object(model::normalize(Some(&v))));
        assert_eq!(got, e, "case {i}");
        n += 1;
    }
    assert!(n >= 200);
}

fn tmp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("clickling-test-{tag}-{}-{}", std::process::id(), hex::encode(rand::random::<[u8; 6]>())));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn scrub(s: &str) -> String {
    let re = |s: &str, p: &str| {
        let mut out = String::new();
        let mut rest = s;
        while let Some(i) = rest.find(p) {
            out.push_str(&rest[..i + p.len()]);
            rest = &rest[i + p.len()..];
            if rest.len() >= 10 && rest[..10].bytes().all(|c| c.is_ascii_hexdigit()) {
                out.push_str("RAND");
                rest = &rest[10..];
            }
        }
        out + rest
    };
    re(&re(s, "lsnd_"), "csnd_")
}

fn import_rich(code: &str, tag: &str) -> (Store, String) {
    let st = Store::open(&tmp_dir(tag)).unwrap();
    let o = bundle::ImportOptions { owner_code: code.into(), ..Default::default() };
    let r = bundle::import_file(&st, &fixture("rich.cvclk"), &|_| None, &o).unwrap();
    assert_eq!(r.added, vec!["Rich-Test".to_string()]);
    assert_eq!(r.unknown_parts, 1);
    let text = std::fs::read_to_string(st.dir_of("Rich-Test").join("character.json")).unwrap();
    (st, scrub(&text))
}

#[test]
fn import_with_owner_code_matches_original() {
    let (st, text) = import_rich("pw1234", "own");
    assert_eq!(text, std::fs::read_to_string(fixture("rich-owned.character.json")).unwrap());
    // Owned: images are plain files and the character can be exported again.
    let out = st.data_dir.join("re.cvclk");
    bundle::export_to(&st, &["Rich-Test".into()], &out, &Default::default()).unwrap();
}

#[test]
fn import_protected_matches_original() {
    // SAFETY: tests in this binary that read this variable only set it to "1".
    unsafe { std::env::set_var("BUG_CLICKER_TEST_OTHER_PC", "1") };
    let (st, text) = import_rich("", "prot");
    assert_eq!(text, std::fs::read_to_string(fixture("rich-protected.character.json")).unwrap());
    let c = st.read("Rich-Test");
    assert!(c["head1"].as_str().unwrap().ends_with(".bcp"));
    assert!(st.slot_image("Rich-Test", &c, "head1").is_some_and(|b| b.starts_with(b"\x89PNG")));
}
