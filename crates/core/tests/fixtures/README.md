# Compatibility fixtures

These files were recorded by running BUG Clicker 2.0.0's own JavaScript
modules (`characters.js`, `importer.js`) on synthetic inputs. They contain no
artwork from BUG Clicker. The images are generated colored circles.

- `normalize-raw.jsonl` and `normalize-expected.jsonl` hold random character
  records and the original `normalize()` output for each, as compact JSON.
- `rich.cvclk` is a synthetic character that exercises every importer path:
  head-top parts, rig parts, line sounds, extra click sounds, a font, bubble
  and pet images, an edit lock, and layers. It is unlocked, and its creator
  password is `pw1234`.
- `rich-owned.character.json` and `rich-protected.character.json` are what
  the original writes when importing `rich.cvclk` with and without the
  password. Random sound-file ids are replaced with `RAND`.
