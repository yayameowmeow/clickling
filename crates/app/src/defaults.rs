// SPDX-License-Identifier: GPL-3.0-or-later
//! Clickling's own default character, "Sproutling": a ready-made character
//! folder (`assets/sproutling/`) built into the program and installed into an
//! empty library. Its art is CC BY-SA 4.0 (`assets/sproutling/LICENSE.md`).

use clickling_core::store::Store;

macro_rules! files {
    ($($name:literal),* $(,)?) => {
        &[$(($name, include_bytes!(concat!("../assets/sproutling/", $name)))),*]
    };
}

/// Sproutling's pictures and pose frames, as named in its character.json.
const FILES: &[(&str, &[u8])] = files!(
    "body.png",
    "body2.png",
    "head1.png",
    "head2.png",
    "head3.png",
    "head4.png",
    "head5.png",
    "rig_r1.png",
    "tw_body2_in1.png",
    "tw_body2_in2.png",
    "tw_body2_out1.png",
);

const SETTINGS: &str = include_str!("../assets/sproutling/character.json");

/// Create the default character if the library is empty.
pub fn ensure_default(store: &Store) {
    if !store.ids().is_empty() {
        return;
    }
    if let Err(e) = install(store) {
        log::error!("default character: {e}");
    }
}

fn install(store: &Store) -> Result<String, String> {
    let settings: serde_json::Map<String, serde_json::Value> = serde_json::from_str(SETTINGS).map_err(|e| e.to_string())?;
    let id = store.create("Sproutling").map_err(|e| e.to_string())?;
    let dir = store.dir_of(&id);
    for (name, bytes) in FILES {
        std::fs::write(dir.join(name), bytes).map_err(|e| format!("{name}: {e}"))?;
    }
    // Raw, so the file names in the settings are kept as they are.
    store.write(&id, &settings, true).map_err(|e| e.to_string())?;
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installs_sproutling() {
        let dir = std::env::temp_dir().join(format!("clickling-sproutling-{}", std::process::id()));
        let store = Store::open(&dir).unwrap();
        ensure_default(&store);
        let ids = store.ids();
        assert_eq!(ids.len(), 1);
        let c = store.read(&ids[0]);
        assert_eq!(c["name"], "Sproutling");
        assert_eq!(c["author"]["name"], "yayameowmeow");
        // Every file the settings name is there, and every bundled file is used.
        let mut named: Vec<String> = clickling_core::model::all_slots().iter().filter_map(|k| c[k.as_str()].as_str()).filter(|s| !s.is_empty()).map(String::from).collect();
        named.extend(c["rig"].as_array().unwrap().iter().map(|p| p["img"].as_str().unwrap().to_string()));
        named.extend(c.get("clkTransitions").and_then(|t| t.as_object()).into_iter().flat_map(|t| t.values()).map(|t| t["file"].as_str().unwrap().to_string()));
        let tweens = clickling_core::tweens::parse(c.get(clickling_core::tweens::KEY));
        named.extend(tweens.iter().flat_map(|(_, t)| t.in_.iter().chain(&t.out)).map(|f| f.file.clone()));
        // Picking up and putting down each have their own frame.
        let lift = clickling_core::tweens::of(&c, "body2");
        assert!(!lift.in_.is_empty() && !lift.out.is_empty() && !lift.reverse);
        named.sort();
        let mut bundled: Vec<String> = FILES.iter().map(|(n, _)| n.to_string()).collect();
        bundled.sort();
        assert_eq!(named, bundled);
        for n in &named {
            assert!(store.dir_of(&ids[0]).join(n).is_file(), "{n} missing");
        }
        // Pictures are at most 600 px, the largest a pet is drawn.
        for (n, b) in FILES {
            let im = image::load_from_memory(b).unwrap();
            assert!(im.width() <= 600 && im.height() <= 600, "{n}");
        }
        // Whole-character clips would hide the moving leaf and shadows.
        for event in ["pickup", "drop"] {
            assert!(c.get("clkTransitions").and_then(|t| t.get(event)).is_none());
        }
        assert!(c["lines"].as_array().unwrap().len() > 3);
        // A library that already has characters is left alone.
        ensure_default(&store);
        assert_eq!(store.ids().len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
