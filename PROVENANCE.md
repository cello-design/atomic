# Atomic source

Atomic began with the `style-canvas` subtree of Flatbed at `4203177619b399c8215a38bc04e9b91ed582dbc0`. It builds here without the original checkout.

The vendored Rune snapshot includes local changes for the native canvas, including half-float data textures for the 16 × 1 palette shared with the GPU exporter. The Rune license and third-party notices are in [deps/rune/LICENSE](deps/rune/LICENSE) and [deps/rune/THIRD_PARTY_NOTICES.md](deps/rune/THIRD_PARTY_NOTICES.md).

The gradient, pattern and optical families are written in WGSL for Atomic. Their names, recipes and coordinate setup follow Paper Shaders, credited in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md). The Atomic identity artwork and application icons live in `assets/brand/`.

The three sample pictures in `assets/references/` (`hood.webp`, `limb.webp` and `paper.webp`) are AI-generated for Atomic, made with ChatGPT in December 2026. They are not photographs.
