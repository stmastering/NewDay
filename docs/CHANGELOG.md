# Changelog

## Unreleased — 2026-12-28 (PR #8 merged)

- Added typed GPU operation registry and fingerprint-validated per-node parameter snapshots.
- Added CPU-side GPU graph planning for topological passes, upload/readback boundaries, disabled-node aliases, ROI propagation and logical resource lifetimes.
- Added out-of-place GPU dispatch into distinct resident RGBA32F outputs and sequential low-level GPU pass tests.
- Added tests for fan-out input preservation, dispatch failure cleanup and synchronization before releasing in-flight resources.
- Fixed RCD native Bayer interior-loop precedence; Windows PR CI #509 and push CI #508 both passed formatting, workspace tests, Clippy, GPU feature check and GPU feature tests.

## In progress — strict unary GPU chain executor

- Implemented `GpuLinearChainExecutor` on `work/gpu-chain-executor-v1`: source upload once, distinct resident output per unary operation and terminal-only readback.
- Added mock-backend tests for transfer counts, preflight without backend activity and cleanup on dispatch failure.
- Full CI for this branch is pending; this work is not yet merged into `main`.

## Unreleased — 2026-12-28 (PR #7 merged)

- Hardened graph tile execution, checked ROI cropping, caller-owned cancellation, GPU allocation validation and neighborhood tile-vs-full-frame regression coverage.
- Windows CI passed formatting, workspace tests, Clippy, GPU feature check and GPU feature tests.
- Clarified that the graph tile executor remains CPU-backed while the GPU-resident RGBA32F tile is a low-level primitive.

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
