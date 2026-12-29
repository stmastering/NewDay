# GPU resident resource ownership — implementation contract

Status: device-owned asynchronous retirement, owner-generation identity and cooperative linear-chain cancellation implemented; fan-out remains disabled
Current main: `33849688c57262b8e9f87d58a6c34c72fe82798d` (PR #24 merged 2026-12-29)

## Current boundary

`GpuLinearChainExecutor` safely executes a strict single-source unary zero-halo RGBA32F chain. `GpuResidentTile` and `GpuResidentOutput` share a `GpuResidentAllocation` owner. The owner ties the opaque backend descriptor to a shared residency record; graph read leases and cache pins retain the physical allocation. Dispatch registers each submission use against its input and output allocations.

Each accepted out-of-place dispatch acquires read leases for both input and output before it is submitted. The leases remain alive until the returned submission has been registered against both allocations; this prevents either allocation from entering retirement while registration is in progress. PR #12 (merge `48c2ce9a6671c3b50de238d2d644b2a4d2623644`) closed the dispatch-to-accounting race.

PR #13 added a quarantine ledger for the exceptional case where the backend accepted a command but tracking its receipt failed on one of the referenced allocations. Quarantined sequences remain retirement blockers and are cleared only after completion is proven. Duplicate receipts are rejected; one sequence cannot be simultaneously tracked and quarantined.

The new `GpuDeviceOwner` and `GpuRetirementQueue` provide explicit, device-owned retirement. `GpuResidentTile::retire` and `GpuResidentOutput::retire` transfer a uniquely owned allocation into that queue and return a `RetirementTicket`. Transfer fails without consuming the caller's handle if another shared owner, read lease or cache pin remains, or if the allocation belongs to another backend instance. The owner seals the allocation against new consumers before taking ownership.

The application/device event loop drives `GpuDeviceOwner::poll_retirements`; the queue creates no hidden worker thread. Each poll drives the backend once, checks outstanding normal and quarantined submissions, acknowledges only completed receipts and releases native memory only after every use is complete. Ticket results can be consumed after completion to avoid retaining an unbounded status ledger.

For wgpu 31, each ordered queue submission registers an `on_submitted_work_done` callback while holding the same sequence lock used for submission. The callback advances an atomic completion watermark. `poll_device` uses non-blocking `Device::poll(PollType::Poll)`; the owner checks the watermark without waiting. The callback is a queue watermark, not a per-command fence: it proves completion of all submissions covered by the registered sequence. Other backends inherit a conservative default that calls `synchronize`, so their retirement poll may block until they implement a native non-blocking completion query.

If the device owner itself is dropped with pending entries, the queue performs a synchronous final drain as a last-resort cleanup path. A native release failure is terminal and is never retried, because the backend may have partially released or recycled the resource ID. The queue retains the failed owner and exposes the failure through its ticket result.

The queue checks both exact backend-instance identity and a process-unique owner-generation token. Each new `GpuDeviceOwner` receives a distinct generation; resident allocations carry the generation supplied at creation, and retirement rejects allocations from an earlier owner lifetime even if the same backend `Arc` is reused. Resident dispatch also validates generation equality. PR #22 added `GpuLinearChainExecutor::execute_cancellable` using the scheduler's cancellation token. Cancellation is checked around GPU operations; a native command already accepted by the backend is not interrupted. PR #24 added a deterministic mock-backend test that cancels immediately after accepted dispatch, asserts no readback, and verifies both input/output allocations are synchronized and released. This does not yet invalidate every stale handle for every operation or rebuild a lost backend. Active device-loss detection/recovery remains separate work. The supported runtime graph shape remains a strict unary chain; fan-out is not enabled.

## Target ownership model

Separate logical graph values from physical backend allocations.

- A physical allocation is owned by one shared `GpuResidentAllocation` handle; leases and cache pins share one retirement state. The handle is tied to the backend instance and opaque buffer descriptor.
- Each consumer receives a read lease. Submitted GPU uses are recorded separately by submission sequence and may be completed out of order.
- A cache pin is an independent lease class. Cache eviction may release its pin only after the entry is no longer externally visible.
- Explicit retirement seals the allocation, transfers unique ownership to the device queue, and releases native memory only after every outstanding use is confirmed complete.
- Backend/device generation is part of the allocation identity. A lost device must invalidate all allocations from that generation; full stale-handle submission rejection and backend recreation are still required.
- Never recycle a resource while a command buffer, readback or cache pin can still access it.

## Execution receipts and completion

The backend returns monotonically increasing `GpuSubmission` sequences. Treat a sequence as complete only through the backend completion contract. The device owner calls `poll_device` once per retirement tick, then queries every pending receipt; a false result keeps the allocation in the queue, while an error preserves ownership for retry. Completed receipts are removed individually, so later submissions can complete before earlier ones without freeing the resource too soon.

The wgpu backend implements this as a monotonic callback watermark. The generic default remains a safe blocking fallback through `synchronize` until a backend provides an asynchronous completion implementation. The synchronous final-owner path remains a last resort for device-owner destruction, not the normal retirement mechanism.

## Planner/runtime separation

The CPU-side `GpuGraphPlan` remains a schedule description. Extend it to carry explicit consumer counts / lifetime boundaries only when those values have unambiguous semantics for aliases, requested output retention, CPU/GPU transitions and cache pins. The runtime must validate the plan and produce execution receipts; it must not infer ownership from incidental topological order.

Disabled nodes are aliases of their physical input and must not create another allocation. Count logical uses through aliases when determining the final consumer of the physical resource.

## Validation required before fan-out is enabled

Mock backend:
- a two-branch fan-out reads the same immutable input and writes two distinct outputs;
- neither branch can trigger early release while the other is still pending;
- out-of-order completion keeps the allocation alive until every relevant use finishes;
- cache pin prevents retirement after graph consumers complete;
- dropping/cancelling one branch retires only that branch's references;
- dispatch/readback/allocation/device-loss failures retire every allocation exactly once;
- disabled-node aliases preserve physical consumer counts (planner coverage exists; runtime fan-out coverage is still required);
- output requested by the caller stays alive until its result is consumed;
- adapter-generation mismatch rejects stale resource handles.

Real adapter:
- CPU/GPU parity for both branches and their downstream join;
- source remains immutable;
- preserve alpha and unclamped scene-linear HDR;
- report adapter identity and skip hardware-specific claims if no adapter is available.

## Upstream research

- Kael `kael_render_graph`: useful backend-neutral patterns for dependency compilation, resource lifetimes, compatible transient slot assignment, dirty-subtree cache keys and a CPU reference executor. Apache-2.0, but its workspace currently requires Rust 1.97.1 / edition 2024; NewDay is Rust 1.89 / edition 2021. Study algorithms; do not directly add as a dependency without a deliberate toolchain change.
- Pax Windows GPU backend: useful example of retaining memory budget charge while work is owned/in flight and only evicting completed, unowned cached generations. It is platform-specific and not a drop-in backend abstraction.
- vkdt and darktable remain architectural references for image-processing DAGs, tiling, ROI and CPU/GPU fallback. Audit exact source-file licenses before copying code.

## Delivery sequence

1. Implemented thread-safe residency state with scoped read leases, cache pins and submission/quarantine accounting.
2. Integrated physical allocation ownership into `GpuResidentTile` / `GpuResidentOutput`; dispatch records submissions for both input and output resources.
3. Readback seals the allocation before waiting; final-owner cleanup synchronizes every outstanding sequence and releases the native ID at most once.
4. PR #13 added durable recovery if an accepted submission cannot be registered on every referenced resource.
5. The device-owned retirement queue now supports explicit ownership transfer, completion polling, ticket status, out-of-order completion, poll retry and terminal native-release errors.
6. The narrow linear executor remains the only GPU graph runtime. Fan-out is still rejected during preflight.
7. Implemented process-unique owner-generation identity and cross-generation retirement rejection (PR #20).
8. Added cooperative cancellation to the strict unary GPU chain (PR #22); cancellation after accepted dispatch now has an explicit two-allocation synchronization/release regression test (PR #24).
9. Still required before fan-out: complete stale-handle submission invalidation, runtime alias/output-retention tests, multi-branch CPU/GPU parity, GPU cache integration and a validated VRAM budget/eviction policy.

## Non-goals of this increment

No blanket rewrite of `GraphTileExecutor`; no premature graph-wide GPU marketing; no automatic dependency adoption; no memory-budget policy based only on approximate texture byte counts; no cache eviction of pinned or in-flight resources; no fan-out enablement; no claim of device-loss recovery.


## PR #16 — generation identity verified (2026-12-29)

The process-unique owner-generation token and cross-generation retirement/dispatch rejection are implemented on PR #16 head `a6db7b100c45e343c7f71174af8c7d37a7563ea`; Windows CI #858 passed on that exact head. Generation identity does not yet invalidate every stale handle for every possible operation and does not recreate a lost backend. Before fan-out, still require complete stale-handle submission invalidation, cancellation/alias/output-retention coverage, multi-branch CPU/GPU parity, cache pin integration, and a validated VRAM budget/eviction policy.


## Cancellation milestone — PR #22 and PR #24 (2026-12-29)

- PR #22: https://github.com/stmastering/NewDay/pull/22; merge `bb2592371275313ee8f99d57646534f0e7eeaf7d`. Adds cooperative cancellation to the strict linear executor. It does not interrupt an already-submitted native command.
- PR #24: https://github.com/stmastering/NewDay/pull/24; merge `33849688c57262b8e9f87d58a6c34c72fe82798d`. The mock backend cancels immediately after accepted dispatch; the test verifies the executor skips readback, synchronizes both referenced allocations and releases both buffers.
- Windows CI #931/#932 passed on PR #24 head `c73b01b48cbe329af84bb696540c1b0edbce21c8`. Post-merge CI #934 is the validation for current `main`.


## Alias and fan-out regression coverage — PR #25 / #27

- The planner regression in PR #25 verifies that a disabled graph node aliases the upstream physical resource and does not shorten that resource's lifetime when another branch consumes it. The physical resource remains live until the last consumer through the alias path; CPU readback is scheduled against that physical resource.
- The runtime regression in PR #27 verifies the current strict executor rejects aliased fan-out during preflight, before any GPU backend operation. Upload, allocation, dispatch and readback counters all remain zero.
- These tests protect the planner/runtime boundary. They do not prove executable fan-out, multi-branch output retention, cache interaction or CPU/GPU numerical parity.

## PR #29 — checked GPU memory reservations (2026-12-29)

PR: https://github.com/stmastering/NewDay/pull/29  
Head: `7e3d16b82dcb48337fd35bcb7e0e5df067195bef`  
Exact-head Windows CI run: [52414856630](https://github.com/stmastering/NewDay/actions/runs/52414856630) — passed (format, tests, Clippy, GPU feature check and GPU feature tests).

The PR adds a thread-safe checked budget and a non-cloneable RAII reservation with atomic resize. It is intentionally an accounting primitive only; it is not yet a runtime VRAM limit.

### Required integration before enabling a budget

The current code has two distinct GPU allocation paths:
- `ImageExecutor` uploads a temporary backend buffer, then directly dispatches, synchronizes, reads back and releases it through `GpuBufferGuard`.
- The resident graph path wraps physical buffers in `GpuResidentAllocation`, with leases, cache pins and device-owned asynchronous retirement.

A reservation attached only to `GpuResidentAllocation` would leave the temporary executor path outside the limit. Conversely, a reservation in a temporary scope must not be dropped after dispatch while native work may still be in flight.

Next implementation must unify allocation ownership at the backend/device boundary (or introduce a budget-aware allocation factory used by every allocation path). The reservation must be acquired before native allocation, reconciled against `GpuBufferDescriptor::allocation_bytes`, and transferred into the owner that survives through synchronization / retirement. Failed allocation must release the reservation; ambiguous native release failure must retain the charge rather than under-account. Upload and allocate must share the same admission path. Use one budget per device generation, not a process-global counter.

Do not set a default limit or enable eviction until all allocations are accounted and tests prove:
- over-budget requests fail before backend allocation;
- allocation failure rolls back the charge;
- descriptor physical-size reconciliation is atomic;
- temporary executor uploads retain the charge until release;
- resident input/output buffers retain charges across leases, cache pins, queued submissions and retirement failures;
- device-generation replacement creates a fresh budget while old-generation resources retain their old budget until final release;
- concurrent allocation attempts never exceed the configured budget.

No cache-eviction policy is part of this milestone. Eviction requires explicit cache ownership/pin integration and must not evict in-flight or externally referenced resources.
