# GPU resident resource ownership — implementation contract

Status: shared-allocation ownership increment; fan-out remains disabled
Base: `cf273b8da2890b660354d8480564ee90b9bd9f77`

## Current boundary

`GpuLinearChainExecutor` safely executes a strict single-source unary zero-halo RGBA32F chain. `GpuResidentTile` and `GpuResidentOutput` now share a `GpuResidentAllocation` owner. The owner ties the opaque backend descriptor to a shared residency record; graph read leases and cache pins retain the physical allocation. Dispatch registers each submission use against its input and output allocations.

Each accepted out-of-place dispatch acquires read leases for both input and output before it is submitted. The leases remain alive until the returned submission has been registered against both allocations; this prevents either allocation from entering retirement while registration is in progress. This closes the dispatch-to-accounting race for the supported executor contract. It does not provide a general submission receipt or persistent asynchronous retirement queue. This guard was added in PR #12 (merge `48c2ce9a6671c3b50de238d2d644b2a4d2623644`, Windows push run #688 and PR run #689 both green).

That ownership model must not be extended to fan-out by merely removing the preflight single-consumer rejection. One resource can be read by several downstream submissions, and a single `last_submission` field is insufficient to express all outstanding uses or cache retention.

## Target ownership model

Separate logical graph values from physical backend allocations.

- A physical allocation is owned by one shared `GpuResidentAllocation` handle; cloned handles and leases share one retirement state. The handle is tied to the backend adapter identity and opaque buffer descriptor.
- Each consumer receives a read lease. Submitted GPU uses are recorded separately by submission sequence and may be completed out of order.
- A cache pin is an independent lease class. Cache eviction may release its pin only after the entry is no longer externally visible.
- Explicit retirement first seals the allocation against new consumers, then synchronizes every outstanding submission, and releases native memory only after all graph leases and cache pins are gone. The current final-owner `Drop` path remains synchronous best-effort cleanup, not an asynchronous retirement queue.
- Resource retirement is completion-driven. Do not equate command submission with command completion.
- Backend/device generation is part of the allocation identity. A lost device invalidates all allocations from that generation.
- Never recycle a resource while a command buffer, readback or cache pin can still access it.

## Execution receipts and completion

The current backend returns a monotonically increasing `GpuSubmission` sequence. Treat it as a completion token only through the backend's explicit `synchronize`/completion contract. If multiple submissions read one allocation, the retirement record must account for all of them or for a backend-provided queue watermark that proves all earlier uses complete.

Avoid blocking `Drop` on arbitrary device work. Prefer an explicit retirement queue polled by the executor/device owner; the synchronous drop path remains best-effort cleanup only for simple unshared handles.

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
- disabled-node aliases preserve physical consumer counts;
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

1. Implemented thread-safe residency state with scoped read leases, cache pins and counted submission uses.
2. Integrated physical allocation ownership into `GpuResidentTile` / `GpuResidentOutput`; dispatch records submissions for both input and output resources.
3. Readback seals the allocation before waiting; final-owner cleanup synchronizes every outstanding sequence and releases the native ID at most once. Tests cover sync retry, ambiguous release failure, shared handles and lease/pin retention.
4. The narrow linear executor remains the only GPU graph runtime. Fan-out is still rejected during preflight.
5. Still required before fan-out: a device-owned retirement queue, a real backend/device-generation token (not just adapter identity), cancellation/alias/output-retention tests, multi-branch CPU/GPU parity, and a durable recovery path for an accepted submission if registration itself fails despite its input/output leases.
6. Serialize handle duplication with retirement so the final-owner check cannot race a concurrent clone; keep ordinary handles non-Clone and use the fallible lifecycle gate.
7. Acquire leases on both input and output before `dispatch_into`, and keep them until both submission records are installed. Add mock tests for a retiring input and for output lifetime while the submission is tracked.
8. Then add transient allocation reuse, VRAM budget/eviction and device-loss recovery.

## Non-goals of this increment

No blanket rewrite of `GraphTileExecutor`; no premature graph-wide GPU marketing; no automatic dependency adoption; no memory-budget policy based only on approximate texture byte counts; no cache eviction of pinned or in-flight resources.
