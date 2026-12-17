// SPDX-License-Identifier: GPL-3.0-or-later
//! JSON output identical to JavaScript's `JSON.stringify`, including the
//! ECMAScript number-to-string rules, so files we write match the originals.

use serde_json::Value;
use std::fmt::Write;

/// ECMAScript `Number::toString(x)` for finite numbers.
pub fn number_to_string(x: f64) -> String {
    if x.is_nan() {
        return "NaN".into();
    }
    if x == 0.0 {
        return "0".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "Infinity".into() } else { "-Infinity".into() };
    }
    let neg = x < 0.0;
    // Rust's `{:e}` prints the shortest round-trip digits, like JS.
    let e = format!("{:e}", x.abs());
    let (mant, exp) = e.split_once('e').unwrap();
    let exp: i32 = exp.parse().unwrap();
    let digits: String = mant.chars().filter(|c| *c != '.').collect();
    let k = digits.len() as i32;
    let n = exp + 1;
    let mut out = String::new();
    if neg {
        out.push('-');
    }
    if k <= n && n <= 21 {
        out.push_str(&digits);
        for _ in 0..(n - k) {
            out.push('0');
        }
    } else if 0 < n && n <= 21 {
        out.push_str(&digits[..n as usize]);
        out.push('.');
        out.push_str(&digits[n as usize..]);
    } else if -6 < n && n <= 0 {
        out.push_str("0.");
        for _ in 0..(-n) {
            out.push('0');
        }
        out.push_str(&digits);
    } else {
        out.push_str(&digits[..1]);
        if k > 1 {
            out.push('.');
            out.push_str(&digits[1..]);
        }
        out.push('e');
        out.push(if n - 1 >= 0 { '+' } else { '-' });
        write!(out, "{}", (n - 1).abs()).unwrap();
    }
    out
}

fn write_num(out: &mut String, n: &serde_json::Number) {
    if let Some(i) = n.as_i64() {
        if i.unsigned_abs() <= (1u64 << 53) {
            write!(out, "{i}").unwrap();
            return;
        }
    }
    match n.as_f64() {
        Some(f) if f.is_finite() => out.push_str(&number_to_string(f)),
        _ => out.push_str("null"),
    }
}

fn write_str(out: &mut String, s: &str) {
    // serde_json escapes exactly the set JSON.stringify escapes.
    out.push_str(&serde_json::to_string(s).unwrap());
}

/// `JSON.stringify(v)`.
pub fn stringify(v: &Value) -> String {
    let mut out = String::new();
    write_compact(&mut out, v);
    out
}

fn write_compact(out: &mut String, v: &Value) {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => write_num(out, n),
        Value::String(s) => write_str(out, s),
        Value::Array(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_compact(out, x);
            }
            out.push(']');
        }
        Value::Object(o) => {
            out.push('{');
            for (i, (k, x)) in o.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_str(out, k);
                out.push(':');
                write_compact(out, x);
            }
            out.push('}');
        }
    }
}

/// `JSON.stringify(v, null, 2)`.
pub fn stringify_pretty(v: &Value) -> String {
    let mut out = String::new();
    write_pretty(&mut out, v, 0);
    out
}

fn indent(out: &mut String, n: usize) {
    for _ in 0..n {
        out.push_str("  ");
    }
}

fn write_pretty(out: &mut String, v: &Value, lvl: usize) {
    match v {
        Value::Array(a) if !a.is_empty() => {
            out.push_str("[\n");
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push_str(",\n");
                }
                indent(out, lvl + 1);
                write_pretty(out, x, lvl + 1);
            }
            out.push('\n');
            indent(out, lvl);
            out.push(']');
        }
        Value::Object(o) if !o.is_empty() => {
            out.push_str("{\n");
            for (i, (k, x)) in o.iter().enumerate() {
                if i > 0 {
                    out.push_str(",\n");
                }
                indent(out, lvl + 1);
                write_str(out, k);
                out.push_str(": ");
                write_pretty(out, x, lvl + 1);
            }
            out.push('\n');
            indent(out, lvl);
            out.push('}');
        }
        other => write_compact(out, other),
    }
}

/// A JSON number holding `f`, stored as an integer when it is integral (as JS prints it).
pub fn num(f: f64) -> Value {
    if f.is_finite() && f.fract() == 0.0 && f.abs() <= 9_007_199_254_740_992.0 {
        Value::from(f as i64)
    } else if f.is_finite() {
        serde_json::Number::from_f64(f).map(Value::Number).unwrap_or(Value::Null)
    } else {
        Value::Null
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn numbers() {
        for (x, s) in [
            (0.45, "0.45"),
            (1e21, "1e+21"),
            (1e20, "100000000000000000000"),
            (0.000001, "0.000001"),
            (1e-7, "1e-7"),
            (1.5e-7, "1.5e-7"),
            (123.456, "123.456"),
            (-3.2, "-3.2"),
            (2.0, "2"),
        ] {
            assert_eq!(number_to_string(x), s, "{x}");
        }
    }
    #[test]
    fn pretty() {
        let v: Value = serde_json::from_str(r#"{"a":[],"b":{},"c":[1,{"d":0.5}]}"#).unwrap();
        assert_eq!(
            stringify_pretty(&v),
            "{\n  \"a\": [],\n  \"b\": {},\n  \"c\": [\n    1,\n    {\n      \"d\": 0.5\n    }\n  ]\n}"
        );
    }
}
