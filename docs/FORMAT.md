# Character format notes

Clickling uses BUG Clicker's character formats unchanged:

- **`.cvclk`** (a bundle of one or more characters): magic `BCVCLK2\n`, a
  big-endian u32 header length, the header JSON, a 16-byte salt, then
  `nonce(12) | tag(16) | ciphertext`. The cipher is AES-256-GCM, with the header
  bytes as associated data and the key from HKDF-SHA256 (info `cvclk-v2`). The
  plaintext is gzip-compressed JSON.
- **`.cvpart`** (a rig part): the same layout with magic `BCVPART1` and HKDF
  info `cvpart-v1`.
- On disk, each character is a folder with `character.json` and its pictures.
  Protected pictures are stored sealed as `.bcp`.

`crates/core` implements all of this. `crates/core/tests` checks byte-level
round trips against files made by BUG Clicker.

## Clickling extension: pose frames

Pose frames are pictures shown between a pose picture and the plain one, each
for a set time. They are stored as one optional key, keyed by the pose picture
being entered:

```json
"clkTweens": {
  "body2": { "in":  [["tw_body2_in1.png", 70]],
             "out": [["tw_body2_out1.png", 70]] },
  "head3": { "in":  [["tw_head3_in1.png", 30]], "out": "reverse" }
}
```

- **Poses:** `head2` (pressed), `head3` (blink), `head4` (petted), `head5`
  (lifted head) and `body2` (lifted body).
- **`in`:** frames played when the pose starts, as `[file, ms]` pairs. Up to 24
  frames; times are 10–2000 ms.
- **`out`:** frames played when the pose ends, in the same form, or
  `"reverse"` to play the `in` frames backward.
- **Files:** `tw_<pose>_<in|out><n>.png|gif|webp|bcp` in the character folder,
  drawn on the same canvas as the pose pictures. `.bcp` means sealed. Only the
  first frame of an animated file is shown.
- **Playback:** going into a pose plays its `in` frames; leaving it plays its
  `out` frames. If the state turns back while frames play and the frames are
  the same ones backward, they run backward from the frame showing. A blink
  lasts its `in` frames plus the usual 110 ms. Body frames move from the
  Body's place to Body · lifted's (`dragBodyS`, `dragBodyY`) as they play.
  With "Reduce motion" on, poses switch instantly.

The pose pictures themselves are unchanged, so BUG Clicker, which ignores the
key, switches poses instantly as before. In a `.cvclk` bundle, each character
entry that has pose frames also carries `clkTweens` and `clkTweenImages`. The
latter maps each frame's file name to a `data:` URL; files get local names on
import. A character with no pose frames produces exactly the same bundle as
before.

## Clickling extension: transitions

These are listed as "Animated clips" at the bottom of the Pictures tab.

Transitions are stored as two optional keys. BUG Clicker ignores both, because
it rebuilds `character.json` from a fixed list of keys on import. A character
with no transitions produces exactly the same bundle as before.

In `character.json`:

```json
"clkTransitions": {
  "pickup": { "file": "tr_pickup.png", "target": "whole", "speed": 100, "hold": true }
}
```

- **Event keys:** `appear`, `pickup`, `drop`, `click`, `patStart`, `patEnd`,
  `sleep`, `wake`.
- **`file`:** `tr_<event>.png|gif|webp|bcp` in the character folder. It must be
  an animated PNG, GIF or WebP (still pictures also work). `.bcp` means sealed,
  for protected characters.
- **`target`:** `whole` replaces the whole character (body, head, layers and
  parts) while it plays. `head` or `body` replaces only that picture.
- **`speed`:** playback speed in percent, 25–400.
- **`hold`:** keep the last frame while the triggering state lasts: held (for
  `pickup`), petted (for `patStart`) or asleep (for `sleep`). Ignored for other
  events.

Draw transition frames on the same canvas as the character's other pictures,
so they line up.

In a `.cvclk` bundle, each character entry that has transitions also carries
`clkTransitions` and `clkTransitionImages`. The latter maps each event to a
`data:` URL holding the file's bytes, encrypted along with everything else in
the bundle.
