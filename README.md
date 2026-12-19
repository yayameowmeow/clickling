# Disclosure

All code in this project was done through Claude Opus 5.5 and ChatGPT Astra 6.3 .
I am not a coder, but I can draw. Ive included a base character for the project.

Below, the README was written 99% by the agents.

Also I hate webapps lol :3. Have fun :3.

# Clickling

Clickling puts little characters on your desktop. They react when you click,
pat or pick them up. They talk in speech bubbles, wiggle along to music and
typing, and remind you to take breaks. It is free software (GPL-3.0-or-later),
written in Rust, and runs on Linux, Windows and macOS. (macOS support untested)

Clickling opens and saves the character files of **BUG Clicker**
(`.cvclk` characters and `.cvpart` parts) byte for byte. That includes protected
and locked characters, and it honors their locks. A character made in either app
works in the other. Clickling is an independent project, not affiliated with
BUG Clicker's authors, and ships none of its art.

## Features

- **Characters on the desktop.** Pictures for the head (normal, pressed, blink,
  talk, lifted) and body. Breathing, squash on click, head tilt toward the
  pointer, blinking, a shiver when idle, and drop shadows and outlines. Animated
  GIF/PNG/WebP pictures play.
- **Interaction.** Click to make it talk. Rub over the head to pat it (hearts,
  notes and sparkles). Drag to pick it up; it swings with momentum. Right-click
  opens the round menu.
- **Cursor-following eyes.** Choose **Sproutling (eyes)** on the **Desktop**
  tab to try it. In **Character studio → Eyes**, place the sclera and pupil,
  adjust travel and convergence, and choose when the eyes return to rest.
  Under **Pupil**, enable **Separate tracking center** to place the resting
  pupil and the center of its movement independently. Select **Rest** or
  **Tracking center** and drag in the preview to position it.
- **Rig parts.** Springy hair strands, tails and ears with physics, plus extra
  layers and small "dolls" that sit on the character.
- **Speech bubbles.** Normal, shout, thought and memory styles, plus your own
  styles, with pop/shake/fade/blur entrances, a typewriter reveal and voice
  blips. Each line can have its own style and voice clip.
- **Reactions.** Bobs along to music playing on the computer and to your typing.
- **Reminders.** Alarms, pill times, water breaks and a to-do list, said by a
  character in its bubble. Characters doze off while you're away.
- **Take turns.** Show 1–4 characters at once and swap them at every start,
  hourly, every 6 hours or daily, with characters that always appear together.
- **Pictures and GIFs.** Save a picture of a character or of all of them, or
  record a GIF from the menu. Choose **Desktop → Pictures and GIFs → GIF
  background → Transparent** for transparent recordings. The screen colors
  in the character's Capture menu affect only the live desktop window.
- **Character studio.** Edit pictures, parts, motion, pats, sounds, bubble
  styles, lines, pose frames and credits. Changes show on the desktop right
  away. Every setting a character file holds has a control: head-top dolls,
  pat particle kinds, colors and edges, per-part pickup behavior, music and
  typing moves, layer stacking, bubble corner and skin pictures, named bubble
  styles, extra click sounds and the author credits. Controls keep to the
  ranges the original editor accepts, so edited characters open there too.
- **Krita and OpenRaster files.** Load a `.kra` (Krita) or `.ora` (OpenRaster:
  Krita, GIMP, MyPaint…) file anywhere a picture goes. "Import layers…" turns
  the layers of one file into several pictures at once. Layers named like the
  pictures (head, blink, body…) are matched automatically, and every picture
  keeps the file's canvas so they line up. Krita animations become animated
  pictures, pose frames or animated clips, with Krita's frame timing. Groups, opacity,
  transparency masks and the common blend modes are kept. Big canvases are
  scaled to 1600 px on the longest side. Vector, filter and fill layers are
  skipped; convert them to paint layers in Krita first.
- **Pose frames** (Clickling only). In-between pictures for changing pose:
  pressed, blink, petted and lifted heads and the lifted body. Under a pose
  picture, Frames… sets the pictures shown going into the pose (picked up, eyes
  closing…) and coming back out (put down, eyes opening…), each with its own
  time in milliseconds. Coming back can have its own frames or play the
  going-in frames backward, and turning back partway runs them backward from
  the frame showing. The original editor ignores them and switches poses
  instantly, as before. See [docs/FORMAT.md](docs/FORMAT.md).
- **Animated clips** (Clickling only, at the bottom of Pictures). Whole
  animations for picking up, putting down, clicking, pats starting and ending,
  falling asleep, waking up and first appearing. Load an animated PNG/GIF/WebP,
  or pick a set of PNG frames and Clickling joins them. They can replace the
  whole character or only the head or body, play at 25–400% speed, and hold
  their last frame while the character is held, petted or asleep.
- **Share.** Export characters as `.cvclk`, optionally protected (sealed pictures)
  and locked (no re-export or no editing). Import characters and parts. Bring
  over characters from an existing BUG Clicker install.
