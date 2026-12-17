// SPDX-License-Identifier: GPL-3.0-or-later
//! Copy characters from an existing BUG Clicker installation on this PC.
//!
//! Sealed `.bcp` pictures are opened with that installation's machine key
//! (`keys/protect-local.bin`) and re-sealed with Clickling's own key, so
//! protected characters stay protected. Installations that keep their key
//! in the OS keyring (`keys/protect.bin`) can't be opened this way.

use clickling_core::protect::RestKey;
use clickling_core::store::{Store, list_files};
use std::path::Path;

/// Returns (copied, skipped).
pub fn import_installation(store: &Store, data_dir: &Path) -> Result<(usize, usize), String> {
    let src = data_dir.join("characters");
    let key = RestKey::open_existing(data_dir, &store.ident);
    let mut copied = 0;
    let mut skipped = 0;
    let mut ids: Vec<String> = std::fs::read_dir(&src)
        .map_err(|e| format!("Can't read {}: {e}", src.display()))?
        .filter_map(|e| e.ok())
        .filter(|e| e.path().join("character.json").is_file())
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    ids.sort();
    for id in ids {
        let from = src.join(&id);
        let files = list_files(&from);
        let has_bcp = files.iter().any(|f| f.to_ascii_lowercase().ends_with(".bcp"));
        if has_bcp && key.is_none() {
            skipped += 1;
            continue;
        }
        // A free id: keep the original when possible.
        let mut nid = id.clone();
        let mut n = 2;
        while store.exists(&nid) {
            nid = format!("{id}-{n}");
            n += 1;
        }
        let to = store.dir_of(&nid);
        if std::fs::create_dir_all(&to).is_err() {
            skipped += 1;
            continue;
        }
        let mut ok = true;
        for f in files {
            if f.ends_with(".tmp") || f.ends_with(".bak") {
                continue;
            }
            let Ok(b) = std::fs::read(from.join(&f)) else { continue };
            let out = if f.to_ascii_lowercase().ends_with(".bcp") {
                match key.as_ref().and_then(|k| k.open(&b)) {
                    Some(plain) => store.rest.seal(&plain),
                    None => {
                        ok = false;
                        break;
                    }
                }
            } else {
                b
            };
            if std::fs::write(to.join(&f), out).is_err() {
                ok = false;
                break;
            }
        }
        if ok {
            store.invalidate(&nid);
            copied += 1;
        } else {
            let _ = std::fs::remove_dir_all(&to);
            skipped += 1;
        }
    }
    if copied == 0 && skipped > 0 && key.is_none() {
        return Err("Those characters are sealed with a key Clickling can't open (BUG Clicker keyring mode).".into());
    }
    Ok((copied, skipped))
}
