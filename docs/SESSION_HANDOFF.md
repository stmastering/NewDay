# NewDay — session handoff

Updated: 2026-12-28
Repository: https://github.com/stmastering/NewDay
Default branch: `main`
Latest verified merge: `96f2d654f3f0ffb48b344b43abd34e099ff12583` (PR #7, squash-merged).

## Product direction

NewDay is a professional, local-first Windows photo editor. The user's current explicit priority is **a stable image-engine core and effective GPU execution**, not camera-specific optimization. Work in this order:

1. Core correctness and stable contracts.
2. Graph-wide GPU execution and persistent GPU-resident intermediates.
3. CPU/GPU numerical parity and explicit fallback.
4. Memory/VRAM management, cancellation and device-loss recovery.
5. Measured performance.
6. RAW/color pipeline and desktop UI built on the stable engine.

Do not optimize for one camera at the expense of the general engine. Keep camera fixtures as correctness coverage, not as the primary roadmap.

## Working rules

- Less discussion; deliver small, verified engineering increments.
- Search GitHub for mature solutions before writing new infrastructure.
- Reuse libraries and algorithms when their technical fit, maintenance, MSRV, platform support and exact source/dependency licenses are acceptable.
- Noncommercial use does not waive copyright or license obligations. Record repository, exact commit/tag, file/module, SPDX license, attribution, modifications and transitive dependencies before importing code.
- Prefer narrow adapters. Do not pull GUI frameworks, global state or foreign threading assumptions into the core.
- Never claim an implementation, test, benchmark or CI result that has not actually happened.
- User explicitly authorized merging PRs without another confirmation; still require passing validation and inspect the merge result. Do not merge failing or unreviewed changes.
- Communicate in Russian; keep API and code identifiers in English.

## Current implementation

- Rust workspace: `newday-core` and isolated optional GPL-3.0-only `newday-rcd`.
- RAW metadata/decoder contracts, optional Rawler adapter, bilinear/MHC demosaic and optional RGGB RCD adapter.
- ICC Little CMS adapter and raster JPEG/PNG/TIFF/WebP decoding.
- Deterministic processing DAG, invalidation/cache identity, ROI propagation, tile planning and halo handling.
- Bounded CPU tile cache and priority-aware CPU scheduler with cancellation.
- Graph-node CPU tile executor with ROI correctness coverage.
- Optional wgpu 31.0.1 backend and low-level GPU-resident RGBA32F tile with in-place exposure dispatch and explicit readback.

## GPU boundary — critical

The graph tile executor is still CPU-backed. The current GPU-resident tile is a low-level primitive, not a graph scheduler. Graph-wide GPU dispatch, shared resident intermediates, GPU cache integration, VRAM budget/eviction and device-loss recovery are not implemented. See `docs/GPU_ENGINE.md` for the verified state and delivery sequence.

## Latest PR #7

- URL: https://github.com/stmastering/NewDay/pull/7
- Status: closed and merged.
- Merge commit: `96f2d654f3f0ffb48b344b43abd34e099ff12583`.
- Both push and PR Windows CI runs passed format, tests, Clippy, GPU feature check and GPU tests before merge.
- PR body contains stale historical CI text; do not treat it as current project status.

## Current work

Branch: `work/gpu-graph-residency-v1`

The immediate task is to establish a correct graph-wide GPU dispatch contract. Research references:
- vkdt: GPU DAG scheduling, topological compilation and memory planning; mixed BSD-2-Clause/GPL-3.0 repository, so audit file-level licenses.
- darktable Pixelpipe: mature ROI/tiling and CPU/OpenCL fallback patterns; review exact source licenses before reuse.
- ZenFG: MIT wgpu frame-graph compiler and transient resource planner; evaluate compatibility before adoption (NewDay currently pins wgpu 31.0.1; the package metadata reviewed references wgpu 30.0.1).

No external frame-graph crate has been adopted yet. The photo graph's color, ROI, CPU-reference and cache semantics remain NewDay-owned.

## Documentation map

- `docs/ARCHITECTURE.md`: module boundaries and upstream reuse strategy.
- `docs/GPU_ENGINE.md`: GPU execution architecture, resource lifecycle and validation gates.
- `docs/RAW_PIPELINE.md`: RAW stages and limitations.
- `docs/COLOR_MANAGEMENT.md`: color pipeline decisions.
- `docs/PERFORMANCE.md`: scheduling, tiling and measurement.
- `docs/ROADMAP.md`: milestone checklist.
- `docs/CHANGELOG.md`: logical delivery history.
- `docs/THIRD_PARTY.md`: dependency and license provenance.

Always refresh live branch, PR and CI state before continuing. Update roadmap, changelog and this handoff when a logical milestone changes.
