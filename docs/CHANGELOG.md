# Changelog

## Unreleased — 2026-12-28

- Merged PR #7: hardened graph tile execution, checked ROI cropping, caller-owned cancellation, GPU allocation validation and neighborhood tile-vs-full-frame regression coverage.
- Confirmed Windows CI passes formatting, workspace tests, Clippy, GPU feature check and GPU feature tests.
- Clarified the GPU boundary: the graph tile executor is CPU-backed; GPU-resident RGBA32F tiles remain low-level primitives until graph-wide GPU dispatch is implemented.
- Started the graph-wide GPU residency design and upstream frame-graph evaluation (vkdt, darktable Pixelpipe and ZenFG).

## Unreleased — 2026-12-27

- Bootstrapped the Rust workspace and Windows CI workflow.
- Added explicit linear-sRGB / encoded-sRGB types and unclipped scene-linear RGB buffers.
- Added RAW sensor metadata validation, spatial/component black and white level maps, repeating CFA patterns, and unclipped sensor normalization.
- Integrated optional rawler 0.8.0 integer-sample decoding behind the LGPL-2.1 `rawler-decoder` feature; float DNG remains unsupported.
- Added CFA-aware expansion of Rawler's RGBE plane black/white levels into repeating mosaic level maps.
- Added conservative bilinear CPU demosaicing for the four standard Bayer phase arrangements.
- Added deterministic processing-graph ordering, descendant invalidation, 256-bit cache fingerprints and backward ROI propagation.
- Added a byte-budgeted LRU tile cache and a priority-aware CPU scheduler with cooperative cancellation.
- Documented architecture, third-party licensing, RAW pipeline, color management, performance and GPU direction.
