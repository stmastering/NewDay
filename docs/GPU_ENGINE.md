# GPU engine design

Updated: 2026-12-31 (PR #83 GPU DAG planning regression; runtime fan-out still disabled)

## Current implementation

- The optional `gpu-wgpu` feature uses wgpu 31.0.1 and provides a concrete Windows-capable backend.
- Backend-neutral contracts validate RGBA32F layouts, adapter identity, allocation size and readback length.
- The backend exposes allocation, upload, readback, synchronization, in-place exposure dispatch and out-of-place dispatch into a distinct output.
- `GpuResidentTile` and `GpuResidentOutput` own backend buffers with RAII cleanup; low-level out-of-place passes can chain resident outputs without intermediate readback.
- `GpuGraphPlan` compiles a required graph subpath into CPU/GPU passes, transfer boundaries, aliases and logical resource lifetimes. It is a CPU-side planner, not an executor.
- `GpuLinearChainExecutor` executes a deliberately narrow single-source, unary, zero-halo RGBA32F chain. It preflights graph shape, registered operations and parameter fingerprints before GPU work; uploads once, dispatches into distinct resident outputs and reads back only the terminal result.
- Every resident allocation carries the creating owner's process-unique generation and shared activity gate. Resident upload, dispatch, output allocation and readback are admitted only while that gate is active. Invalidation waits for already-admitted host-side operations and prevents later work; owner drop invalidates surviving handles. Retirement remains available for draining old allocations.
- `GpuLinearChainExecutor::execute_cancellable` accepts the scheduler's cooperative `CancellationToken`; the compatibility `execute` method delegates with a default, non-cancelled token. Cancellation is checked before GPU work, before allocations/dispatches, after accepted dispatches and before readback. A submitted native GPU command is not interrupted; resident RAII ownership and retirement synchronization protect accepted work during unwind.
- The general `GraphTileExecutor` still performs graph-node tile evaluation on the CPU scheduler and CPU tile cache. Do not describe the general graph tile executor as GPU accelerated or GPU resident.

## Target execution model

1. Keep the existing processing DAG, ROI propagation, quality tiers, cancellation and cache identity authoritative.
2. Compile the requested subgraph into a deterministic topological GPU schedule. Preserve fan-out and multiple sinks (viewport, preview, histogram, export).
3. Resolve each operation through a capability registry: GPU implementation, CPU implementation, supported formats, halo requirements and numerical tolerance.
4. Allocate distinct output resources for graph values unless a validated in-place optimization proves the input is uniquely owned and not retained by cache or another consumer.
5. Dispatch with explicit input and output resource handles. A GPU pass must consume resident inputs and write resident outputs; it must not read back to host between adjacent GPU-capable nodes.
6. Retain intermediate resources while downstream consumers or the cross-frame cache need them. Release them after their last consumer and cache pin complete.
7. Make CPU/GPU transitions explicit. Readback is permitted only at declared CPU-only operations, analysis boundaries, display/export boundaries or fallback after a failed GPU operation.
8. Enforce a global VRAM budget with checked allocations, pinned in-flight resources, deterministic eviction, and cancellation-safe cleanup.
9. Treat device loss as a backend-generation change: stop submissions, invalidate handles from the lost device, rebuild backend state, and re-evaluate affected work on GPU or CPU.

## Operation contract

A GPU-capable operation must declare:
- stable operation ID and algorithm version;
- input/output pixel formats and color-context requirements;
- ROI/halo mapping and whether dimensions change;
- parameter encoding with validated finite values;
- required wgpu features/limits;
- CPU reference implementation and parity tolerance;
- whether it supports tiled execution and safe aliasing.

The backend dispatch API should accept a list of input handles, one or more output handles, and typed kernel parameters. The current single-buffer in-place exposure API remains a low-level primitive; it is not sufficient as the graph execution contract.

## Resource lifecycle and cache

- Use opaque typed resource handles tied to an adapter/device generation; never expose raw wgpu objects to graph nodes.
- Track last writer, outstanding consumers, submission sequence and cache pins.
- Keep command submission asynchronous. Synchronize only when the host actually needs data or when a resource is being recycled in a way that requires completion.
- Cache keys must continue to include source, upstream digest, node parameters/version, ROI, quality and color-context fingerprint.
- GPU cache entries must distinguish device-independent identity from device-specific resident allocations. A device reset may discard allocations without invalidating the logical cache key.

## Upstream research and reuse decision

- [vkdt](https://github.com/hanatos/vkdt) demonstrates a multi-input/multi-output DAG compiled into a topological GPU schedule, explicit memory planning and GPU-only processing. Its repository contains both BSD-2-Clause and GPL-3.0 material; audit exact files before copying anything. Use its graph/memory design as a reference, not a blanket source license.
- [darktable Pixelpipe architecture](https://github.com/darktable-org/darktable/blob/master/dev-doc/pixelpipe_architecture.md) provides mature ROI, tiling and CPU/OpenCL fallback concepts. Its current modules and source licensing require per-file review before reuse.
- [ZenFG](https://github.com/uinosoft/zenfg) is an MIT-licensed wgpu frame-graph compiler with dependency derivation, pass culling, transient resource lifetime planning and allocation reuse. It is a candidate to evaluate rather than an adopted dependency: NewDay uses edition 2021 / Rust 1.89 / wgpu 31.0.1, while ZenFG 0.4.0 currently declares edition 2024 / Rust 1.98 / wgpu 30.0.1. This is a hard MSRV and dependency-version mismatch today. Do not add it directly unless the project deliberately raises its MSRV and a compatibility test validates the wgpu split; otherwise borrow concepts or isolate it behind an adapter.
- Keep NewDay's RAW/color semantics, CPU reference operations, ROI contract and render-generation ownership. A generic render graph is not a substitute for the photo-processing graph.

## Delivery sequence

1. Validate the strict unary RGBA32F runner with CPU/GPU parity and the available fallback adapter (PR #9).
2. Add cancellation-safe alias/output-retention tests, multi-branch CPU/GPU parity and a safe last-consumer model before enabling fan-out.
3. Add a global VRAM budget, pinned in-flight allocations and deterministic eviction.
4. Add native device-loss detection/recreation and deterministic CPU fallback; owner invalidation is implemented, but recovery is not.
5. Expand operation coverage only after the execution contract is stable.

## Validation gates

- Windows CI: format, all-feature tests, Clippy, GPU feature compile and GPU tests.
- Mock backend tests for allocation failures, dispatch failures, adapter mismatch, double release, in-flight lifetime and readback count.
- Numerical parity tests for finite values, alpha preservation, unclamped scene-linear values and documented tolerances.
- GPU integration tests on available adapters; report adapter/backend and skipped hardware coverage.
- Performance tests must measure end-to-end render latency, transfer bytes, peak VRAM, cache hit rate and CPU/GPU utilization. Do not infer speed from kernel timings alone.


## PR #10 — shared physical allocation ownership

The strict linear-chain runtime now uses a shared `GpuResidentAllocation` owner for resident input and output buffers. Its residency state counts read leases, cache pins and per-submission uses. Retirement seals new ownership, synchronizes outstanding work, then releases the native allocation at most once. The general graph executor remains CPU-backed and fan-out remains rejected: this is not yet a full DAG residency manager. An asynchronous device-owned retirement queue and owner-generation identity are implemented. Alias-aware fan-out lifetime planning, VRAM budget/eviction and active device-loss recovery remain follow-on work.


## PR #11 — serialize handle duplication with retirement

`GpuResidentAllocation` no longer implements infallible `Clone`. New internal owners are created through a fallible path guarded by the same lifecycle mutex as explicit retirement. Retirement checks the shared-owner count and sets the state to `Releasing` while holding that gate; a concurrent handle cannot appear between the ownership check and the retirement transition. A threaded regression test covers both legal race orderings. This hardens the allocation primitive but does not enable fan-out.


## PR #16 — superseded (closed without merge, 2026-12-29)

PR #16 was superseded by the clean implementation in PR #20 and closed without merging. Do not reopen or merge its stale divergent branch. The merged PR #20 implementation and its validation are recorded below.


## PR #20 — resident device-generation lifetime (merged 2026-12-29)

- Merge commit: `7c9591eea1cc6eb269a895389cea0fb4f6114abf`; final PR head: `02594fcc520218641b5176abdcfab684b5fd3254`.
- `GpuDeviceOwner` creates a process-unique generation and shared activity gate. Each resident allocation stores both, so backend pointer reuse cannot make a resource from an old owner valid for a new owner.
- Upload, resident dispatch, output allocation and readback acquire a read-side work guard. `invalidate()` obtains the write side, waits for admitted host-side operations to finish, then blocks subsequent work. Dropping the owner invalidates any handles that outlive it.
- Retirement does not require the gate to remain active, so old resources can still be drained.
- Windows PR CI #907 and post-merge main CI #908 both passed formatting, workspace tests, Clippy, GPU feature check and GPU feature tests.
- Scope limitation: this does not observe native device-loss events, recreate the native device/backend, restore GPU allocations or reroute failed work to CPU. GPU fan-out remains disabled.


## PR #22 — cooperative GPU-chain cancellation (merged 2026-12-29)

- PR: https://github.com/stmastering/NewDay/pull/22; merge commit: `bb2592371275313ee8f99d57646534f0e7eeaf7d`; final PR head: `ab450596dcee8d896670c874ce7a00ad0ae355a0`.
- Added `execute_cancellable` using the existing scheduler `CancellationToken`; retained `execute` as a compatibility wrapper.
- Cancellation is cooperative and checked around GPU submissions. It does not interrupt a native command already submitted. RAII-held resident resources are retired through the existing synchronization path.
- Windows CI #924 (push) and #925 (pull request) passed formatting, workspace tests, Clippy, GPU feature check and GPU feature tests on the exact final head.
- Scope remains strict unary, zero-halo RGBA32F execution. General graph execution, fan-out, multi-branch parity, GPU cache budgeting and device-loss recovery are not implemented.


## PR #25 / #27 — alias lifetime and fan-out safety regressions (merged 2026-12-29)

- PR #25 verifies that a disabled passthrough alias extends the lifetime of its shared physical GPU resource through the last consumer, including the terminal CPU boundary readback.
- PR #27 verifies that a graph with an alias, a sibling GPU branch and a two-input join is rejected by the strict unary executor before upload, allocation, dispatch or readback.
- Both PRs passed the full Windows CI matrix on their exact heads. These are planner and preflight guardrails, not a graph-wide runtime implementation.
- Current boundary: GPU graph execution remains strict single-source, unary, zero-halo. `GraphTileExecutor` remains CPU-backed. Fan-out remains disabled pending executable multi-branch parity, cache retention and safe VRAM budgeting.


## Allocation budget and native resource lifetime — PR #33 (in progress)

- The allocation budget is scoped to a `GpuDeviceOwner` generation. A finite limit can be supplied explicitly; the default is non-restrictive tracking rather than an assumed hardware-wide VRAM limit.
- Graph resident uploads and output allocations reserve capacity before backend allocation, then reconcile against the returned physical descriptor.
- A resource charge follows the resident allocation owner. It is released only after the backend confirms native release. If native release is ambiguous or fails terminally, the accounting charge is retained conservatively; the system must not advertise potentially live memory as available.
- Temporary `ImageExecutor` uploads use the same reserve/reconcile/release principle.
- This is a bounded integration step, not a complete VRAM manager: cache pinning, deterministic eviction, comprehensive backend-wide accounting and device-loss recovery remain future work.
- Windows CI run #1056 (ID `52429723839`) passed the full matrix on exact PR #33 head `8a3dfe4bb8e195d9eb34554747d9769df9af95ab`: formatting, workspace tests, Clippy, GPU feature check and GPU feature tests. Final review and merge remain separate gates.


## Bounded resident-cache ownership — PR #34

- `GpuResidentCache` provides a deterministic LRU ownership primitive scoped to one `GpuDeviceGeneration`, with a configured byte capacity and explicit per-entry cache pins.
- A cache hit returns a fresh pin. Removal/replacement/eviction returns the allocation to the caller after releasing only the cache-owned pin.
- The caller must pass returned allocations to the matching `GpuDeviceOwner` retirement queue. Outstanding external pins, read leases and in-flight submissions remain authoritative; an evicted allocation is not considered physically freed until native release is confirmed.
- The cache currently provides ownership and eviction mechanics only. It is not yet wired into every graph tile/cache path, and the caller-side retirement/retry integration remains a separate step.
- Windows CI #1074 and #1075 passed the complete matrix on `d01e637fc4ad0d34a758c5f6dccceb2ab469cd8b`.
- No change to execution scope: `GraphTileExecutor` remains CPU-backed; `GpuLinearChainExecutor` remains unary and zero-halo; GPU fan-out remains disabled.


## Cache-hit leases and deferred retirement — work branch `work/gpu-cache-retirement-v1`

- `GpuResidentCache::get_with_read_lease` returns both a fresh cache pin and a read lease. Consumers must retain both for the complete use interval; the pin preserves the allocation across concurrent eviction, while the lease participates in residency retirement checks.
- `GpuCacheRetirementQueue` retains evicted allocations when the device owner cannot yet accept them for retirement because other strong handles remain. `retry_pending` retries each retained allocation once per explicit poll and reports submitted tickets and deferred errors.
- A deferred allocation remains owned and budget-charged. `Ok(None)` from `retire_or_defer` means retained for retry, not released.
- This is a reusable lifecycle primitive, not yet integrated into `GpuLinearChainExecutor` or the CPU `GraphTileExecutor`. GPU fan-out remains disabled.

## Non-destructive resident snapshots (PR #36)

- `GpuResidentTile::readback_snapshot` and `GpuResidentOutput::readback_snapshot` synchronize outstanding submissions and copy a stable host snapshot while retaining the resident allocation.
- Snapshot access holds a device-work guard and a read lease through synchronization and backend readback. It does not seal or retire the allocation; later GPU consumers may continue to use it.
- The existing consuming `readback` remains destructive and retains its prior lifecycle semantics.
- This lifecycle work is now consumed by the bounded GPU-resident cache integrated into `GpuLinearChainExecutor` for the strict unary zero-halo path (working branch `work/gpu-linear-cache-integration-v2`; see the section below). GPU fan-out and arbitrary DAG caching remain out of scope.


## GPU linear-chain resident cache integration — working branch `work/gpu-linear-cache-integration-v2` (CI verified)

- Integrated `GpuResidentCache` into `GpuLinearChainExecutor` for the supported strict unary, zero-halo RGBA32F path. Cache hits reuse resident intermediates; misses upload/dispatch and insert resident outputs.
- Cache identity is constructed from the caller-provided canonical context and matches the CPU `TileCache` dimensions: source fingerprint, node ID, upstream fingerprint, parameter fingerprint, algorithm version, ROI, quality and color-context fingerprint. No independent ad hoc cache identity is introduced.
- Cache-hit pins and read leases are retained for the complete chain use interval. Newly produced resources acquire their use protection before cache insertion; accepted GPU submissions retain their existing resource-lifetime guarantees.
- Evicted or rejected allocations are routed through `GpuCacheRetirementQueue`. Retirement is retried without bypassing outstanding pins, leases or in-flight work; budget charges remain attached until confirmed native release.
- Terminal output uses non-destructive `readback_snapshot`, so returning host pixels does not consume/retire a cached resident allocation.
- Regression test `cached_linear_chain_reuses_intermediates_without_reupload_or_dispatch` executes the same chain twice and verifies that the second execution reuses cached intermediates without another upload or dispatch.
- Windows CI run #1124 (ID `52511714286`) passed on exact head `38bf4ff8f67df435c667533082f7a6358cfe0fdf`: formatting, workspace tests, Clippy, GPU feature check and GPU feature tests.
- Scope remains deliberately narrow: `GraphTileExecutor` is CPU-backed; this does not implement GPU fan-out, arbitrary DAG execution, device-loss recovery or a complete backend-wide VRAM manager. Keep fan-out disabled until executable multi-branch behavior and CPU/GPU parity are independently proven.

## CPU-reference parity gate — working branch work/gpu-linear-cpu-parity-v1

- Added a deterministic parity fixture that runs the same two-pass exposure graph through the CPU GraphTileExecutor reference and cached GPU linear-chain executor.
- The fixture compares every RGB sample within an absolute tolerance of 1e-6 and requires exact alpha preservation.
- The test uses varied input pixels and per-node exposure parameters; it validates numerical output, not merely cache reuse or dispatch counts.
- This is a mock-backend parity gate for the currently supported unary zero-halo path. It does not establish parity for arbitrary operators, real hardware backends, fan-out or general DAG execution.


## CPU-reference parity gate — PR #38

- Added `cached_linear_chain_matches_deterministic_cpu_reference`, running a two-pass exposure graph through the CPU `GraphTileExecutor` and cached GPU linear-chain executor.
- Compare every RGB sample with an absolute tolerance of 1e-6 and require exact alpha equality; verify source immutability and expected upload/dispatch/readback counts.
- Windows CI #1154 passed on code head `19db1c8962493b9e328d91e1284a9e4c9d8fcf13`. The docs-inclusive final PR head still requires full CI.
- This is mock-backend parity for the strict unary zero-halo path only. It does not validate real hardware, other operators, fan-out or arbitrary DAG execution.

## Budget-aware cache eviction — working branch work/gpu-budget-aware-cache-eviction-v1

- `GpuResidentCache::evict_oldest` is now an explicit deterministic LRU eviction API; returned allocations still require device-owner retirement.
- `GpuLinearChainExecutor` checks the device allocation budget before source upload and output allocation. Under pressure it evicts cached entries, routes them through deferred retirement, polls accepted retirements and retries the backlog.
- Added constrained-budget admission coverage and an explicit pin/read-lease retirement regression: cache removal alone cannot release either allocation, and charges return to zero only after external blockers are dropped and retirement is confirmed.
- The budget reservation remains the final admission authority. If pinned, leased or in-flight resources prevent enough memory from being released, execution fails safely instead of exceeding the configured limit.
- Scope is limited to the strict unary zero-halo executor; this is not complete backend-wide VRAM management or device-loss recovery.


## Validation update — 2026-12-29 (PR #39)

- Windows CI #1206 on code head `dc62fa6e82970dd46001bd42647455a8f8f1ad68` passed formatting and all 174 tests, then Clippy failed because the new pin/lease regression retained an unused local import. The import was removed in `a3057439b44ff90f45770d20efb02221f109ffb9`.
- CI #1210 on `eafa12565d2d16aa08e65f2593d738e10d7086eb` passed formatting but was cancelled during test execution when a newer commit was pushed; do not treat it as a pass.
- Current PR head: `57ffa78a59f0e2516ce852da55a41341f39495bf`. Exact-head CI is #1212 (run ID `52542787552`), currently in progress; the older code-only run #1208 is superseded and not a final docs-inclusive validation.
- PR #39 remains Draft and unmerged; `main` remains at `59bf6b4a76ceb12985da9422789f7948cea5d9bd`.


## CI retry note — 2026-12-29 (PR #39)

- Exact docs-inclusive head `e6c7bf7a77a61634a2863acb8a53805cd6d6d4cd` triggered CI #1213 and #1214; #1214 was cancelled during rustup/toolchain provisioning. These are infrastructure cancellations, not code failures.
- Rerun of CI #1212 attempt 2 is now running on code head `57ffa78a59f0e2516ce852da55a41341f39495bf`, which predates the latest docs-only handoff update. Formatting is green; workspace tests are running. The result cannot satisfy the final docs-inclusive PR gate.
- No new source changes are needed after removal of the unused test import; no Clippy or GPU result is claimed yet.

 
## Validation and retry status — 2026-12-29 (PR #39)

- Source/tests: the final budget admission and pin/read-lease retirement regression code contains no unused RetirementQueueError import. The code-only CI #1206 passed all 174 tests before Clippy exposed that unused import; the import was removed in a3057439...
- CI #1210 on eafa125... and exact-docs CI #1214 on e6c7bf7... were cancelled while provisioning Rust/toolchain dependencies. Exact-docs CI #1212 on 57ffa78... was manually rerun as attempt 2; formatting passed, but the test step was cancelled while downloading dependencies. CI #1213 is still queued/pending for e6c7bf7...
- Latest docs-inclusive PR HEAD: 6aebc4bfc824bceaa37bb14655f6e7b6b13a23ed. No completed full Windows run exists for this SHA yet. Do not mark the PR green, ready or merged on the basis of prior commits or cancelled runs.
- PR #39 is Draft, main remains 59bf6b4a76ceb12985da9422789f7948cea5d9bd, and no review threads/reviews are outstanding.


## Latest validation status — 2026-12-29 (PR #39)

- The full Windows run #1212 on previous head `57ffa78a59f0e2516ce852da55a41341f39495bf` was cancelled during cargo dependency downloads after formatting passed; no test, Clippy or GPU result is established by that run.
- Full docs-inclusive run #1216 (ID `52543243418`) was queued on previous docs head `6aebc4bfc824bceaa37bb14655f6e7b6b13a23ed`. The current PR head is `884ae9099e76baec48eedfaf2623be15857be22b`; a separate exact-head CI is required for this docs-inclusive commit.
- Repeated cancellations occurred during Rust toolchain/dependency provisioning. No code failure is evidenced on the current source head after the Clippy unused-import fix.
- PR #39 remains Draft and unmerged. `main` remains `59bf6b4a76ceb12985da9422789f7948cea5d9bd`. GPU fan-out remains disabled.


## Final exact-head validation — 2026-12-29 (PR #39)

- Supersedes the earlier pending/cancelled-run status above: Windows Rust core CI #1219 (run ID `52543397299`) completed successfully on exact PR HEAD `7ec14ea8c2966b18d11504899eba51ac575fdc62`.
- All workflow steps passed: formatting, workspace tests, Clippy, GPU feature check and GPU feature tests.
- This confirms the configured mock/test feature suite on Windows; it is not a real-hardware GPU validation or a full application/installer build.
- PR #39 is still open and Draft at this recorded point; `main` remains `59bf6b4a76ceb12985da9422789f7948cea5d9bd`. GPU fan-out remains disabled.


## Device-loss detection foundation — working branch work/gpu-device-loss-state-v1

- Registered wgpu's device-lost callback and persist a terminal per-backend loss state with the reported reason.
- Added typed `GpuError::DeviceLost` and the backend-neutral `GpuBackend::device_lost_error()` query; backends without asynchronous loss reporting retain the default `None`.
- Wgpu allocation, upload, dispatch, readback, polling and synchronization paths reject work after loss. Release remains available to drop host-side resource handles and clear retirement bookkeeping.
- Added a unit test for the terminal loss-state transition.
- This is detection and operation rejection only. It does not yet invalidate `GpuDeviceOwner` generations, recreate a device, migrate cached data, or orchestrate deterministic CPU fallback. Those are the next integration gates; GPU fan-out remains disabled.


## Device-loss detection foundation — synchronized continuation (2026-12-29)

- PR #40 was merged into main as `f5baaa52e951eed80d76014798cb768744b10c96`. The workflow keeps the required `test` job and runs the full Rust/GPU suite for source, workflow and mixed changes; Markdown-only optimization is handled inside the job.
- Device-loss implementation is carried forward from PR #41: wgpu callback, terminal loss reason, typed `GpuError::DeviceLost`, backend-neutral loss query, rejection of operations after loss, and release availability for cleanup.
- Exact-head CI on source SHA `3d1e5d5a294532f7143c3da9622caf2af6c11827` passed (push run #1240 and PR run #1241). This branch is synchronized onto the new main base; its own exact-head validation is still required.
- Generation invalidation, stale-cache rejection, CPU fallback and device recreation remain unimplemented. GPU fan-out stays disabled.


## Device-owner invalidation and loss-safe retirement — working branch (2026-12-29)

- `GpuDeviceOwner::refresh_device_state` now observes the backend-neutral terminal loss signal and invalidates the owner generation. `is_valid` and work-guard admission refresh this state, preventing new work after reported loss.
- The retirement queue detects terminal device loss, skips impossible completion polling, clears submission/quarantine receipts only for sealed allocations with no active readers or cache pins, and attempts native handle release once. Normal-device retirement still requires explicit submission completion.
- Added mock-backend regressions for owner invalidation/work rejection and release of a sealed allocation with an outstanding submission after device loss.
- Exact-head CI is pending for this branch. Device recreation, stale GPU cache purge, and graph-level CPU fallback are not implemented yet; GPU fan-out remains disabled.


## Stale GPU cache invalidation — working branch (2026-12-29)

- Cache lookups now refuse to create new hit pins when the allocation's shared device-activity gate is invalid. The lookup reports a miss but deliberately retains the stale entry until explicit invalidation.
- `GpuResidentCache::invalidate_stale` verifies that the supplied owner is the cache's generation and that the owner is no longer valid, then extracts every entry in deterministic LRU order. Returned allocations remain caller-owned and must be transferred to the matching retirement queue.
- Added a mock-backend regression covering valid hit, terminal device loss, stale hit rejection, explicit extraction, and completion of the retirement ticket.
- This stage does not attempt to rebuild the cache for a replacement device and does not provide CPU fallback. The cache's generation remains immutable; create a new cache for a newly created device. GPU fan-out remains disabled.


## One-shot CPU fallback after terminal GPU device loss — working branch (2026-12-29)

- GPU resident allocation/device work entry points now preserve the backend's typed `GpuError::DeviceLost` when a device-activity guard cannot be acquired. Manual owner invalidation without a backend loss report remains `UnsupportedGpuTile`.
- `GpuLinearChainError::is_device_lost` only recognises the typed terminal loss case. Preflight errors, source ROI mismatch, cancellation, budget failures and generic backend errors are not classified as device loss.
- `GpuLinearChainExecutor::execute_with_cpu_fallback` performs one GPU attempt and, only for typed device loss, delegates exactly once to the existing CPU `GraphTileExecutor`. It validates output, ROI, source fingerprint, upstream fingerprints, quality and color-context identity; the CPU request is set to one tile covering the original ROI.
- CPU operations remain caller-provided via the CPU executor's operation registry. GPU kernel parameters are not silently translated into CPU operations; callers must register equivalent CPU implementations and supply a CPU source for the same graph revision.
- Tests cover device-loss fallback parity, exactly one CPU source fetch, generic backend failure without CPU invocation, and cancellation without CPU invocation. Exact-head PR CI #1288 and post-merge main CI #52605999324 passed formatting, workspace tests, Clippy, GPU feature check and GPU feature tests; GPU fan-out remains disabled.


## Device recreation lifecycle controller — core stage (2026-12-29)

- Added backend-neutral `GpuDeviceLifecycle`, which accepts a caller-supplied backend factory and atomically swaps the active `GpuDeviceOwner` only after a replacement backend has been created successfully.
- A successful replacement receives a fresh monotonic generation, independent allocation budget and retirement queue. The previous owner is invalidated and retained by the controller while old allocations or retirement work remain outstanding.
- A factory error leaves the current owner/generation active and unchanged. Old allocation handles are never migrated to the new device; the new owner continues to reject old-generation resources.
- Mock tests cover factory failure preservation, generation change and stale allocation rejection, old-owner retirement, and retention until external handles are dropped.
- This core lifecycle controller is integrated with the async wgpu factory described below. Old native resources are never reused or migrated; real-hardware recovery validation and application runtime/UI wiring remain open. GPU fan-out remains disabled.


## wgpu async device recreation factory — backend integration (2026-12-29)

- Added `WgpuBackend::request_into_lifecycle_async`: request a fresh wgpu Instance/adapter/device asynchronously, install the new backend through `GpuDeviceLifecycle`, and only swap active owner after the complete request succeeds.
- The previous generation is invalidated/retained by the core lifecycle controller; new owner receives a distinct generation, independent allocation budget and retirement queue. Old native buffer handles are rejected by the new owner and retired only through the old owner.
- Existing `request_async` remains the lower-level backend factory. The sync owner helper remains available but is explicitly not intended for UI/event-loop threads; use the async helper from the application's runtime.
- Added a wgpu integration regression that requests two fallback devices, checks generation replacement, rejects an old native buffer in the new generation, retires it through the old owner and verifies old-generation collection.
- PR #48 merged as `624987612051db2c5128fce500d07b72b399ea8c`. Exact-head pull_request CI #1347 (run ID `52611311521`) passed formatting, workspace tests, Clippy, GPU feature check and GPU feature tests. Post-merge main CI #52612413048 was still running when this status was recorded; verify its final result before closing the gate.
- CI uses the configured fallback-adapter path; this is not a substitute for testing device loss and recovery on real discrete/integrated hardware. GPU fan-out remains disabled.


## Runtime recreation request ordering — working branch (2026-12-30)

- Added `GpuRuntimeCoordinator` above the existing `GpuDeviceLifecycle`. The lifecycle remains the authority for owner generations and retirement; the coordinator decides which completed request may install a backend.
- Call `begin_recreation` before starting asynchronous adapter/device creation. After the candidate backend is ready, call `install_backend` with that ticket.
- Ticket issuance and installation share one lock. If request B is issued after request A, a late completion from A is rejected as stale and cannot replace B's installed generation. Backend creation itself stays outside the lock.
- A failed backend request preserves the current owner. Its ticket remains the newest issued request, so older in-flight candidates cannot install afterward.
- The coordinator does not yet rebuild graph executor/cache instances, manage an application event loop, or expose UI recovery state. Cache objects remain tied to their original immutable device generation.
- GPU fan-out remains disabled. No native allocations are migrated across generations.


## Async wgpu integration with recreation request ordering — working branch (2026-12-30)

- Added `WgpuBackend::request_into_runtime_async`, which issues a `GpuRuntimeCoordinator` ticket before awaiting adapter/device creation and submits the completed backend with that ticket.
- Concurrent requests are ordered by issuance, not completion. A late older wgpu candidate is rejected as stale and cannot replace the generation installed by a newer request.
- Adapter/device creation remains outside coordinator/lifecycle locks. Failed creation leaves the active owner unchanged and invalidates older pending candidates by keeping its request as the newest issued ticket.
- The existing `request_into_lifecycle_async` remains available for callers that already serialize recreation themselves; concurrent application recovery should use the runtime-coordinated entry point.
- Added a fallback-adapter integration regression that performs two coordinated async wgpu creations and verifies the installed request sequence, generation replacement and old-owner invalidation.
- `GpuExecutorGenerationManager` now provides generation-bound executor replacement: it creates a fresh `GpuLinearChainExecutor` and cache from the exact shared owner, detaches the previous executor and sends its cached allocations through that generation's retirement queue. It does not provide UI recovery state.
- GPU fan-out remains disabled. No native allocations are migrated across generations.


## Generation-bound graph executor replacement — merged PR #54 (2026-12-30)

- Exact-head Windows CI #1443 passed all required checks; merged into `main` as `5a2d6df10b3152328ff65d7ecdebf9143a75cfeb`.

- Changed `GpuLinearChainExecutor` to retain the lifecycle-managed owner through `Arc<GpuDeviceOwner>`, while preserving the existing owned-owner constructors for standalone callers.
- Added `GpuExecutorGenerationManager`: it installs a new executor/cache for a valid shared owner, detaches the previous executor and clears its cache through the old generation's retirement queue.
- Existing external handles to a replaced executor remain bound to the old owner. Once that owner is invalidated, they cannot submit work to the replacement device; cached native allocations are never transferred across generations.
- Added regression coverage for invalidating the old owner, installing a second generation, and proving cached allocations remain bound to the old owner. An external read lease defers retirement until released; the replacement executor starts with an empty cache.
- Exact-head CI for this follow-up is pending; no passing result is claimed yet.
- This is reusable core lifecycle plumbing, not yet wired automatically into a desktop app event loop. The app must call the manager after a successful coordinator installation and poll lifecycle retirement.

## Loss after an intermediate cached GPU pass — regression under review (2026-12-30)

- Added a deterministic mock switch to trigger terminal device loss on a selected `dispatch_into` call.
- Added a regression in which the first pass completes and enters the generation-bound cache, the second pass reports `GpuError::DeviceLost`, and the one-shot CPU graph renders the original ROI.
- The test also explicitly extracts stale cache entries and retires them through the original owner after loss, asserting that no cached native buffer remains.
- This is test-only coverage at this stage; no production API or runtime behavior is changed. The initial Rust run found that the mock used the aggregate dispatch counter instead of a dispatch-into-only counter; the mock is corrected, and exact-head CI is pending.


## Device loss after a cached intermediate — PR #59 merged (2026-12-30)

- The mock backend can deterministically report terminal device loss on a selected `dispatch_into` call.
- Regression coverage proves that a successful first pass can enter the generation-bound cache before a later pass loses the device; CPU fallback then renders the original ROI exactly once, with no stale GPU readback.
- The test explicitly invalidates/extracts the stale cache entry and sends it through the original owner's retirement queue; the native allocation is released and no resource is transferred to a replacement generation.
- Exact-head Windows CI #1485 (run `52726774165`) passed formatting, workspace tests, Clippy, GPU feature check and GPU feature tests on `cf0eeab883cde702329a066b89749dd99bd4730d`. PR #59 merged as `e609c52c1e6a21009f67a7dc3008121d3e68bb57`.
- Scope: deterministic mock regression only. This does not provide automatic desktop recovery or real-hardware device-loss validation. GPU fan-out remains disabled.


## Cancellation while consuming a cached GPU intermediate — merged PR #61 (2026-12-30)

- Added a regression that first populates the cache for an upstream node, then executes a downstream node with the cached allocation held through a read lease and cache pin.
- The mock cancels immediately after the downstream dispatch is accepted. The test verifies synchronization completes before resources are released, no additional GPU readback occurs, and the cache entry remains present.
- After the cancelled execution returns, clearing the cache and polling retirement must release the allocation with no pending retirement and no native buffers left. This verifies the cached lease/pin does not leak across cancellation.
- Exact-head Windows CI #1528 (run `52756782216`) passed formatting, the isolated regression, workspace tests, Clippy, GPU feature check and GPU feature tests on `df52400bd2dda264b63b3d551e76d7b42bb73558`.
- PR #61 squash-merged as `cdc96e96de04682333675de156524f6255d780e7`. Test-only change; production execution semantics are unchanged. GPU fan-out remains disabled.


## Cancellation regression validation history (resolved)

The isolated regression now runs and exposed a test expectation error: the backend records three synchronizations, not two. Dispatch and readback counts were as expected; the assertion panic poisoned the mock synchronization mutex during unwinding, which caused the secondary Windows stack-overrun termination. A follow-up review caught that the first correction had changed a neighboring test instead of the new cancellation regression. The neighboring test's original count is restored, and the cancellation regression now expects the observed three synchronization events; production code is unchanged.

## Cached GPU read-lease cancellation regression — merged (2026-12-30)

- PR #61 adds deterministic coverage for cancellation after downstream dispatch acceptance while an upstream cached allocation is held by a cache pin and read lease.
- The test verifies synchronization, no additional readback, preserved cache entry, and retirement after the cancelled call releases its lease and pin.
- Exact-head Windows CI #1528 (run `52756782216`) passed formatting, isolated regression, workspace tests, Clippy, GPU feature check and GPU feature tests on `df52400bd2dda264b63b3d551e76d7b42bb73558`.
- PR #61 squash-merged as `cdc96e96de04682333675de156524f6255d780e7`. Test-only change; production behavior unchanged. GPU fan-out remains disabled.

## Device loss during final resident readback — merged PR #64 (2026-12-30)

- Added a mock backend mode that reports typed `GpuError::DeviceLost` during final output readback, after both GPU passes have completed and their intermediates are cached.
- Regression coverage verifies exactly one CPU fallback, one attempted GPU readback, both stale cache entries invalidated, and retirement through the original device owner.
- Exact-head Windows CI run `52759936499` passed on `a566f75e0ccbb820841cf79e9dece8ff32237eaf`: formatting, isolated regression, workspace tests, Clippy, GPU feature check and GPU feature tests.
- PR #64 squash-merged as `61c29ac6e0fbb08cefb73b0ffbc0356301a8a7c2`. Test-only coverage; production behavior unchanged. GPU fan-out remains disabled.

## Automatic cache retirement on terminal device loss — merged PR #66 (2026-12-30)

- `execute_with_cpu_fallback` now invalidates the failed generation-bound owner and clears the executor cache when typed terminal device loss triggers CPU fallback.
- Cached allocations are retired through the original owner's queue. The path polls retirement and retries deferred cache retirement once; external pins, leases and submissions remain protected by the existing deferred-retirement mechanism.
- Dispatch-loss and final-readback-loss regressions verify automatic cleanup by production fallback code.
- Exact-head Windows CI run `52767923657` passed on `3087385590e652f27bd6dc32c209c9bd3444af22`: formatting, isolated regression, workspace tests, Clippy, GPU feature check and GPU feature tests.
- PR #66 squash-merged as `f04833195bdb614e9e8f93c6cdf940f6b0e115a4`. GPU fan-out remains disabled.


## DNG camera-profile metadata — merged PR #69 (2026-12-30)

- Typed extraction now preserves DNG ColorMatrix, CameraCalibration and ForwardMatrix pairs, calibration illuminants, AnalogBalance, AsShotNeutral and BaselineExposure in the RAW metadata layer.
- Exact-head Windows CI #1578 / run `52783386404` passed on `631a28f72a1ecf8d06dee6d61e19d164f3a3aae4`; PR #69 squash-merged as `9a5edccbd80e41b6cc71e84726a6a5f20dffb511`.
- This is not a GPU feature and does not change GPU scheduling, allocation, cache or fallback behavior. DCP matrix composition/interpolation and profile rendering remain unimplemented; GPU fan-out remains disabled.


DNG profile dimension validation (PR #72) is a CPU-side metadata correctness gate only. It does not change GPU scheduling, allocation, cache residency, dispatch, fallback or fan-out policy.


DNG `CFAPlaneColor` count extraction (PR #75) is CPU-side metadata parsing only; it does not affect GPU scheduling, allocation, cache residency, dispatch, fallback or fan-out.


DNG-aware ColorPlanes resolution is a CPU-side metadata validation step (`DngProfileMetadata::from_dng_tags`). It requires DNGVersion before applying DNG defaults and does not affect GPU scheduling, allocations, cache residency, dispatch, fallback or fan-out.
## DNG profile metadata follow-up — PR #78 merged

The Rawler DNG tag extraction correction is CPU-side container metadata work only. It reparses the DNG TIFF IFD tree to recover the bounded profile/ColorPlanes tags that Rawler 0.8.0 currently leaves out of `RawImage::dng_tags`. It does not alter GPU scheduling, allocation, cache residency, dispatch, device-loss fallback or fan-out. GPU fan-out remains disabled.
PR #78's exact-head Windows GPU feature check and GPU feature tests passed in run `52832439262`. This validates that the metadata-only DNG adapter change does not regress the existing GPU test surface; it does not enable GPU fan-out or add DNG matrix execution to the GPU pipeline.


## RAW camera-profile processing boundary (2026-12-31)

DNG profile parsing, illuminant interpolation and camera-to-working-space matrix preparation are CPU-side image/colorimetry work. They must produce a validated color-transform snapshot before any GPU kernel is considered. No GPU operator, dispatch contract, residency behavior or fan-out capability is added by this stage. The CPU reference remains authoritative; GPU integration is deferred until the camera transform is numerically validated and has CPU/GPU parity fixtures.


## Color-characterization boundary

The optional `dng-color` feature is CPU-side metadata/math integration only. It does not register a GPU operation, upload profile matrices, or enable GPU fan-out. The CPU path remains the numerical reference. Do not add a GPU camera-transform kernel until the 3-plane adapter passes independent DNG SDK parity tests and the 4-plane/ReductionMatrix policy is explicit.


## DNG color numerical validation status — 2026-12-31

The optional three-plane DNG adapter remains CPU-side and does not change GPU scheduling, allocations, cache residency, dispatch, device-loss fallback or fan-out. A real Ricoh DNG fixture exposed an unresolved CPU numerical discrepancy in the scalar dual-illuminant reference (workflow #19 / run `52949928603`, Δ ≈ 8.26e-5 at coefficient [0][0]). This is a colorimetry acceptance failure, not a GPU regression. Keep CPU numerical validation authoritative and do not implement or enable a GPU camera-color kernel until the mismatch is diagnosed and independent DNG reference parity is established. GPU fan-out remains disabled.


## DNG scalar fixture gate — result update 2026-12-31

The earlier Ricoh DNG scalar-reference mismatch recorded above has been superseded: the corrected scalar test passed on Windows in workflow run `52974381526`, exact commit `d9677b317d76fc4de734bfbf7957665766128964`. This remains CPU-only colorimetry validation. It does not change GPU scheduling, allocations, cache residency, dispatch, device-loss fallback or fan-out. No camera-color kernel is enabled. Full Adobe DNG SDK parity and target-camera color validation remain outstanding; GPU fan-out stays disabled.


## Native Canon/Nikon/Sony fixture validation — 2026-12-31

The opt-in Windows RAW fixture suite passed all five pinned CC0 samples (workflow `52975105406`): Canon EOS R CR3, Canon 5D Mark IV CR2, Canon EOS D60 CRW, Nikon Z6III NEF and Sony a7 III ARW. This validates Rawler's CPU sensor decode and metadata/normalization checks for these exact files only. It adds no GPU operation, shader, scheduling, cache, allocation, dispatch or fan-out behavior. The DNG camera-color adapter remains CPU-side; GPU fan-out remains disabled.


## Exact-head GPU regression check — 2026-12-31

The full Windows Rust/GPU CI passed on code/test commit `d4de812c2629b6b4b5d2bb9175ca6f02d2db56de` (run `52975105410`), including GPU feature check and GPU feature tests. The DNG and native RAW fixture additions remain CPU-side test/metadata work; this result confirms no regression in the existing GPU test surface. It does not enable camera-color GPU processing or fan-out.


## DNG SDK source-parity implementation — 2026-12-31

The CPU DNG color adapter now applies Adobe DNG SDK's nominal CalibrationIlluminant temperature mapping and `NormalizeColorMatrix` rules (D50 PCS scale guard plus four-decimal coefficient rounding) before constructing the rawcolor profile. The real Ricoh GR III DNG source-derived scalar comparison passed for all nine coefficients at 5000 K (maximum absolute delta approximately `3.85e-14`, workflow `52979353656`). The full Windows Rust/GPU CI also passed (workflow `52979353648`).

These are CPU-side profile and matrix operations. They introduce no shader, GPU allocation, cache, scheduling, dispatch or fan-out changes. GPU feature tests passed; camera-color GPU processing remains disabled.


## Adobe DNG SDK reference validation — 2026-12-31

The official Adobe DNG SDK 1.7.1 build 2835 is acquired only inside an isolated Windows Actions runner for CPU-side DNG profile reference validation. The archive and CC0 fixture hashes are pinned in the audit workflow. No SDK code, binary, shader, GPU resource, cache entry, dispatch path or fan-out capability is added to NewDay. The validator build/reference workflow is a test-only CPU boundary; GPU behavior is unchanged and GPU fan-out remains disabled. Historical status at the time of this entry: SDK execution and matrix parity were pending. This was superseded by the completed PR #81 validation recorded below: run `53007354789` matched all nine coefficients at 5000 K with maximum absolute delta `2.22e-16`.


### SDK build follow-up (2026-12-31)

The latest validator build adjustment is isolated to the temporary CPU-only Windows reference workflow: map Adobe validator's three JXL project references to their supported Release configuration. It does not modify NewDay's GPU engine or SDK source. Corrected run `52991644341` is queued; no SDK binary result is claimed.


### Adobe SDK reference harness update (2026-12-31)

The new SDK matrix probe and validator build remain CPU-only test infrastructure. The temporary build retains Adobe's JXL code path and adds bundled zlib sources solely to make the official validator executable; XMP is disabled because it is unrelated to ColorMatrix profile parsing. No production NewDay code, GPU shader, dispatch path, cache, or GPU fan-out behavior changes. GPU validation requirements remain unchanged.


### DNG Color Adapter reference audit (2026-12-31)
- The three-plane DNG ColorMatrix/AnalogBalance adapter and its Adobe SDK binary reference harness are CPU-side metadata/color-math validation only.
- No GPU shaders, wgpu resources, dispatch, graph scheduling, cache keys, tile processing, VRAM lifetime, or RAW sensor sample paths were changed by this work.
- The Adobe SDK binary is downloaded and built only in an isolated Windows CI runner; it is not linked into NewDay and is not included in application artifacts.


## PR #81 DNG Color Adapter — merged (2026-12-31)

The guarded three-plane DNG ColorMatrix/AnalogBalance adapter was merged as `16235974221bf86e192e591177b31226ff082faa`. Its numerical validation is CPU-only. The isolated Adobe DNG SDK 1.7.1 binary probe exercised Adobe's own `FindXYZtoCamera` interpolation at 5000 K and matched all nine NewDay reference coefficients within `2.22e-16` maximum absolute error (run `53007354789`). Five pinned Canon/Nikon/Sony native RAW fixture samples also passed decode-contract checks. No shader, wgpu resource, GPU operation, cache, dispatch, scheduling or fan-out behavior changed. The adapter does not provide complete DNG/DCP support; unsupported profile combinations remain rejected.


## Dual-GPU-branch planner regression — 2026-12-31

Added a planner-level regression for a shared GPU intermediate feeding two sibling GPU passes before a CPU-only two-input join. The test verifies one source upload, no premature readback of the shared intermediate, retention through the later sibling consumer, and readback of both branch outputs at the CPU join. This is coverage of the existing CPU-side planner and logical lifetime model only: it does not execute a multi-branch GPU DAG, add a multi-input GPU kernel, or enable fan-out in `GpuLinearChainExecutor`. Runtime fan-out remains disabled until execution, cancellation, cache-pin retention and CPU/GPU parity are implemented and validated.


## Core readiness audit — 2026-12-31

The new [core readiness audit](CORE_READINESS_AUDIT.md) reclassifies the next product milestone: stop expanding GPU graph infrastructure in isolation and establish the first end-to-end native RAW develop path. Existing GPU resource lifetime, cache, budget, cancellation and strict unary execution remain valuable foundations. Multi-branch runtime is not required for the first usable core and remains disabled until a real operation graph needs it and CPU parity is proven. The core is currently an early engine alpha, not a finished RAW engine.


## Current status correction — 2026-12-31

The CPU-side `GpuGraphPlan` now has regression coverage for a shared GPU intermediate consumed by two GPU branches and joined by a CPU node. The test verifies planned upload/readback boundaries and last-consumer lifetime. This is planning/lifetime validation only: it does not add a runtime multi-branch executor, GPU cache integration, or arbitrary multi-input dispatch. `GraphTileExecutor` remains CPU-backed; `GpuLinearChainExecutor` remains strict unary/zero-halo. Keep fan-out disabled until executable CPU/GPU parity, cancellation, cache-pin and last-consumer retirement tests pass.


## RAW validity-plane status — 2027-01-02

PR #92 was squash-merged as `133f81d8c86f492504e6882db1084a87c1ae8938` after exact-head Rust/GPU CI and the five-camera fixture workflow passed. CPU `TileRgba32f` now carries a validity plane separately from alpha and preserves it through ROI crops, CPU cache serialization and graph propagation. `DevelopedRawTileSource` transfers RAW geometry validity into CPU graph tiles. GPU upload and the strict linear-chain path deliberately reject invalid/masked tiles because the current resident GPU ABI and cache carry RGBA only. The next implementation branch is `work/gpu-validity-plane-v1`; do not remove the fail-closed checks until GPU validity storage, cache identity, readback and dispatch semantics are implemented together. The repository still has no desktop application crate, so production UI graph wiring is not yet possible.

## GPU validity-plane transport contract — 2027-01-02

- Added `GpuValidityPlane`, an immutable row-major CPU representation encoded as a separate tightly packed `R32Float` resource with canonical `0.0`/`1.0` values. It is not stored in RGBA alpha.
- Added explicit backend upload and readback validation for that resource, including dimensions, exact layout and binary-value checks. The current wgpu backend's generic storage-buffer upload/readback path supports this layout; exposure kernels remain RGBA-only.
- This is the first low-level transport slice, not yet full resident graph integration: the descriptor must still be registered and retired through the matching `GpuDeviceOwner`; resident tile/output pairing, cache identity/accounting and dispatch propagation remain open. GPU masked-input fail-closed checks must stay enabled.
