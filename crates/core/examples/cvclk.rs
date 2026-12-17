// SPDX-License-Identifier: GPL-3.0-or-later
//! Inspect / convert .cvclk and .cvpart containers.
//!   cvclk unpack <file>                 print header and bundle JSON
//!   cvclk pack <bundle.json> <out> [--locked] [--owner CODE] [--part]
//!   cvclk owner <file> <CODE>           check a creator password
//!   cvclk export <datadir> <id> <out> [--locked] [--owner CODE]
//!   cvclk import <datadir> <file> [CODE]
//!   cvclk partexport <datadir> <id> <out> [--locked]
//!   cvclk partimport <datadir> <file> <id>
use clickling_core::protect::*;
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let id = LocalIdentity::detect();
    match a.first().map(String::as_str) {
        Some("unpack") => {
            let u = unpack(&std::fs::read(&a[1]).unwrap()).unwrap();
            println!("{}", serde_json::json!({"kind": format!("{:?}", u.kind), "header": u.header, "pcOk": pc_ok(&u.header, &id)}));
            println!("{}", u.text);
        }
        Some("pack") => {
            let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&a[1]).unwrap()).unwrap();
            let locked = a.iter().any(|x| x == "--locked");
            let owner = a.iter().position(|x| x == "--owner").map(|i| a[i + 1].clone());
            let kind = if a.iter().any(|x| x == "--part") { Kind::Part } else { Kind::Clk };
            std::fs::write(&a[2], pack(&v, kind, &PackOptions { locked, owner }, &id)).unwrap();
        }
        Some("owner") => {
            let u = unpack(&std::fs::read(&a[1]).unwrap()).unwrap();
            println!("{}", owner_ok(&u.header, &a[2]));
        }
        Some("bcp") => {
            let k = RestKey::open_existing(std::path::Path::new(&a[1]), &id).expect("key");
            let out = k.open(&std::fs::read(&a[2]).unwrap()).expect("open");
            std::fs::write(&a[3], out).unwrap();
        }
        Some("export") => {
            let st = clickling_core::store::Store::open(std::path::Path::new(&a[1])).unwrap();
            let o = clickling_core::bundle::ExportOptions {
                allow_reexport: !a.iter().any(|x| x == "--locked"),
                owner_code: a.iter().position(|x| x == "--owner").map(|i| a[i + 1].clone()).unwrap_or_default(),
                ..Default::default()
            };
            clickling_core::bundle::export_to(&st, &[a[2].clone()], std::path::Path::new(&a[3]), &o).unwrap();
        }
        Some("import") => {
            let st = clickling_core::store::Store::open(std::path::Path::new(&a[1])).unwrap();
            let o = clickling_core::bundle::ImportOptions { owner_code: a.get(3).cloned().unwrap_or_default(), ..Default::default() };
            let r = clickling_core::bundle::import_file(&st, std::path::Path::new(&a[2]), &|_| None, &o).unwrap();
            println!("{r:?}");
        }
        Some("partexport") => {
            let st = clickling_core::store::Store::open(std::path::Path::new(&a[1])).unwrap();
            let p = clickling_core::bundle::build_parts(&st, &a[2], None).unwrap();
            clickling_core::bundle::write_parts(std::path::Path::new(&a[3]), &p, a.iter().any(|x| x == "--locked"), &st).unwrap();
        }
        Some("partimport") => {
            let st = clickling_core::store::Store::open(std::path::Path::new(&a[1])).unwrap();
            println!("{:?}", clickling_core::bundle::import_part_file(&st, std::path::Path::new(&a[2]), &a[3]).unwrap());
        }
        _ => eprintln!("usage: cvclk unpack|pack|owner ..."),
    }
}
