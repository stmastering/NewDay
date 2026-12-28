# NewDay — session handoff

Updated: 2026-12-28
Purpose: this file is the handoff point for a new ChatGPT development session. Re-read the repository and refresh live GitHub/CI state before making changes; this note is a snapshot, not a substitute for verification.

## Product direction — do not change priorities

Follow the project brief supplied by the user ("ГЛАВНЫЙ ПРОМТ ПРОЕКТА NEWDAY", attached 2026-12-27).

NewDay is intended to become a professional, local-first Windows desktop photo editor, not a web demo. The order of priorities is:
1. RAW image quality and sensor correctness, especially Nikon D850 NEF.
2. Predictable color management and a documented, reproducible color pipeline.
3. Image engine architecture, non-destructive graph, ROI, cache, scheduler and measured performance.
4. Effective GPU execution with a numerically validated CPU fallback.
5. Desktop workflow, editing tools, history, export and Windows installer.
6. Neural tools and advanced retouching after the imaging foundation is reliable.

Reuse mature upstream algorithms and libraries (darktable, RawTherapee, ART, vkdt, PhotoFlow, RapidRAW) where technically and legally appropriate. Do not rewrite working algorithms without a clear reason. Check exact source/file licenses and notices before importing code. Do not silently change the product priorities. Do not merge a PR without the user's explicit permission.

## Repository workflow snapshot

- Repository: https://github.com/stmastering/NewDay
- Current working branch: `work/graph-tiles-correctness-v2`
- Open draft PR: https://github.com/stmastering/NewDay/pull/7
- PR title: "Harden graph tile execution and verify ROI halo correctness"
- Base: `main` at `b210521b3339780319b44e1d077ed113e745ffb1`
- Head at last verification: `a485484d8481f06df2a53238b4a431caf4a8891b`
- PR is open, draft, and reported mergeable; do not merge without approval.
- Push run #335 (`52192769424`) and PR run #336 (`52192774657`) completed with failure in `Tests`; the failure was the RCD FFI crate inheriting workspace `unsafe_code = forbid`. Clippy and GPU checks were skipped. Refresh status after the manifest fix below.

## Implemented foundation (verify current source before extending)

- Rust workspace and `newday-core` / `newday-rcd` crates.
- Explicit linear/encoded sRGB contracts and scene-linear float image buffers.
- RAW sensor metadata contracts, CFA and black/white-level handling; optional Rawler 0.8.0 decoder adapter.
- Nikon D850 NEF validation harness; eight public sample variants have been exercised in Windows CI. Rawler reports a 16-bit output container for tested variants; do not mistake that for the original sensor bit depth.
- Bilinear Bayer demosaic for standard Bayer phases and MHC 5x5 Bayer demosaic for four standard phases.
- Optional vendored RCD demosaic, isolated in its crate and dispatched only for supported RGGB input, with safe fallback.
- Optional Little CMS ICC adapter and graph-facing transform node.
- Optional raster decoding for JPEG/PNG/TIFF/WebP with pixel precision and metadata preservation.
- Deterministic processing DAG, invalidation/cache identity, ROI propagation, tile planning and halo handling.
- Bounded CPU tile cache and priority-aware CPU worker scheduler with cancellation.
- Graph-node CPU tile execution and low-level wgpu/GPU-resident RGBA32F building blocks. Do not claim that the complete graph is GPU-resident: graph-level dispatch of GPU-capable operations without host round trips remains incomplete.
- CI tests have previously reported 92 passed, 0 failed on a prior run; that does not establish the latest head is green.

## Recent CI fixes on this branch

- `93e0df182d0d5631abccf67310e7194cb6c51032`: Clippy range-bound test style fix in `crates/newday-core/src/demosaic.rs`.
- `50a828fd709249dfb1e27662a328ea384df304fc`: added `[lints] workspace = true` to `newday-rcd`; this was incorrect because it inherited core's workspace `unsafe_code = forbid` into the native FFI boundary.
- The current follow-up replaces workspace lint inheritance with explicit crate-local `[lints]`, `[lints.rust] unsafe_code = allow`, and `[lints.clippy] all = warn`. The core crate retains the workspace unsafe-code prohibition.
- Run #335/336 failed in Tests on the inherited unsafe-code lint; do not misreport them as RCD algorithm failures. Earlier run #330 passed Tests but failed Clippy on the range-bound style and the RCD crate manifest lint warning.
- Verify the current follow-up head and full CI. Do not rely on historical red runs as the target.

## Known incomplete areas / limitations

- Complete DCP interpretation (hue/sat maps, look tables, calibration), dual-illuminant interpolation and broader camera characterization.
- Float DNG and richer CFA sensor color labels.
- Edge-aware/AHD and X-Trans demosaic.
- Complete ICC policy/transforms beyond the current adapter, including transform caching and additional profile classes.
- Graph-wide GPU dispatch and persistent GPU-resident intermediates.
- Native Windows shell/framework selection, document persistence/history, preview/viewport workflow, editor UI, export queue and MSI packaging.
- Full production RAW develop pipeline and end-to-end rendered-image quality comparison are not complete.
- Performance targets must be measured, not asserted.

## Immediate next actions

1. Verify the explicit crate-local lint configuration in `crates/newday-rcd/Cargo.toml` and run the complete Windows CI, including Tests, Clippy, GPU check and GPU tests.
2. If CI passes, close out PR #7 as a validated draft; do not merge without the user's explicit permission.
3. After the tile correctness package is validated, resume the image-engine roadmap: inspect the current RAW/color pipeline and upstream mature modules for the next bounded integration package. Prefer quality-critical RAW/color work over UI cosmetics.
4. Update `docs/ROADMAP.md`, `docs/CHANGELOG.md`, and this handoff in the same logical delivery when implementation status materially changes.
5. Run relevant unit/integration tests and Windows CI; record what was actually tested and what remains unverified.

## Documentation map

- `docs/ARCHITECTURE.md`: module boundaries, architectural decisions and upstream reuse strategy.
- `docs/ARCHITECTURE_RESEARCH.md`: comparative research on upstream editors/engines.
- `docs/RAW_PIPELINE.md`: RAW stages and limitations.
- `docs/COLOR_MANAGEMENT.md`: color pipeline decisions.
- `docs/GPU_ENGINE.md`: GPU backend contracts and current boundary.
- `docs/PERFORMANCE.md`: scheduling, tiling and performance contracts.
- `docs/ROADMAP.md`: milestone checklist; keep it synchronized with implementation.
- `docs/CHANGELOG.md`: user-visible/logical implementation history.
- `docs/THIRD_PARTY.md`: dependency and license provenance.

## Working rules

- Less discussion, more verified implementation.
- Inspect current GitHub state before editing; do not rely on stale hashes or this snapshot alone.
- Preserve working code and existing architecture; avoid broad rewrites.
- Never represent a plan as implemented or a compile as proof of image quality.
- Record exact tests, CI run IDs, commit hashes, limitations and remaining work.
- Keep user communication in Russian; technical identifiers/API/library names remain in English.
