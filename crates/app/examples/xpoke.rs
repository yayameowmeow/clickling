// SPDX-License-Identifier: GPL-3.0-or-later
//! Test helper: synthesize pointer input on an X display with XTest.
//! Usage: xpoke move X Y | click X Y [BUTTON] | down X Y [B] | up [B] |
//!        drag X1 Y1 X2 Y2 [STEPS] | rub X Y DX SECONDS | sleep MS |
//!        type TEXT | key NAME[+NAME]   (several allowed, separated by `,`)

#[cfg(target_os = "linux")]
fn main() {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::ConnectionExt as _;
    use x11rb::protocol::xtest::ConnectionExt as _;
    let (conn, screen) = x11rb::connect(None).expect("connect");
    let root = conn.setup().roots[screen].root;
    // `a b, c d` and `a b , c d` both separate commands.
    let mut args: Vec<String> = Vec::new();
    for a in std::env::args().skip(1) {
        match a.strip_suffix(',') {
            Some(head) if !head.is_empty() => {
                args.push(head.to_string());
                args.push(",".into());
            }
            _ => args.push(a),
        }
    }
    let sleep = |ms: u64| std::thread::sleep(std::time::Duration::from_millis(ms));
    let mv = |x: i16, y: i16| {
        conn.xtest_fake_input(6, 0, 0, root, x, y, 0).unwrap();
        conn.get_input_focus().unwrap().reply().unwrap();
    };
    let btn = |press: bool, b: u8| {
        conn.xtest_fake_input(if press { 4 } else { 5 }, b, 0, root, 0, 0, 0).unwrap();
        conn.get_input_focus().unwrap().reply().unwrap();
    };
    // keysym -> (keycode, needs shift)
    let setup = conn.setup();
    let (min, max) = (setup.min_keycode, setup.max_keycode);
    let map = conn.get_keyboard_mapping(min, max - min + 1).unwrap().reply().unwrap();
    let per = map.keysyms_per_keycode as usize;
    let code_of = |sym: u32| -> Option<(u8, bool)> {
        for (i, ks) in map.keysyms.chunks(per).enumerate() {
            if ks.first() == Some(&sym) {
                return Some((min + i as u8, false));
            }
            if ks.get(1) == Some(&sym) {
                return Some((min + i as u8, true));
            }
        }
        None
    };
    let key = |code: u8, press: bool| {
        conn.xtest_fake_input(if press { 2 } else { 3 }, code, 0, root, 0, 0, 0).unwrap();
        conn.get_input_focus().unwrap().reply().unwrap();
    };
    let shift = code_of(0xffe1).map(|c| c.0).unwrap_or(50);
    let named = |n: &str| -> u32 {
        match n.to_ascii_lowercase().as_str() {
            "return" | "enter" => 0xff0d,
            "tab" => 0xff09,
            "escape" | "esc" => 0xff1b,
            "backspace" => 0xff08,
            "ctrl" => 0xffe3,
            "shift" => 0xffe1,
            "alt" => 0xffe9,
            "space" => 0x20,
            other => other.chars().next().map(|c| c as u32).unwrap_or(0),
        }
    };
    for cmd in args.split(|a| a == ",") {
        let n = |i: usize| cmd.get(i).and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);
        match cmd.first().map(String::as_str) {
            Some("move") => mv(n(1) as i16, n(2) as i16),
            Some("click") => {
                let b = if cmd.len() > 3 { n(3) as u8 } else { 1 };
                mv(n(1) as i16, n(2) as i16);
                sleep(30);
                btn(true, b);
                sleep(80);
                btn(false, b);
            }
            Some("down") => {
                mv(n(1) as i16, n(2) as i16);
                sleep(30);
                btn(true, if cmd.len() > 3 { n(3) as u8 } else { 1 });
            }
            Some("up") => btn(false, if cmd.len() > 1 { n(1) as u8 } else { 1 }),
            Some("drag") => {
                let steps = if cmd.len() > 5 { n(5) } else { 30 };
                mv(n(1) as i16, n(2) as i16);
                sleep(40);
                btn(true, 1);
                for i in 1..=steps {
                    let t = i as f32 / steps as f32;
                    mv((n(1) as f32 + (n(3) - n(1)) as f32 * t) as i16, (n(2) as f32 + (n(4) - n(2)) as f32 * t) as i16);
                    sleep(16);
                }
                sleep(60);
                btn(false, 1);
            }
            Some("rub") => {
                let (x, y, dx) = (n(1), n(2), n(3));
                let until = std::time::Instant::now() + std::time::Duration::from_millis((n(4).max(1) * 1000) as u64);
                let mut t = 0.0f32;
                while std::time::Instant::now() < until {
                    mv((x as f32 + dx as f32 * (t * 9.0).sin()) as i16, y as i16);
                    t += 0.016;
                    sleep(16);
                }
            }
            Some("sleep") => sleep(n(1) as u64),
            Some("type") => {
                let text = cmd[1..].join(" ");
                for ch in text.chars() {
                    let Some((code, sh)) = code_of(ch as u32) else {
                        eprintln!("no key for {ch:?}");
                        continue;
                    };
                    if sh {
                        key(shift, true);
                    }
                    key(code, true);
                    key(code, false);
                    if sh {
                        key(shift, false);
                    }
                    sleep(8);
                }
            }
            Some("key") => {
                let codes: Vec<u8> = cmd.get(1).map(|c| c.split('+').filter_map(|k| code_of(named(k)).map(|c| c.0)).collect()).unwrap_or_default();
                for &c in &codes {
                    key(c, true);
                }
                for &c in codes.iter().rev() {
                    key(c, false);
                }
            }
            Some("pos") => {
                let r = conn.query_pointer(root).unwrap().reply().unwrap();
                println!("{} {} child 0x{:x}", r.root_x, r.root_y, r.child);
            }
            _ => eprintln!("unknown command {cmd:?}"),
        }
    }
    conn.get_input_focus().unwrap().reply().unwrap();
    sleep(50);
}

#[cfg(not(target_os = "linux"))]
fn main() {}
