// SPDX-License-Identifier: GPL-3.0-or-later
//! The original Sproutling and its optional cursor-following variant.
//! Art by yayameowmeow, CC BY-SA 4.0 (assets/sproutling/LICENSE.md).

use crate::settings::State;
use clickling_core::{js::Obj, sproutling::SHARED, store::Store};

macro_rules! files {
    ($dir:literal, $($name:literal),* $(,)?) => {
        &[$(($name, include_bytes!(concat!("../assets/sproutling/", $dir, $name)))),*]
    };
}

const ORIGINAL: &[(&str, &[u8])] = files!("", "head1.png", "head4.png", "head5.png");
const EYES: &[(&str, &[u8])] = files!("eyes/", "head1.png", "head4.png", "head5.png", "eye_mask.png", "eye_pupil.png");
const SETTINGS: &str = include_str!("../assets/sproutling/character.json");
const OVERRIDES: &str = include_str!("../assets/sproutling/eyes/overrides.json");

/// Choose the first pet before adding the optional character, even if it
/// would sort ahead of an existing library's first character.
pub fn initialize(store: &Store, state: &mut State) {
    let mut ids = store.ids();
    if ids.is_empty() {
        match install(store, false) {
            Ok(id) => ids.push(id),
            Err(e) => {
                log::error!("default character: {e}");
                return;
            }
        }
    }
    if state.pets.is_empty() {
        let id = ids.iter().find(|id| *id == "default")
            .or_else(|| ids.iter().find(|id| Some(*id) != state.sproutling_eyes.as_ref()))
            .unwrap_or(&ids[0]);
        let pet = state.new_pet(id, 160.0);
        state.pets.push(pet);
    }
    if state.sproutling_eyes.is_none() {
        match add_eyes(store) {
            Ok(id) => state.sproutling_eyes = Some(id),
            Err(e) => log::error!("Sproutling (eyes): {e}"),
        }
    }
}

pub fn add_eyes(store: &Store) -> std::io::Result<String> {
    // Settings can be reset or lost while the library is still intact.
    for id in store.ids() {
        let c = store.read(&id);
        if c.get("clkBase").and_then(|v| v.as_str()) == Some("sproutling") || c["name"] == "Sproutling (eyes)" {
            return Ok(id);
        }
    }
    install(store, true)
}

