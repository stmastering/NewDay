# Changelog

## Unreleased

- Added `color_pipeline` with explicit scene/display reference and transfer-function stages, unclamped sRGB conversion, and separate-buffer ICC transform delegation.
- Clarified implemented ICC adapter boundaries and remaining profile parsing, working-space policy, transform caching, raster IO and monitor/output integration.

## Unreleased — 2026-12-27

- Bootstrapped the Rust workspace and Windows CI workflow.
- Added explicit linear-sRGB / encoded-sRGB types and unclipped scene-linear RGB buffers.
- Added RAW sensor metadata validation, spatial/component black and white level maps, repeating CFA patterns, and unclipped sensor normalization.
- Integrated optional rawler 0.8.0 integer-sample decoding behind the LGPL-2.1 `rawler-decoder` feature; float DNG remains unsupported.
- Added CFA-aware expansion of Rawler's RGBE plane black/white levels into repeating mosaic level maps.
- Added conservative bilinear CPU demosaicing for the four standard Bayer phase arrangements. This is a reference baseline, not an edge-aware quality demosaicer; X-Trans is not supported.
- Added deterministic processing-graph ordering, descendant invalidation, 256-bit cache fingerprints and backward ROI propagation.
- Added a byte-budgeted LRU tile cache with bounded recency metadata and immutable shared payload handles.
- Added an opt-in Nikon D850 CC0 fixture download/manifest/integration-test harness. Real NEF fixture validation has not yet been executed.
- Documented architecture, third-party licensing, RAW pipeline, color management, performance and GPU direction.

Not yet implemented: verified real-camera fixture results; float DNG; complete DNG/DCP profile preservation; camera characterization and color transforms; edge-aware/X-Trans demosaicing; priority-aware tile scheduling; GPU execution; raster import/export; desktop UI; MSI installer.