- Ghost mode (clicks go through to whatever is underneath), click-through on
  transparent pixels, always on top, multiple monitors, a frame-rate limit
  (60 fps by default, or each monitor's refresh rate, or your own) and
  lower-power "lite" mode.

The default character, **Sproutling**, drawn by yayameowmeow, is an ordinary
character folder in `crates/app/assets/sproutling/`, built into the program and
added when the library is empty. Its art is licensed under CC BY-SA 4.0 (see
`crates/app/assets/sproutling/LICENSE.md`). The Krita file it was drawn in is in
`art/sproutling/` for anyone who wants to edit it; it isn't built into the
program.
Its head, leaf and shadows stay animated through pickup and landing.

**Sproutling (eyes)** is added once to both new and existing libraries.
The original Sproutling keeps its painted eyes and stays the default for new
installs. Updating leaves your characters and desktop selection alone. The
two versions can be edited or deleted independently. To bring back a deleted
eyes version, choose a character without moving eyes and select **Restore
Sproutling (eyes)** in **Character studio → Eyes**.

## Install / build

Ready-made downloads for Linux, Windows and macOS are on the
[Releases](https://github.com/yayameowmeow/clickling/releases) page.

To build it yourself, you need a Rust toolchain (1.88 or newer, from <https://rustup.rs>).

```sh
cargo build --release
./target/release/clickling
```

Linux build dependencies (Debian/Ubuntu names):

```sh
sudo apt install build-essential pkg-config libasound2-dev libx11-dev libxcursor-dev \
     libxrandr-dev libxi-dev libxkbcommon-dev libgl1-mesa-dev
```

On Arch: `alsa-lib libx11 libxcursor libxrandr libxi libxkbcommon mesa`.

Optional at runtime on Linux:
- `parec` (from `pulseaudio-utils` or `pipewire-pulse`) for the music reaction
- an xdg-desktop-portal, or `zenity`, for file dialogs

Windows and macOS need nothing besides Rust. On Windows the music reaction
listens to what the speakers play. On macOS it listens to the default input
device; choose a loopback device such as BlackHole to react to music.

## Usage

```
clickling [--settings] [--data-dir DIR] [CHARACTER.cvclk]
```

- `--settings` opens the settings window at start.
- `--data-dir DIR` keeps characters and settings in DIR instead of the default.
- Passing a `.cvclk` file opens it on the Share page so you can add it. Register
  Clickling as the handler for `.cvclk` files to open them by double-clicking.

Default data folders:

| OS | Folder |
|---|---|
| Linux | `~/.config/Clickling` (or `$XDG_CONFIG_HOME/Clickling`) |
| Windows | `%APPDATA%\Clickling` |
| macOS | `~/Library/Application Support/Clickling` |

Pictures and GIFs go to `~/Pictures/Clickling` unless you choose another folder.

Logging: `RUST_LOG=clickling=debug clickling`.

## Linux: X11 and Wayland

Desktop characters need to place their windows anywhere, stay on top and let
clicks pass through transparent pixels. Wayland doesn't let regular apps do
those things. So when an X server is available (`DISPLAY` set, including
XWayland under GNOME/KDE/Sway), Clickling runs as an X11 app, and the click-
through shape comes from the XShape extension. Set `CLICKLING_WAYLAND=1` to force
native Wayland. Characters still show and react there, but the compositor
decides where windows go and click-through is limited.

**Cursor-following eyes.** Xorg works out of the box. On Wayland, global
cursor tracking requires KDE Plasma 6 and manual installation of the optional
[Clickling Eyes KWin script](packaging/linux/clickling-eyes/README.md).
The Linux app does not install or enable it. Without the script, eyes stay
at rest on Wayland.

**Typing reactions on Wayland.** Through XWayland, Clickling only hears keys
typed into other X11 apps. On KDE Plasma you can widen that: System Settings →
Legacy X11 App Support → under "Listening for keystrokes" choose "Always
allowed" (this lets every X11 app see what you type). Other Wayland desktops
have no such switch; an X11 session lifts the limit. Clickling shows this note
on its Music · Typing page when it applies. Music reactions are not affected.

## Compatibility notes

- `.cvclk`/`.cvpart` files are read and written in the same format as BUG
  Clicker: AES-256-GCM with the header as associated data, HKDF-SHA256 keys,
  gzip JSON, scrypt owner check. Exports from Clickling import into BUG Clicker
  and the other way around.
- Exported characters with moving eyes show their resting expression in BUG
  Clicker. Keep a copy of the Clickling export to preserve editable eyes
  if you re-export from BUG Clicker.
- Protected pictures stay sealed (`.bcp`) on disk with a per-machine key in
  `keys/protect-local.bin`, as in BUG Clicker's file-key mode.
- **Not supported:** BUG Clicker installs that keep their protection key in the
  OS keyring (`keys/protect.bin`). Clickling can't open characters sealed that
  way when bringing over an install. Re-export them from BUG Clicker as `.cvclk`
  and import the file instead.
- Locks are honored: locked characters can't be re-exported and edit-locked
  characters can't be edited.
- Clickling has no auto-updater.

## Project layout

- `crates/core`: the character format, character model (`normalize`), store,
  protection, transitions and pose frames. No GUI dependencies.
- `crates/app`: the desktop app (eframe/egui with a small custom GL renderer).

Run the tests with `cargo test --workspace`.

## License

Copyright © 2026 Clickling contributors.

This program is free software: you can redistribute it and/or modify it under
the terms of the GNU General Public License as published by the Free Software
Foundation, either version 3 of the License, or (at your option) any later
version. See [LICENSE](LICENSE).

Sproutling's art (its pictures in `crates/app/assets/sproutling/`,
`art/sproutling/sproutling.kra` and the program icon in `packaging/icon/` and
`crates/app/assets/icon-256.png`) is by yayameowmeow and licensed under the
Creative Commons Attribution-ShareAlike 4.0 International license
(<https://creativecommons.org/licenses/by-sa/4.0/>).
