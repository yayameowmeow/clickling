// SPDX-License-Identifier: GPL-3.0-or-later
//! Reads JSON lines of raw character records, prints each normalized (compact).
use std::io::BufRead;
fn main() {
    for line in std::io::stdin().lock().lines() {
        let v: serde_json::Value = serde_json::from_str(&line.unwrap()).unwrap();
        let n = clickling_core::model::normalize(Some(&v));
        println!("{}", clickling_core::json::stringify(&serde_json::Value::Object(n)));
    }
}
