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

## Clickling extension for cursor-following eyes

The bundled **Sproutling (eyes)** uses `"clkBase": "sproutling"` in its
local `character.json`. Its folder holds the replacement heads, sclera
and pupil. For the unchanged pictures, Clickling looks for local edits
first, then uses the built-in originals. The original Sproutling folder
can be edited or removed independently. Share the character via `.cvclk`
to include all of its pictures. The bundle omits `clkBase`.

`clkEyes` in `character.json` is optional. This example uses one cropped
sclera image with both eye openings and one pupil image reused twice.

```json
{
  "clkEyes": {
    "follow": true,
    "radius": 400,
    "fullTravel": 250,
    "convergence": 70,
    "followMs": 80,
    "delayMs": 300,
    "returnMs": 400,
    "idleMs": 2000,
    "eyes": [
      {
        "mask": { "file": "eye_mask.png", "x": 300, "y": 240, "w": 120, "h": 64 },
        "pupil": { "file": "eye_pupil.png", "x": 268, "y": 233, "w": 22, "h": 41, "angle": 0 },
        "trackingCenter": [262, 240],
        "travel": [14, 17],
        "poses": [true, false, false, true, true]
      },
      {
        "mask": { "file": "eye_mask.png", "x": 300, "y": 240, "w": 120, "h": 64 },
        "pupil": { "file": "eye_pupil.png", "x": 332, "y": 233, "w": 22, "h": 41, "angle": 0, "flip": true },
        "trackingCenter": [338, 240],
        "travel": [14, 17],
        "poses": [true, false, false, true, true]
      }
    ]
  }
}
```

- Use a head without painted eyes for enabled poses. The five flags match
  `head1` through `head5` in order (normal, pressed, blink, petted, lifted).
  Only the normal pose is enabled by default. Replacement clips and pose
  frames use their own artwork.
- Each sprite has a center (`x`, `y`), width and height (`w`, `h`), clockwise
  rotation in degrees (`angle`) and horizontal reflection (`flip`). The head
  canvas is 600 × 600 units at any resolution. Omitting placement fills the
  canvas. Use static PNGs named `eye_*.png` or protected `eye_*.bcp` files.
- The mask's alpha clips the pupil. Set `invisibleMask` on the eye to hide
  the mask artwork while keeping the clipping. Omit the mask for an
  unclipped pupil. An optional `overlay` sprite stays fixed above the pupils.
  Identical masks and overlays are drawn once. Up to 64 eyes are supported.
- The pupil sprite's `x` and `y` define its resting position. Each eye can
  set `trackingCenter` to an absolute `[x, y]` on the same 600 × 600 canvas.
  When omitted, the resting position doubles as the tracking center.
- `travel` sets the horizontal and vertical radii around the tracking center
  in artwork units. `radius` measures the range in desktop pixels from the
  mean of the tracking centers (0 means unlimited). `fullTravel` sets the
  distance in pixels from each eye's tracking center at which it reaches
  its limit.
- `convergence` sets the percentage of travel toward the face center when
  the cursor is between the pupils (0–100, default 50). The eyes stay
  turned inward as the cursor moves down the middle of the face. The
  effect fades toward either pupil and beyond the face.
- The timing values are milliseconds. `followMs` and `returnMs` control
  smoothing. `delayMs` pauses before returning. `idleMs` sets the optional
  inactivity timeout (0 keeps following a stationary pointer). After that
  timeout, tracking resumes when the pointer moves at least 32 desktop
  pixels from where it stopped and is within tracking range. Setting
  `follow` to false preserves the resting artwork.

In a `.cvclk`, the ordinary head images include the resting eyes so BUG
Clicker can display them. Each character's `clkEyeImages` maps sprite
filenames and enabled head slots to data URLs for the original artwork.
Clickling restores the editable layers only after validating the extension.
If a required picture is missing or unreadable, the static heads remain.
Characters without eye layers omit both extension keys.
