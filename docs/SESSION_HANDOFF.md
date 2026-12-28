# NewDay — session handoff

Updated: 2026-12-28
Repository: https://github.com/stmastering/NewDay
Default branch: `main`
Latest merge: `f3e9d07272a07ed45b6ae563d73309c9dc5bcdeb` (PR #14).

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
- Explicit `GpuDeviceOwner` retirement queue with tickets, non-blocking wgpu completion watermarks, retryable poll errors, terminal native-release failure handling and synchronous final-owner fallback. The application must poll the owner from its device/event loop; there is no hidden worker.
- Strict `GpuLinearChainExecutor` for one source and unary, zero-halo RGBA32F operations; one source upload, resident out-of-place passes and terminal-only readback.

## Critical GPU boundary

The general `GraphTileExecutor` remains CPU-backed. `GpuGraphPlan` is a CPU-side schedule compiler; it does not itself submit GPU work. `GpuLinearChainExecutor` is intentionally narrower than a graph renderer: one source, unary operations, zero halos, supported RGBA32F kernels and validated per-node parameters. Do not market the general graph renderer as GPU accelerated.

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
- Fixed five RCD CFA-parity expressions: apply the CFA parity mask before adding the 2/4-pixel interior offset.
- Final PR run #509 and push run #508 passed formatting, workspace tests, Clippy, GPU feature check and GPU feature tests.

## PR #9 — merged

- https://github.com/stmastering/NewDay/pull/9
- Final head: `9e238fcdedb107e6941e4d6a047fe2e05e3cb75f`.
- Merge commit: `e464762a2e95ed9c131dcae6a85e41ee4e54765b`.
- Implemented strict preflight and execution of supported unary RGBA32F chains; unsupported graph shapes are rejected before GPU work.
- One source upload, distinct resident output per operation, no intermediate readback and one terminal readback.
- Windows PR run #52308423927 and push run #52308416469 passed formatting, workspace tests, Clippy, GPU feature check and GPU feature tests on the final head.
- Scope exclusions remain: general DAG/fan-out runtime, mixed CPU/GPU passes, cache pins, last-consumer release across DAG branches, global VRAM budget/eviction and device-loss recovery.

## PR #10 — merged

- https://github.com/stmastering/NewDay/pull/10
- Final head: `d22fc29da074b90e51456151d2253c138b6bfd7d`.
- Merge commit: `b07956ea723663e3a81333d9899f27408344c908`.
- Added thread-safe `GpuResidency` state with counted read leases, independent cache pins and per-submission use tracking.
- Added shared `GpuResidentAllocation` ownership for `GpuResidentTile` / `GpuResidentOutput`; all owners share one native-buffer retirement lifecycle.
- Dispatch records accepted submissions against both input and output allocations. Readback seals allocation before waiting; final-owner cleanup synchronizes every outstanding sequence and releases native IDs at most once.
- Explicit release rejects shared ownership; retryable synchronization errors retain the native buffer; ambiguous native release failures are never retried.
- Windows PR run #653 (ID `52331380781`) and push run #652 (ID `52331371627`) passed formatting, workspace tests, Clippy, GPU feature check and GPU feature tests on the final head.
- Scope remains deliberately narrow: fan-out/multi-branch execution is not enabled. There is no device-owned asynchronous retirement queue, actual device-generation token, global VRAM budget/eviction or device-loss recovery yet.

## PR #11 — merged

- https://github.com/stmastering/NewDay/pull/11
- Final head: `5060f19e0730fe032369a895575d1a39836c8c64`.
- Merge commit: `8cd1f6cf64bf891e7b3e849232b25d18b467b055`.
- Removed infallible `Clone` from `GpuResidentAllocation`; internal handle duplication is now a fallible lifecycle-gated operation.
- Explicit release takes the same lifecycle lock as handle duplication, checks shared-owner count and transitions to `Releasing` before dropping the lock, preventing a concurrent handle from appearing after the final-owner check.
- Added a concurrent clone-vs-release regression test. Windows PR run #668 (ID `52333894041`) and push run #667 (ID `52333884118`) passed formatting, workspace tests, Clippy, GPU feature check and GPU feature tests.
- Scope remains unchanged: strict linear-chain execution only; no GPU fan-out.

## PR #13 — merged

- https://github.com/stmastering/NewDay/pull/13
- Added a quarantine ledger for accepted GPU submissions that could not be registered on every referenced allocation.
- Retirement now waits for both normally tracked and quarantined sequences; duplicate sequence registration is rejected.
- Windows push CI #721 and PR CI #722 passed formatting, workspace tests, Clippy, GPU feature check and GPU feature tests on final head `47e25cff53bef56359e056fc50c81d155f9eba1c`.
- Merge commit: `bd57c48bc1247172b9777fd24b2a7ad4702306df`.

## Next engineering increment

Add a real device-generation token and device-loss invalidation, then cancellation-safe alias/output-retention tests and multi-branch CPU/GPU parity. Only then enable GPU-resident intermediate caching and fan-out. Next after those GPU safety gates, resume image-quality work (DCP/ICC, transform caching, high-quality demosaic), then non-destructive document/history, preview/export and the native Windows UI. Keep the CPU reference path authoritative and benchmark CPU/GPU parity. Do not add dependencies without file-level license, MSRV, wgpu compatibility and maintenance audits.

## Documentation map

- `docs/ARCHITECTURE.md`: module boundaries and upstream reuse strategy.
- `docs/GPU_ENGINE.md` and `docs/GPU_GRAPH_DESIGN.md`: GPU model and validation gates.
- `docs/RAW_PIPELINE.md`: RAW stages and limitations.
- `docs/COLOR_MANAGEMENT.md`: color pipeline decisions.
- `docs/ROADMAP.md`: milestone checklist.
- `docs/CHANGELOG.md`: logical delivery history.
- `docs/THIRD_PARTY.md`: dependency and license provenance.

Always refresh live branch, PR and CI state before merging.


## PR #12 — merged

- https://github.com/stmastering/NewDay/pull/12
- Final head: `1935672f499a29c23547381d0118eaca9903b184`.
- Merge commit: `48c2ce9a6671c3b50de238d2d644b2a4d2623644`.
- `dispatch_resident_kernel` acquires read leases for both input and output before the GPU queue accepts an out-of-place operation, then records the accepted submission against both allocations before releasing either lease. This prevents allocation retirement from racing the dispatch-to-accounting window.
- Added regression tests that retirement rejects a new read lease and a GPU dispatch before queue submission.
- Windows push run #688 and PR run #689 passed formatting, workspace tests, Clippy, GPU feature check and GPU feature tests on the exact final head.
- Scope remains strict unary, zero-halo RGBA32F linear-chain execution. There is still no general accepted-submission recovery receipt, device-owned asynchronous retirement queue, real device-generation invalidation, GPU fan-out, global VRAM budget or device-loss fallback.

## PR #16 CI correction

- Windows run #831 failed during workspace tests after compilation reported three E0425 errors: the test helper `test_device` was private to the sibling `gpu_resident_tests` module while wgpu-feature tests called it from another test module.
- Exposed the existing helper as `pub(super)` and removed an unused `GpuDeviceOwner::owns` helper to prevent a later Clippy failure.
- Follow-up commits: `c75fc2da4fe776bcc35ec164fa906b8513c68100` and `dd4766a558e2b8897ee86ae6b997ab69f8b34c3d`.
- The corrected final head requires a fresh Windows CI run. No success is claimed yet; do not merge until formatting, workspace tests, Clippy, GPU feature check and GPU feature tests pass on that exact head.


## PR #16 current correction

- CI run #863 exposed a compile error in the generation-token insertion: a derive attribute was incorrectly attached to a static, and atomic imports were missing. Both compile issues were corrected.
- The initial PR description overstated the implementation: `GpuResidentAllocation` is not stamped with an owner generation. The increment now exposes a unique `GpuDeviceOwner::generation()` identity and a uniqueness regression test only. Cross-generation retirement rejection and stale-handle invalidation remain unimplemented and must not be claimed.
- Re-run the complete Windows CI on the latest head. Keep fan-out disabled.


## PR #16 audit correction

- The first CI-passing iteration exposed only an owner counter; it did not stamp resident allocations. The incomplete public generation API was removed pending an end-to-end implementation.
- Earlier generation-stamping work was found in the branch's pre-sync history, but the subsequent merge-current-main commit reverted it from `gpu_residency.rs` and `graph_executor.rs`. It cannot be claimed as implemented.
- The current `gpu_retirement.rs` no longer adds behavior over `main`; the remaining code diff in PR #16 should be audited for redundant changes before closing this superseded PR.
- Current `gpu_residency.rs`, `graph_executor.rs` and `color_pipeline.rs` trees are identical to `main`; the intended GPU feature must be reimplemented against these exact current sources, then tested on final head. No merge until then.
