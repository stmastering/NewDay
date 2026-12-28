# GPU engine design

Updated: 2026-12-28

## Current implementation

- The optional `gpu-wgpu` feature uses wgpu 31.0.1 and provides a concrete Windows-capable backend.
- Backend-neutral contracts validate RGBA32F layouts, adapter identity, allocation size and readback length.
- The backend exposes allocation, upload, readback, synchronization, in-place exposure dispatch and out-of-place dispatch into a distinct output.
- `GpuResidentTile` and `GpuResidentOutput` own backend buffers with RAII cleanup; low-level out-of-place passes can chain resident outputs without intermediate readback.
- `GpuGraphPlan` compiles a required graph subpath into CPU/GPU passes, transfer boundaries, aliases and logical resource lifetimes. It is a CPU-side planner, not an executor.
- `GraphTileExecutor` still performs graph-node tile evaluation on the CPU scheduler and CPU tile cache.
- A strict `GpuLinearChainExecutor` is implemented on branch `work/gpu-chain-executor-v1`, pending full CI validation. It accepts a single source and unary, zero-halo RGBA32F operations whose implementations and parameter fingerprints pass preflight before any GPU work. Its target contract is one source upload, resident out-of-place dispatch between operations and one terminal readback; mock tests check transfer counts and failure cleanup.

Do not describe the general graph tile executor as GPU accelerated or GPU resident. The current chain runner is deliberately narrow; it is not a general DAG executor.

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

1. Define typed GPU operation/resource contracts and mock-backend tests for multi-input/multi-output dispatch, alias safety, lifetime and failure cleanup.
2. Validate the strict unary RGBA32F runner (current branch) with CPU/GPU parity and a real/fallback adapter.
3. Add fan-out, cache pinning, memory budget and cancellation-safe resource retirement.
4. Add device-loss recovery and deterministic CPU fallback.
5. Expand operation coverage only after the execution contract is stable.

## Validation gates

- Windows CI: format, all-feature tests, Clippy, GPU feature compile and GPU tests.
- Mock backend tests for allocation failures, dispatch failures, adapter mismatch, double release, in-flight lifetime and readback count.
- Numerical parity tests for finite values, alpha preservation, unclamped scene-linear values and documented tolerances.
- GPU integration tests on available adapters; report adapter/backend and skipped hardware coverage.
- Performance tests must measure end-to-end render latency, transfer bytes, peak VRAM, cache hit rate and CPU/GPU utilization. Do not infer speed from kernel timings alone.
