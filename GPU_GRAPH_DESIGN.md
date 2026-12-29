# Graph-wide GPU execution design

 (verified on main; updated 2026-12-29)

- The optional `gpu-wgpu` feature uses wgpu 31.0.1 and provides a concrete Windows-capable backend.
- Backend-neutral contracts validate RGBA32F layouts, adapter identity, allocation size and readback length.
- The backend exposes allocation, upload, readback, synchronization, in-place exposure and out-of-place input-to-output exposure dispatch.
- `GpuResidentTile` / `GpuResidentOutput` provide explicit resident input/output ownership; the strict linear-chain executor uses distinct outputs and avoids intermediate host readback.
- `GpuLinearChainExecutor::execute_cancellable` supports cooperative scheduler-token cancellation. It cannot interrupt a native command already accepted by the backend; accepted work remains tracked and synchronized before resources are released.
- `GraphTileExecutor` performs graph-node tile evaluation on the CPU scheduler and CPU tile cache.
- **Not implemented:** graph-wide GPU runtime execution, general fan-out, GPU cache integration, device-loss recovery and GPU memory-budget/eviction policy. The CPU-side `GpuGraphPlan` can describe fan-out and lifetimes, but `validate_linear_chain` intentionally rejects multi-consumer execution.

Do not describe the current graph executor as GPU accelerated or GPU resident.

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

The backend currently supports explicit single-input/single-output dispatch for the implemented exposure kernel, alongside a low-level in-place primitive. Multi-input/multi-output graph execution remains a target contract, not an implemented API.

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



## Current implementation boundary — PR #22 / #24

- PR #22 adds cooperative cancellation to the strict unary GPU chain; it does not interrupt native commands already submitted.
- PR #24 tests cancellation immediately after accepted dispatch and confirms both input and output allocations are synchronized before release, with no terminal readback.
- The planner can describe a fan-out schedule and compute logical resource lifetimes through disabled-node aliases. The runtime still rejects fan-out; planner capability must not be mistaken for executable GPU graph support.
- Current `main` after PR #24: `33849688c57262b8e9f87d58a6c34c72fe82798d`.
