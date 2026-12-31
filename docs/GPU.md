# GPU backend

## Contract layer

The core crate defines backend-neutral adapter identity, capabilities, explicit float pixel formats and row strides, allocation descriptors, immutable readback ownership, and a `GpuBackend` execution boundary.

## Optional wgpu backend

The `gpu-wgpu` feature enables a headless wgpu backend. Adapter/device creation is fallible; applications should retain the CPU path if no suitable adapter or device is available. The backend provides device-owned storage allocations, explicit row-aligned upload and tightly packed readback conversion, resource release, queue synchronization, and an in-place RGBA32F exposure compute pass. Upload layouts must use a row stride aligned for wgpu buffer writes; the backend rejects unsupported strides rather than silently changing the caller’s allocation contract.

The exposure kernel multiplies RGB by `2^stops`, preserves alpha, and does not clamp scene-linear data. It requires tightly packed RGBA32F rows. Workgroup dimensions are checked against adapter limits. Device loss and API failures must be surfaced as backend errors; native resource handles are never valid across device replacement.

## Transfer policy

Intermediate graph data should remain GPU-resident until a CPU consumer, export, or validation boundary requires readback. Readback is explicit and returns a tightly packed immutable payload. Row padding is handled at upload/readback boundaries.

## CPU/GPU parity

CPU remains the reference implementation. The optional fallback-adapter test exercises a 65×2 image, including a non-workgroup-aligned width and a multi-row dispatch. It compares negative, nominal and above-one HDR values against the CPU exposure operation and confirms alpha preservation. Hardware-independent layout/limit tests remain available in the default build. The GPU test returns early only when no fallback adapter exists. Windows CI separately checks and tests the `gpu-wgpu` feature.

## CPU/GPU executor

The core ImageExecutor accepts packed scene-linear RGBA32F pixels and an explicit Cpu, Gpu, or Auto preference. CPU remains the reference path. Auto uses the attached backend only when it advertises f32 storage; forced GPU execution reports unavailability instead of silently falling back.

GPU execution validates finite inputs and exposure output ranges before upload, then performs an explicit upload, compute dispatch, synchronization, readback, and release. Host pixels are committed only after the returned payload has the exact expected RGBA32F layout and finite samples. Alpha is preserved by the kernel; RGB remains unclipped to retain negative and HDR scene-linear values.
## Executor boundary and limitations

The current `ImageExecutor` remains an operation-level bridge for packed RGBA32F images and does not itself execute `ProcessingGraph` nodes. Separately, `GraphTileExecutor` already evaluates graph-node tiles on the CPU through the shared priority scheduler and bounded CPU tile cache. Do not conflate these two paths: CPU graph/ROI tile execution is implemented; graph-wide GPU execution is not.

Auto selects the GPU only when f32 storage, storage binding size, and dispatch workgroup limits allow the request; otherwise it runs the CPU reference. Forced GPU requests return an explicit capability error. GPU-owned buffers are released on every exit path, and the host image is changed only after successful synchronization, readback validation, and release.
## Graph and tile execution

The graph executor evaluates a requested output ROI as deterministic output tiles. For each tile it propagates the required regions backwards through the DAG, clips input regions to the image bounds, and evaluates dependencies in topological order. CPU tile jobs run through the shared priority scheduler; each intermediate tile is validated and published to the byte-budgeted LRU cache only after successful operation completion.

Cache keys retain the source revision, node and parameter identity, caller-supplied canonical upstream digest, ROI, quality and color-context fingerprint. The executor requires the upstream digest map explicitly rather than inventing a hash for serialized graph state.

GPU-resident RGBA32F tiles own their backend buffer through an RAII handle. Multiple exposure dispatches can be submitted against the same buffer; synchronization and readback happen only when the caller explicitly requests a CPU tile. Dropping a resident tile releases its GPU resource.