fn install(store: &Store, eyes: bool) -> std::io::Result<String> {
    let mut settings: Obj = serde_json::from_str(SETTINGS)?;
    let (shared, heads) = if eyes {
        settings.extend(serde_json::from_str::<Obj>(OVERRIDES)?);
        (&[][..], EYES)
    } else {
        (SHARED, ORIGINAL)
    };
    let id = store.create(settings["name"].as_str().unwrap())?;
    let dir = store.dir_of(&id);
    let result = shared.iter().chain(heads)
        .try_for_each(|(name, bytes)| std::fs::write(dir.join(name), bytes))
        .and_then(|()| store.write(&id, &settings, true));
    if let Err(e) = result {
        // Only the fresh directory allocated above belongs to this attempt.
        let _ = store.remove(&id);
        return Err(e);
    }
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clickling_core::{bundle, eyes::Eyes, tweens};
    use std::fs;

    fn library() -> Store {
        let dir = std::env::temp_dir().join(format!("clickling-sproutling-{}", rand::random::<u64>()));
        Store::open(&dir).unwrap()
    }

    #[test]
    fn original_is_default_and_only_changed_pictures_are_installed_twice() {
        let store = library();
        let mut state = State::default();
        initialize(&store, &mut state);
        let variant = state.sproutling_eyes.as_deref().unwrap();
        assert_eq!(store.ids().len(), 2);
        assert_eq!(state.pets.len(), 1);
        assert_eq!(state.pets[0].char_id, "Sproutling");
        assert_eq!(store.read(variant)["name"], "Sproutling (eyes)");
        assert!(Eyes::parse(&store.read("Sproutling")).is_none());
        let rig = Eyes::parse(&store.read(variant)).unwrap();
        assert_eq!((rig.radius, rig.convergence, rig.idle_ms), (400., 70., 2000.));
        assert_eq!(rig.eyes.len(), 2);
        assert!(rig.eyes.iter().all(|e| e.pupil.angle == 0.));

        for id in ["Sproutling", variant] {
            let c = store.read(id);
            assert_eq!(c["author"]["name"], "yayameowmeow");
            let mut named: Vec<_> = clickling_core::model::all_slots().iter()
                .filter_map(|k| c[k.as_str()].as_str()).filter(|s| !s.is_empty()).collect();
            named.extend(c["rig"].as_array().unwrap().iter().map(|p| p["img"].as_str().unwrap()));
            let lift = tweens::of(&c, "body2");
            assert!(!lift.in_.is_empty() && !lift.out.is_empty() && !lift.reverse);
            named.extend(lift.in_.iter().chain(&lift.out).map(|f| f.file.as_str()));
            let heads = if id == variant {
                named.extend(rig.files());
                EYES
            } else {
                ORIGINAL
            };
            named.sort();
            named.dedup();
            let mut bundled: Vec<_> = SHARED.iter().chain(heads).map(|(n, _)| *n).collect();
            bundled.sort();
            assert_eq!(named, bundled);
            for (n, b) in SHARED.iter().chain(heads) {
                assert_eq!(store.dir_of(id).join(n).exists(), id != variant || heads.iter().any(|(file, _)| file == n));
                assert!(store.read_file(id, n).unwrap() == *b, "{n}");
                let im = image::load_from_memory(b).unwrap();
                assert!(im.width() <= 600 && im.height() <= 600, "{n}");
            }
            for event in ["pickup", "drop"] {
                assert!(c.get("clkTransitions").and_then(|t| t.get(event)).is_none());
            }
            assert!(c["lines"].as_array().unwrap().len() > 3);
        }
        fs::remove_dir_all(store.data_dir).unwrap();
    }

    #[test]
    fn upgrade_preserves_edits_desktop_and_deliberate_deletions() {
        let store = library();
        let old = install(&store, false).unwrap();
        store.write_kv(&old, &[("name", "My custom Sproutling".into())]).unwrap();
        let dir = store.dir_of(&old);
        let settings = fs::read(dir.join("character.json")).unwrap();
        fs::write(dir.join("body.png"), b"custom").unwrap();
        let other = store.create("Zebra").unwrap();
        let mut state = State::default();
        let pet = state.new_pet(&other, 321.);
        state.pets.push(pet);
        initialize(&store, &mut state);
        let variant = state.sproutling_eyes.clone().unwrap();
        assert_eq!(state.pets[0].char_id, other);
        assert_eq!(state.pets[0].size, 321.);
        assert_eq!(fs::read(dir.join("character.json")).unwrap(), settings);
        assert_eq!(fs::read(dir.join("body.png")).unwrap(), b"custom");
        assert!(store.read_file(&variant, "body.png").unwrap() != b"custom");
        store.write_kv(&variant, &[("name", "Renamed".into())]).unwrap();
        state.save(&store.data_dir).unwrap();
        let mut state = State::load(&store.data_dir);
        initialize(&store, &mut state);
        assert_eq!(store.ids().len(), 3);
        assert_eq!(store.read(&variant)["name"], "Renamed");
        assert_eq!(add_eyes(&store).unwrap(), variant);
        store.remove(&variant).unwrap();
        initialize(&store, &mut state);
        assert_eq!(store.ids(), [old, other]);
        fs::remove_dir_all(store.data_dir).unwrap();
    }

    #[test]
    fn variant_survives_original_removal_and_exports_standalone() {
        let store = library();
        let mut state = State::default();
        initialize(&store, &mut state);
        let id = state.sproutling_eyes.unwrap();
        store.remove("Sproutling").unwrap();
        let fresh = Store::open(&store.data_dir).unwrap();
        let loaded = crate::assets::CharAssets::decode(&fresh, &id, &fresh.read(&id));
        for key in ["body", "head1", "head2", "head3", "rig:r1", "tw:tw_body2_in1.png", "eye_mask.png", "eye_pupil.png"] {
            assert!(loaded.contains_key(key), "{key}");
        }
        let pic = fresh.read_file(&id, "head3.png").unwrap();
        fresh.put_slot_image(&id, "body", &pic, false).unwrap();
        tweens::add(&fresh, &id, "body2", "in", &[(pic.clone(), 40.)], false).unwrap();
        assert_eq!(tweens::of(&fresh.read(&id), "body2").in_[2].file, "tw_body2_in3.png");
        let path = store.data_dir.join("test.cvclk");
        bundle::export_to(&fresh, &[id], &path, &bundle::ExportOptions { allow_reexport: true, ..Default::default() }).unwrap();
        let imported = bundle::import_file(&fresh, &path, &|_| None, &Default::default()).unwrap().added[0].clone();
        let c = fresh.read(&imported);
        assert!(c.get("clkBase").is_none());
        assert!(Eyes::parse(&c).is_some());
        assert!(fresh.slot_image(&imported, &c, "body").unwrap() == pic);
        assert_eq!(tweens::of(&c, "body2").in_.len(), 3);
        assert_eq!(c["rig"].as_array().unwrap().len(), 1);
        for key in ["body2", "head2", "head3"] {
            assert!(fresh.slot_image(&imported, &c, key).is_some(), "{key}");
        }
        fs::remove_dir_all(store.data_dir).unwrap();
    }
}
