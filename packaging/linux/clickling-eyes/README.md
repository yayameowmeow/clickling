# Clickling Eyes for KDE Plasma 6

On Wayland, install this optional KWin script to let Clickling follow the
pointer over the desktop, native Wayland windows and XWayland windows.
Use Clickling's default XWayland window mode. Xorg needs no script.

## Install

From the root of the Clickling repository, run

```sh
kpackagetool6 --type KWin/Script --install "$PWD/packaging/linux/clickling-eyes"
```

Alternatively, open **System Settings → KWin Scripts → Install from File**
and select `Clickling-Eyes.kwinscript`. To create that file from this checkout,
run

```sh
(cd packaging/linux/clickling-eyes && zip -r ../../../Clickling-Eyes.kwinscript metadata.json contents)
```

In **System Settings → KWin Scripts**, enable **Clickling Eyes** and click
**Apply**. Choose a character with **Follow the cursor** enabled in
**Character studio → Eyes**. Move the pointer near its face. Discovery can
take up to a second of movement. **Reduce motion** keeps eyes at rest.

## What it shares

KWin sends pointer coordinates and the desktop width to the owner of
`org.clickling.Eyes` on the local session bus. Only enable scripts you trust.
The script sends no clicks, key presses or window titles. It makes no network
requests and saves no cursor history.

The script groups movement into roughly 16 ms intervals. When Clickling
is closed, it checks for a listener at most once per second of movement.
There is no repeating timer. Clickling only requests the bus name when a
desktop character needs tracking. Only one running copy can receive updates.

## Disable or remove

Uncheck **Clickling Eyes** in **KWin Scripts** and click **Apply**.
To remove the installed package, run

```sh
kpackagetool6 --type KWin/Script --remove clickling-eyes
```
