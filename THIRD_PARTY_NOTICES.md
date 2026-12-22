# Third-Party Notices

Atomic is released under the MIT License (see [LICENSE](LICENSE)). It incorporates or adapts the following permissively licensed third-party works:

---

## GLSL Studies (`gokayfem/glsl-studies`)

- **Source:** https://github.com/gokayfem/glsl-studies
- **License:** MIT License
- **Copyright:** Copyright (c) 2026 Gökay Aydoğan
- **Use in Atomic:**
  - 14 curated Tier 1 procedural tactile surface fills in `src/studies_shaders.wgsl` adapted to Atomic's WGSL contract and `style.json` palette tokens (Letterpress, Offset Rosette, Silk Brocade, Soap Film, Knit Weave, Linen Slub, Celadon Crackle, Kintsugi Seam, Radial Turned Metal, Zinc Spangle, Fresnel Grooves, Diffraction Grating, Scuff Patina, Verdigris).
  - Compact searchable catalog metadata in `assets/glsl-studies-index.json` for on-demand Tier 2 study browsing and MIT-attributed import.

```text
MIT License

Copyright (c) 2026 Gökay Aydoğan

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

---

## Paper Shaders (`paper-design/shaders`)

- **Source:** https://github.com/paper-design/shaders
- **License:** Apache License 2.0, full text in [licenses/Apache-2.0.txt](licenses/Apache-2.0.txt)
- **Notice:** Powered by Paper Shaders: https://shaders.paper.design
- **Changes:** Rewritten in WGSL for Atomic's canvas, palette tokens and coordinates.
- **Use in Atomic:** Shader family recipes and 4-UV coordinate prelude in `src/coordinates.wgsl`, `src/gradient.wgsl`, `src/pattern.wgsl`, and `src/optics.wgsl`.

---

## Rune UI Framework (`anomalyco/rune`)

- **Source:** https://github.com/anomalyco/rune
- **License:** MIT License
- **Use in Atomic:** Vendored native GPU UI runtime under `deps/rune`.

---

## Canvas fonts

- **Source:** https://github.com/google/fonts
- **License:** SIL Open Font License 1.1. Each family's copy sits beside its files in `assets/fonts/`.
- **Use in Atomic:** The ten bundled canvas families listed in [assets/fonts/PROVENANCE.md](assets/fonts/PROVENANCE.md).

---

## Rust libraries

`python3 tools/licenses.py LICENSES.txt` writes one file with this notice, the font licenses and the license of every Rust library in the macOS and Windows builds. Both downloads include it.
