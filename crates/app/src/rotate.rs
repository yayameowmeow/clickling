// SPDX-License-Identifier: GPL-3.0-or-later
//! Characters taking turns on the desktop ("rotation").
//!
//! Only characters in the pool are managed. Each period (app start, hour,
//! six hours or day) a new set of `count` characters is picked; characters
//! joined by `pairs` always appear together.

use crate::settings::Rotate;
use rand::seq::SliceRandom;
use std::collections::BTreeMap;

/// The key of the current period; a new key means a new pick.
pub fn period_key(every: &str, launch_ms: i64, now_ms: i64) -> String {
    let stamp = crate::remind::local_stamp(now_ms); // YYYY-MM-DD-HHMMSS
    let date = &stamp[..10];
    let hour: u32 = stamp[11..13].parse().unwrap_or(0);
    match every {
        "hour" => format!("{date}h{hour}"),
        "6h" => format!("{date}q{}", hour / 6),
        "day" => date.to_string(),
        _ => format!("start:{launch_ms}"),
    }
}

/// Group the pool into units joined by pairs (treated as undirected).
pub fn units(pool: &[String], pairs: &BTreeMap<String, String>) -> Vec<Vec<String>> {
    let idx = |id: &str| pool.iter().position(|p| p == id);
    let mut parent: Vec<usize> = (0..pool.len()).collect();
    fn find(p: &mut Vec<usize>, i: usize) -> usize {
        let mut r = i;
        while p[r] != r {
            r = p[r];
        }
        let mut i = i;
        while p[i] != r {
            let n = p[i];
            p[i] = r;
            i = n;
        }
        r
    }
    for (a, b) in pairs {
        if let (Some(i), Some(j)) = (idx(a), idx(b)) {
            let (ri, rj) = (find(&mut parent, i), find(&mut parent, j));
            if ri != rj {
                parent[rj] = ri;
            }
        }
    }
    let mut groups: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    for i in 0..pool.len() {
        let r = find(&mut parent, i);
        groups.entry(r).or_default().push(pool[i].clone());
    }
    groups.into_values().collect()
}

/// Pick the characters to show.
pub fn pick(r: &Rotate, rng: &mut impl rand::Rng) -> Vec<String> {
    let count = (r.count.max(1)) as usize;
    let base = units(&r.pool, &r.pairs);
    if base.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for _ in 0..12 {
        let mut us = base.clone();
        us.shuffle(rng);
        out.clear();
        for u in &us {
            if out.len() + u.len() <= count {
                out.extend(u.iter().cloned());
            }
        }
        if out.is_empty() {
            out = us[0].iter().take(count).cloned().collect();
        }
        let mut a = out.clone();
        let mut b = r.shown.clone();
        a.sort();
        b.sort();
        if a != b || base.len() <= 1 {
            break;
        }
    }
    out
}

/// How to turn the pets currently showing pool characters into `picked`:
/// `(keep, reassign: (pet index, new char), close: pet index, add: chars)`.
pub struct Plan {
    pub reassign: Vec<(usize, String)>,
    pub close: Vec<usize>,
    pub add: Vec<String>,
}

pub fn plan(current: &[(usize, String)], picked: &[String]) -> Plan {
    let mut todo: Vec<String> = picked.to_vec();
    let mut free = Vec::new();
    for (i, c) in current {
        if let Some(k) = todo.iter().position(|t| t == c) {
            todo.remove(k);
        } else {
            free.push(*i);
        }
    }
    let mut reassign = Vec::new();
    let mut close = Vec::new();
    for i in free {
        if todo.is_empty() {
            close.push(i);
        } else {
            reassign.push((i, todo.remove(0)));
        }
    }
    Plan { reassign, close, add: todo }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::SeedableRng;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn pairs_stay_together() {
        let mut r = Rotate { on: true, pool: s(&["a", "b", "c", "d"]), count: 2, ..Default::default() };
        r.pairs.insert("a".into(), "b".into());
        let mut rng = rand::rngs::StdRng::seed_from_u64(7);
        for _ in 0..50 {
            let p = pick(&r, &mut rng);
            assert!(p.len() <= 2 && !p.is_empty());
            assert_eq!(p.contains(&"a".to_string()), p.contains(&"b".to_string()));
        }
    }

    #[test]
    fn oversize_unit_is_cut() {
        let mut r = Rotate { on: true, pool: s(&["a", "b", "c"]), count: 1, ..Default::default() };
        r.pairs.insert("a".into(), "b".into());
        r.pairs.insert("b".into(), "c".into());
        let mut rng = rand::rngs::StdRng::seed_from_u64(1);
        assert_eq!(pick(&r, &mut rng).len(), 1);
    }

    #[test]
    fn plan_keeps_matches() {
        let p = plan(&[(0, "a".into()), (1, "x".into()), (2, "y".into())], &s(&["a", "b"]));
        assert_eq!(p.reassign, vec![(1, "b".to_string())]);
        assert_eq!(p.close, vec![2]);
        assert!(p.add.is_empty());
        let p = plan(&[], &s(&["a", "b"]));
        assert_eq!(p.add, s(&["a", "b"]));
    }

    #[test]
    fn keys() {
        assert_eq!(period_key("start", 42, 0), "start:42");
        let k = period_key("6h", 0, 1_800_000_000_000);
        assert!(k.contains('q'));
    }
}
