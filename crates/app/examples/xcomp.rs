// SPDX-License-Identifier: GPL-3.0-or-later
//! Test helper: a tiny X compositor for headless X servers (Xvfb), so
//! see-through pet windows are blended over a wallpaper the way a desktop
//! compositor would show them (for screenshots and recordings).
//!
//! Usage: DISPLAY=:93 xcomp WALLPAPER.png
//!
//! It redirects all top-level windows, then about 30 times a second draws the
//! wallpaper and every mapped window (alpha-blended when it has an alpha
//! channel) into the composite overlay window, which ignores input.

#[cfg(target_os = "linux")]
fn main() {
    use x11rb::connection::Connection;
    use x11rb::protocol::composite::{ConnectionExt as _, Redirect};
    use x11rb::protocol::render::{self, ConnectionExt as _, CreatePictureAux, PictOp};
    use x11rb::protocol::shape::SK;
    use x11rb::protocol::xfixes::ConnectionExt as _;
    use x11rb::wrapper::ConnectionExt as _;
    use x11rb::protocol::xproto::{ConnectionExt as _, ImageFormat, MapState, WindowClass};

    let wall = std::env::args().nth(1).expect("usage: xcomp WALLPAPER.png");
    let (conn, screen_num) = x11rb::connect(None).expect("connect");
    let screen = conn.setup().roots[screen_num].clone();
    let (root, sw, sh) = (screen.root, screen.width_in_pixels, screen.height_in_pixels);
    conn.composite_query_version(0, 4).unwrap().reply().unwrap();
    conn.xfixes_query_version(5, 0).unwrap().reply().unwrap();
    conn.composite_redirect_subwindows(root, Redirect::MANUAL).unwrap();

    let formats = conn.render_query_pict_formats().unwrap().reply().unwrap();
    let format_for = |visual: u32| -> Option<render::Pictformat> {
        formats.screens.iter().flat_map(|s| &s.depths).flat_map(|d| &d.visuals).find(|v| v.visual == visual).map(|v| v.format)
    };
    let has_alpha = |f: render::Pictformat| formats.formats.iter().any(|i| i.id == f && i.direct.alpha_mask != 0);
    let root_fmt = format_for(screen.root_visual).expect("root format");

    // Announce a compositing manager (apps such as Chromium check this
    // before they ask for see-through windows).
    let cm_win = conn.generate_id().unwrap();
    conn.create_window(0, cm_win, root, -10, -10, 1, 1, 0, WindowClass::INPUT_ONLY, 0, &Default::default()).unwrap();
    let cm_atom = conn.intern_atom(false, format!("_NET_WM_CM_S{screen_num}").as_bytes()).unwrap().reply().unwrap().atom;
    conn.set_selection_owner(cm_win, cm_atom, x11rb::CURRENT_TIME).unwrap();

    // The overlay window shows our drawing and lets input through.
    let overlay = conn.composite_get_overlay_window(root).unwrap().reply().unwrap().overlay_win;
    let empty = conn.generate_id().unwrap();
    conn.xfixes_create_region(empty, &[]).unwrap();
    conn.xfixes_set_window_shape_region(overlay, SK::INPUT, 0, 0, empty).unwrap();
    let out_pic = conn.generate_id().unwrap();
    conn.render_create_picture(out_pic, overlay, root_fmt, &CreatePictureAux::new()).unwrap();

    // Wallpaper and back buffer pixmaps (depth of the root).
    let depth = screen.root_depth;
    let mk = |w: u16, h: u16| {
        let p = conn.generate_id().unwrap();
        conn.create_pixmap(depth, p, root, w, h).unwrap();
        let pic = conn.generate_id().unwrap();
        conn.render_create_picture(pic, p, root_fmt, &CreatePictureAux::new()).unwrap();
        (p, pic)
    };
    let (wall_pm, wall_pic) = mk(sw, sh);
    let (_back_pm, back_pic) = mk(sw, sh);
    let img = image::open(&wall).expect("wallpaper").to_rgba8();
    let img = image::imageops::resize(&img, sw as u32, sh as u32, image::imageops::FilterType::Triangle);
    let gc = conn.generate_id().unwrap();
    conn.create_gc(gc, wall_pm, &Default::default()).unwrap();
    let rows = 32u32;
    for y0 in (0..sh as u32).step_by(rows as usize) {
        let h = rows.min(sh as u32 - y0);
        let mut data = Vec::with_capacity((sw as u32 * h * 4) as usize);
        for y in y0..y0 + h {
            for x in 0..sw as u32 {
                let p = img.get_pixel(x, y);
                data.extend_from_slice(&[p[2], p[1], p[0], 255]);
            }
        }
        conn.put_image(ImageFormat::Z_PIXMAP, wall_pm, gc, sw, h as u16, 0, y0 as i16, 0, depth, &data).unwrap();
    }
    conn.sync().unwrap();
    eprintln!("xcomp: compositing {sw}x{sh}");

    loop {
        conn.render_composite(PictOp::SRC, wall_pic, 0u32, back_pic, 0, 0, 0, 0, 0, 0, sw, sh).unwrap();
        let children = conn.query_tree(root).unwrap().reply().map(|t| t.children).unwrap_or_default();
        for w in children {
            if w == overlay {
                continue;
            }
            let Ok(Ok(a)) = conn.get_window_attributes(w).map(|c| c.reply()) else { continue };
            if a.map_state != MapState::VIEWABLE || a.class != WindowClass::INPUT_OUTPUT {
                continue;
            }
            let Ok(Ok(g)) = conn.get_geometry(w).map(|c| c.reply()) else { continue };
            let Some(fmt) = format_for(a.visual) else { continue };
            let pm = conn.generate_id().unwrap();
            if !conn.composite_name_window_pixmap(w, pm).is_ok_and(|c| c.check().is_ok()) {
                continue;
            }
            let pic = conn.generate_id().unwrap();
            if conn.render_create_picture(pic, pm, fmt, &CreatePictureAux::new()).is_ok_and(|c| c.check().is_ok()) {
                let op = if has_alpha(fmt) { PictOp::OVER } else { PictOp::SRC };
                let bw = g.border_width * 2;
                let _ = conn.render_composite(op, pic, 0u32, back_pic, 0, 0, 0, 0, g.x, g.y, g.width + bw, g.height + bw);
                let _ = conn.render_free_picture(pic);
            }
            let _ = conn.free_pixmap(pm);
        }
        conn.render_composite(PictOp::SRC, back_pic, 0u32, out_pic, 0, 0, 0, 0, 0, 0, sw, sh).unwrap();
        conn.sync().unwrap();
        while let Ok(Some(_)) = conn.poll_for_event() {}
        std::thread::sleep(std::time::Duration::from_millis(33));
    }
}

#[cfg(not(target_os = "linux"))]
fn main() {}
