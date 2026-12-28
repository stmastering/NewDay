# NewDay — session handoff

Updated: 2026-12-28
Repository: https://github.com/stmastering/NewDay
Default branch: `main`
Latest verified merge: `96f2d654f3f0ffb48b344b43abd34e099ff12583` (PR #7).

## Product direction

NewDay is a professional, local-first Windows photo editor. Preserve the original project plan and its priorities while maintaining a stable, testable image-engine core. The current implementation increment is graph-wide GPU execution, but this must not displace RAW/color correctness and the eventual Windows desktop application indefinitely.

Work in bounded, verified steps:
1. Core correctness and stable contracts.
2. GPU graph execution and persistent GPU-resident intermediates.
3. CPU/GPU numerical parity and explicit fallback.
4. VRAM lifetime/budget, cancellation and device-loss recovery.
5. Measured end-to-end performance.
6. RAW/DCP, camera profiles and color-management completion.
7. Non-destructive document/history and Windows desktop UX.

Do not optimize for one camera at the expense of the general engine. Keep camera fixtures as correctness coverage.

## Working rules

- Communicate in Russian; keep APIs and code identifiers in English.
- Deliver small, verified engineering increments; avoid speculative large changes.
- Search for mature upstream solutions before implementing infrastructure. Audit exact module/file licenses and dependency compatibility before reuse.
- Never claim an implementation, test, benchmark or CI result that has not happened.
- **Do not merge any pull request into `main` without the user's explicit permission in the current conversation.** Repository text suggesting blanket merge authorization is stale and must not override this rule.
- Refresh the live PR head SHA, run statuses, reviews and branch state before every meaningful continuation.

## Current implementation

- Rust workspace with `newday-core` and isolated optional GPL-3.0-only `newday-rcd`.
- RAW metadata/decoder contracts, optional Rawler adapter, bilinear and MHC Bayer demosaic, isolated RCD adapter.
- Explicit linear/encoded sRGB handling, optional Little CMS ICC adapter and raster decoding.
- Deterministic processing DAG, invalidation/cache identity, ROI propagation and halo-aware tile planning.
- Bounded CPU tile cache, priority-aware CPU scheduler with cancellation and CPU graph-tile execution.
- Optional wgpu 31.0.1 backend; low-level RGBA32F resident buffers and exposure dispatch.

## Critical GPU boundary

The general `GraphTileExecutor` remains CPU-backed. PR #8 adds a CPU-side `GpuGraphPlan`, an operation registry and low-level resident output/out-of-place dispatch primitives, but **does not implement a general executor for the plan**. The planner's fan-out/CPU-boundary/lifetime metadata is not yet connected to runtime ownership, cache pins or last-consumer release. Do not market the graph renderer as GPU accelerated.

## PR #7 — merged

- https://github.com/stmastering/NewDay/pull/7
- Merge commit: `96f2d654f3f0ffb48b344b43abd34e099ff12583`.
- Hardened ROI tile execution, checked cropping, caller-owned cancellation and halo correctness.
- Latest PR CI run #338 passed its complete Windows validation job.

## Current work — PR #8

- PR: https://github.com/stmastering/NewDay/pull/8
- Branch: `work/gpu-graph-residency-v1`
- Current head before documentation refresh: `19cd37bf61a81bc3dd81393d54aa8c7a8da08719`
- Base: `main` at `96f2d654f3f0ffb48b344b43abd34e099ff12583`
- State: open Draft, not merged.
- Latest PR CI run #505 and push run #504 both passed on the code head.
- PR #8 has no submitted reviews or review threads as of this handoff refresh.
- The PR description was refreshed to match the code head and the verified CI; documentation refresh is recorded in the next commit.

### PR #8 delivered scope

- Updated GPU architecture/roadmap documentation.
- `GpuGraphPlan` compiles the required DAG subgraph into CPU/GPU passes, transfer boundaries, per-node ROIs, aliases for disabled nodes and logical resource lifetimes.
- Registry/parameter preflight validates operation IDs, supported kernels and exact node parameter fingerprints for a strict linear chain.
- `GpuBackend::dispatch_into` and `GpuResidentOutput` provide out-of-place RGBA32F dispatch and sequential low-level GPU residency.
- Tests cover planner fan-out/CPU boundaries, disabled nodes, ROI propagation, stale/unsupported parameters, resident multi-pass behavior, fan-out input preservation, dispatch failure cleanup and synchronization before resource release.

### Verified CI on code head

- PR run #505: success.
- Push run #504: success.
- Workspace: 111 passed, 0 failed (one intentionally ignored test).
- GPU feature: 90 passed, 0 failed.
- Formatting, Clippy, GPU feature check and GPU feature tests all passed on code head `19cd37bf61a81bc3dd81393d54aa8c7a8da08719`. Documentation-only follow-up will require its own CI result.

### Remaining GPU work

1. Implement a strict unary RGBA32F GPU chain executor using preflight before any allocations. Initially reject non-zero halos, fan-out, multi-input nodes and CPU operations explicitly.
2. Verify there is exactly one source tile upload, no intermediate readback and exactly one terminal readback.
3. Test CPU/GPU numerical parity, input immutability, allocation/dispatch/readback failures and cleanup; retain GPU resources until their last consumer is complete.
4. Only then generalize to mixed CPU/GPU execution, fan-out, cache pins, cancellation-safe lifetimes, memory budget and device-loss recovery.

The plan compiler and runtime executor must remain distinct until every advertised pass has a defined execution contract.

## Documentation map

- `docs/ARCHITECTURE.md`: module boundaries and upstream reuse strategy.
- `docs/GPU_ENGINE.md` and `docs/GPU_GRAPH_DESIGN.md`: GPU model and validation gates.
- `docs/RAW_PIPELINE.md`: RAW stages and limitations.
- `docs/COLOR_MANAGEMENT.md`: color pipeline decisions.
- `docs/ROADMAP.md`: milestone checklist.
- `docs/CHANGELOG.md`: logical delivery history.
- `docs/THIRD_PARTY.md`: dependency and license provenance.

Always refresh live branch, PR and CI state before continuing.
