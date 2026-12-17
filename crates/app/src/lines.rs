// SPDX-License-Identifier: GPL-3.0-or-later
//! Picking what a character says.

use clickling_core::js::Obj;
use serde_json::Value;
use std::collections::HashMap;

/// Trimmed, de-duplicated, non-empty lines of a list.
pub fn pool(c: &Obj, key: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for v in c.get(key).and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]) {
        let s = v.as_str().unwrap_or("").trim().to_string();
        if !s.is_empty() && !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

#[derive(Default)]
pub struct Picker {
    bags: HashMap<String, (Vec<String>, Vec<String>)>,
    last: HashMap<String, String>,
}

impl Picker {
    /// Pick a line from `key` honoring inOrder / noRepeat.
    pub fn pick(&mut self, c: &Obj, key: &str) -> Option<String> {
        let p = pool(c, key);
        if p.is_empty() {
            return None;
        }
        let in_order = c.get("inOrder") == Some(&Value::Bool(true));
        let no_repeat = c.get("noRepeat") != Some(&Value::Bool(false));
        let last = self.last.get(key).cloned();
        let s = if in_order {
            let i = last.as_ref().and_then(|l| p.iter().position(|x| x == l)).map(|i| (i + 1) % p.len()).unwrap_or(0);
            p[i].clone()
        } else if no_repeat && p.len() > 1 {
            let (src, bag) = self.bags.entry(key.to_string()).or_default();
            if *src != p || bag.is_empty() {
                *src = p.clone();
                *bag = p.clone();
                // Fisher–Yates
                for i in (1..bag.len()).rev() {
                    let j = rand::random_range(0..=i);
                    bag.swap(i, j);
                }
            }
            if bag.len() > 1 && last.as_deref() == bag.last().map(String::as_str) {
                let n = bag.len() - 1;
                bag.swap(0, n);
            }
            bag.pop().unwrap()
        } else {
            p[rand::random_range(0..p.len())].clone()
        };
        self.last.insert(key.to_string(), s.clone());
        Some(s)
    }
}

/// Split a line on `//` (not preceded by `:`) into up to 12 bubbles.
pub fn split_seq(s: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let b: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < b.len() {
        if b[i] == '/' && i + 1 < b.len() && b[i + 1] == '/' && (i == 0 || b[i - 1] != ':') {
            parts.push(std::mem::take(&mut cur));
            i += 2;
            while i < b.len() && b[i] == '/' {
                i += 1;
            }
            continue;
        }
        cur.push(b[i]);
        i += 1;
    }
    parts.push(cur);
    let mut out: Vec<String> = parts.into_iter().map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect();
    out.truncate(12);
    if out.is_empty() {
        out.push(s.trim().to_string());
    }
    out
}

/// Replace `{메모}`, `{memo}`, `{メモ}`, `{備註}` (case-insensitive).
pub fn fill_memo(s: &str, memo: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        if let Some(j) = after.find('}') {
            let tag = &after[..j];
            if ["메모", "memo", "メモ", "備註"].iter().any(|t| t.eq_ignore_ascii_case(tag)) {
                out.push_str(memo);
                rest = &after[j + 1..];
                continue;
            }
        }
        out.push('{');
        rest = after;
    }
    out + rest
}

/// The style id of a line: `lineStyles[key][idx] || lineStyleDef[key] || ""`.
pub fn style_of(c: &Obj, key: &str, text: &str) -> String {
    let list = c.get(key).and_then(Value::as_array);
    let idx = list.and_then(|l| l.iter().position(|v| v.as_str().map(str::trim) == Some(text.trim())));
    if let Some(i) = idx {
        if let Some(s) = c.get("lineStyles").and_then(|m| m.get(key)).and_then(|a| a.get(i)).and_then(Value::as_str) {
            if !s.is_empty() {
                return s.to_string();
            }
        }
    }
    c.get("lineStyleDef").and_then(|m| m.get(key)).and_then(Value::as_str).unwrap_or("").to_string()
}

/// The line sound of a line, if any: (file, a, b, v).
pub fn sound_of(c: &Obj, key: &str, text: &str) -> Option<(String, f64, f64, f64)> {
    let list = c.get(key).and_then(Value::as_array)?;
    let i = list.iter().position(|v| v.as_str().map(str::trim) == Some(text.trim()))?;
    let s = c.get("lineSounds")?.get(key)?.get(i)?;
    Some((
        s.get("f")?.as_str()?.to_string(),
        s.get("a").and_then(Value::as_f64).unwrap_or(0.0),
        s.get("b").and_then(Value::as_f64).unwrap_or(0.0),
        s.get("v").and_then(Value::as_f64).unwrap_or(1.0),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn split() {
        assert_eq!(split_seq("a // b//c"), vec!["a", "b", "c"]);
        assert_eq!(split_seq("see https://x.y"), vec!["see https://x.y"]);
        assert_eq!(fill_memo("do {MEMO}!", "it"), "do it!");
    }
    #[test]
    fn no_repeat_never_repeats() {
        let c: Obj = serde_json::from_str(r#"{"lines":["a","b","c"],"noRepeat":true}"#).unwrap();
        let mut p = Picker::default();
        let mut last = String::new();
        for _ in 0..200 {
            let s = p.pick(&c, "lines").unwrap();
            assert_ne!(s, last);
            last = s;
        }
    }
}
