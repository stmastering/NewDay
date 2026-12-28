# NewDay — session handoff

Updated: 2026-12-28
Repository: https://github.com/stmastering/NewDay
Default branch: `main`
Latest merge: `2cfbc8a208e0eecbcfd727101ec6bfcf3f8ef0dc` (PR #8).

## Product direction

NewDay is a professional, local-first Windows photo editor. Preserve the user's 24-section product plan and its priorities while maintaining a stable, testable image-engine core. Product priorities remain image I/O, RAW and color correctness; reliable render engine; RAW develop; Windows desktop application; professional editing/retouching tools; neural features; batch/export; and measured optimization/release packaging.

GPU is an implementation tool, not a goal in itself. Image quality, color accuracy, reliability and predictable rendering take priority over the number of GPU modules. Keep Nikon D850 NEF and other real-camera fixtures as general correctness coverage; do not special-case one camera at the expense of the engine.

Work in bounded, verified steps:
1. Core correctness and stable contracts.
2. Strict GPU graph execution and persistent GPU-resident intermediates.
3. CPU/GPU numerical parity and explicit fallback.
4. VRAM lifetime/budget, cancellation and device-loss recovery.
5. Measured end-to-end performance.
6. RAW/DCP, camera profiles and color-management completion.
7. Non-destructive document/history and Windows desktop UX.

## Working rules

- Communicate in Russian; keep APIs and code identifiers in English.
- Deliver small, verified engineering increments; avoid speculative large changes.
- Search for mature upstream solutions before implementing infrastructure. Audit exact module/file licenses and dependency compatibility before reuse.
- Never claim an implementation, test, benchmark or CI result that has not happened.
- Merge only after the complete applicable CI passes and the final diff, reviews and branch state have been checked. The user authorized merging correctly validated PRs on 2026-12-28.
- Refresh the live PR head SHA, run statuses, reviews and branch state before every merge.

## Current implementation

- Rust workspace with `newday-core` and isolated optional GPL-3.0-only `newday-rcd`.
- RAW metadata/decoder contracts, optional Rawler adapter, bilinear and MHC Bayer demosaic, isolated RCD adapter.
- Explicit linear/encoded sRGB handling, optional Little CMS ICC adapter and raster decoding.
- Deterministic processing DAG, invalidation/cache identity, ROI propagation and halo-aware tile planning.
- Bounded CPU tile cache, priority-aware CPU scheduler with cancellation and CPU graph-tile execution.
- Optional wgpu 31.0.1 backend; backend-neutral buffer contracts and low-level RGBA32F resident buffers.
- CPU-side `GpuGraphPlan`, typed GPU operation registry and parameter fingerprint preflight.

## Critical GPU boundary

The general `GraphTileExecutor` remains CPU-backed. `GpuGraphPlan` is a CPU-side schedule compiler; it does not itself submit GPU work. The initial `GpuLinearChainExecutor` is intentionally narrower than a graph renderer: one source, unary operations, zero halos, supported RGBA32F kernels and validated per-node parameters. Do not market the general graph renderer as GPU accelerated.

## PR #7 — merged

- https://github.com/stmastering/NewDay/pull/7
- Merge commit: `96f2d654f3f0ffb48b344b43abd34e099ff12583`.
- Hardened ROI tile execution, checked cropping, caller-owned cancellation and halo correctness.
- Windows CI run #338 passed its complete validation job.

## PR #8 — merged

- https://github.com/stmastering/NewDay/pull/8
- Final head: `3fea4d5ac0a96045f122478074fffecb6b0defd3`.
- Merge commit: `2cfbc8a208e0eecbcfd727101ec6bfcf3f8ef0dc`.
- Added graph GPU planning, operation registry/parameter fingerprint validation, resident RGBA32F outputs and out-of-place low-level dispatch. This did not implement a general graph executor.
- Fixed five RCD CFA-parity expressions: apply the CFA parity mask before adding the 2/4-pixel interior offset. This corrected the earlier Windows `NonFiniteOutput` failures.
- Final PR run #509 and push run #508 both passed formatting, workspace tests, Clippy, GPU feature check and GPU feature tests.

## Current work — strict unary GPU chain

- Branch: `work/gpu-chain-executor-v1`
- Base: `main` at `2cfbc8a208e0eecbcfd727101ec6bfcf3f8ef0dc`.
- Code head before this documentation refresh: `6b63e28f681477728743bafe76d7f05b76fd67c2`.
- `GpuLinearChainExecutor` and mock-backend transfer/failure tests are implemented on the branch; full CI is still pending. Do not mark the roadmap item complete until the final branch head passes all checks.

### Narrow execution contract

1. Run registry/preflight validation before any GPU allocation, upload or dispatch.
2. Accept only one source, unary operations, zero input halos, compatible ROIs and registered RGBA32F operations with matching node parameter fingerprints.
3. Reject unsupported nodes, stale/missing parameters, multiple inputs, multiple sources and non-linear resource use before GPU work.
4. Upload the source tile once; allocate a distinct output per operation; keep intermediate tiles resident; perform no intermediate host readback; read back only the terminal output.
5. Preserve source/alpha/HDR data and release resources safely on allocation, dispatch or readback failure.

The mock-backend tests assert one upload, two dispatches, two intermediate allocations and exactly one terminal readback for a two-operation chain; unsupported preflight makes no backend calls; dispatch failure cleans up without readback. These tests are in the current branch and await CI confirmation.

### Remaining GPU work

1. Validate the strict unary chain on Windows CI and with the available wgpu fallback adapter.
2. Prove CPU/GPU numerical parity across representative finite HDR values and preserve alpha.
3. Add explicit allocation/readback failure tests and verify cleanup, cancellation behavior and adapter/device loss.
4. Only then generalize to mixed CPU/GPU passes, graph fan-out, cache pins, last-consumer release, global VRAM budget and eviction.

## Documentation map

- `docs/ARCHITECTURE.md`: module boundaries and upstream reuse strategy.
- `docs/GPU_ENGINE.md` and `docs/GPU_GRAPH_DESIGN.md`: GPU model and validation gates.
- `docs/RAW_PIPELINE.md`: RAW stages and limitations.
- `docs/COLOR_MANAGEMENT.md`: color pipeline decisions.
- `docs/ROADMAP.md`: milestone checklist.
- `docs/CHANGELOG.md`: logical delivery history.
- `docs/THIRD_PARTY.md`: dependency and license provenance.

Always refresh live branch, PR and CI state before merging.
