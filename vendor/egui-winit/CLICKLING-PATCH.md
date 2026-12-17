# egui-winit 0.38.1, patched for Clickling

An unmodified copy of [egui-winit](https://github.com/emilk/egui) 0.38.1 from
crates.io (license: MIT OR Apache-2.0, copyright the egui authors), with two
changes in `src/lib.rs`.

## No shadow on Windows (`create_winit_window_attributes`)

On Windows, egui-winit asks winit for the "undecorated shadow" on every window
without decorations. winit draws that shadow by moving the client area down
1 px, which leaves a colored line and a drop shadow around transparent windows
on Windows 10. The patched copy honors `ViewportBuilder::with_has_shadow(false)`
on Windows as well, so Clickling's pet windows get no shadow and no line.

## Frame-rate limit for pointer motion (`set_min_motion_frame_interval`)

egui-winit asks for a repaint on every pointer motion event, and egui asks for
another right after every frame that had input. Clickling runs without vsync,
so moving the mouse over a pet or the settings window drew a frame per motion
event: 1,800–2,500 frames a second with a fast mouse, most of a CPU core.

The patched copy adds `set_min_motion_frame_interval`. Clickling sets it from
its frame-rate limit (Settings, 60 fps by default; Monitor uses the fastest
monitor a window is on; Off sets zero, the upstream behavior). Motion that comes sooner than that after a window's last frame is
held instead of handed to egui: the latest position (`CursorMoved`) and the
summed raw movement (`on_mouse_motion`). The window's repaint is scheduled for
when the limit allows, and its next frame takes the held motion. Buttons,
keys, scrolling, touch and the pointer entering or leaving still repaint at
once, and they deliver any held motion first so egui sees events in order.
Other windows are not slowed. The held frame is scheduled once per frame, not
per event: asking again with a shrinking wait counts as an earlier repaint
and wakes the event loop each time.

`take_motion_held` tells Clickling's event loop (`crates/app/src/main.rs`)
that motion was held since it last asked. After a turn of the loop that only
read such motion, it pauses up to 1 ms before waiting again, so a fast mouse's
events are read in batches instead of one wakeup each.

## Dropping the copy

Drop this copy (and the `[patch.crates-io]` entry in the workspace
`Cargo.toml`) once egui-winit honors `has_shadow` on Windows upstream and
egui offers a native frame-rate limit (eframe's `max_fps` is web-only in
0.38).
