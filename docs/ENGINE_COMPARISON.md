# Image Engine Architecture Comparison

Updated: 2026-12-28

This comparison is based on upstream source and architecture documentation, not feature-page claims alone. The goal is to select engineering patterns for NewDay's stable core and graph-wide GPU execution.

## Executive assessment

| Engine | Execution model | Strongest ideas | Limitations / lessons for NewDay |
|---|---|---|---|
| RawTherapee | Primarily CPU image pipeline; OpenMP/SIMD and operation-specific tiling | ROI-like tile geometry, overlap/halo, dynamic tile scheduling, limits on nested parallelism to control peak memory | Mature image algorithms and CPU throughput, but not a graph-wide GPU-resident execution architecture |
| darktable | Ordered pixelpipe with per-module CPU and optional OpenCL implementations | Per-operation ROI contracts, tiling callbacks, workload-aware CPU/GPU selection, explicit GPU error fallback, cache and profiling | Tiling can be substantially slower; CPU/GPU choice must include transfer and memory costs, not just kernel speed |
| vkdt | General multi-input/multi-output DAG lowered to Vulkan command buffers | Topological scheduling, GPU-resident connectors, last-consumer lifetime tracking, transient memory aliasing, persistent cache outputs, timeline-based deferred destruction | Closest GPU-graph reference; Vulkan-specific complexity and a more specialized architecture should not be copied wholesale |
| ART | Independent RAW editor derived from RawTherapee, with a reworked pipeline and local-edit/masking features | Useful RAW algorithms and processing workflow ideas; demonstrates sustainable reuse of established RAW foundations | Not a direct reference for graph-wide GPU residency; evaluate individual algorithms and contracts rather than importing its whole pipeline |

## Findings from source inspection

### RawTherapee

- The tile calculator derives tile dimensions, overlap and step sizes. Overlap is retained around tile boundaries to support neighborhood algorithms.
- Wavelet processing iterates tiles using OpenMP dynamic scheduling and nested parallelism.
- Thread counts are limited according to tile count, tile size and estimated memory pressure. This avoids multiplying large per-thread workspaces without bound.
- The important lesson is that tile size, halo, workspace size and concurrency are one scheduling problem.

### darktable

- The pixelpipe is composed of processing modules with explicit input/output ROI contracts.
- CPU implementations use OpenMP; GPU-capable modules expose OpenCL paths.
- The engine estimates CPU/GPU workload and can prefer CPU when GPU execution would cause excessive tiling or memory pressure.
- OpenCL failures and GPU allocation errors trigger CPU fallback and pipeline restart.
- Tiling documentation explicitly warns that tiling can be significantly slower and is not possible for every algorithm.
- The important lesson is to make fallback and backend choice first-class, measurable decisions. A GPU path is not automatically the fastest path.

### vkdt

- The processing graph supports arbitrary numbers of inputs and outputs and is topologically sorted into a GPU execution schedule.
- Graph connectors describe buffer/image layouts and offsets. Temporary resources record their last consumer in topological order.
- A suballocator reuses transient memory after the last consumer, while protected/persistent resources are retained.
- GPU allocations are grouped into memory arenas; the allocator tracks free and used ranges.
- Cache outputs can be retained across runs so unchanged upstream work need not be recomputed.
- Objects referenced by submitted GPU work are released only after the corresponding timeline-semaphore value completes.
- The important lesson is to combine graph liveness, allocation, cache policy and GPU completion tracking. A CPU-side last-use index alone is not sufficient for safe physical reuse.

### ART

- ART originated as a RawTherapee fork but has significantly restructured its user interface and processing pipeline.
- It retains and extends mature RAW foundations such as demosaicing algorithms while evolving its own processing workflow.
- The important lesson is selective reuse: proven algorithms can be valuable independently of the original engine's architecture.

## Decisions for NewDay

1. Keep the existing deterministic DAG, ROI propagation, tile halo, CPU reference path, cancellation and cache identity as authoritative.
2. Adopt vkdt's graph-liveness model: every graph value has an explicit lifetime; physical GPU memory may be reused only after all graph consumers, cache pins and submitted GPU work are complete.
3. Adopt darktable's backend selection principle: compare estimated CPU cost, GPU cost, transfer cost, workspace memory and expected tiling before choosing a backend.
4. Adopt RawTherapee's memory-aware tile scheduling: bound concurrency based on per-tile workspace, not only CPU core count.
5. Keep GPU operations out-of-place by default. Explicit input/output handles prevent accidental mutation of shared fan-out values; in-place execution requires proven unique ownership.
6. Treat readback as an explicit graph boundary. Adjacent GPU passes must consume resident GPU resources without CPU round-trips.
7. Add device-generation-aware resource handles and defer destruction until the last GPU submission using a resource has completed.
8. Keep persistent cache resources separate from transient allocations. Cache pins must prevent transient aliasing.
9. Add CPU/GPU parity tests and per-stage timing before enabling an operation for automatic GPU selection.

## Implementation order

- [x] Compile a deterministic CPU/GPU graph plan with ROI and logical resource lifetimes.
- [ ] Add explicit multi-buffer GPU dispatch with distinct input and output handles.
- [ ] Connect graph passes to typed operation descriptors and actual dispatch.
- [ ] Add device-side transient allocator with last-consumer retirement and completion tracking.
- [ ] Add GPU-resident cache with pinning and invalidation.
- [ ] Add memory-budget-aware CPU/GPU selection and tile fallback.
- [ ] Add device-loss recovery and end-to-end performance benchmarks.

## Upstream references

- RawTherapee: https://github.com/RawTherapee/RawTherapee
- RawTherapee tile calculation: https://github.com/RawTherapee/RawTherapee/blob/dev/rtengine/FTblockDN.cc
- RawTherapee wavelet processing: https://github.com/RawTherapee/RawTherapee/blob/dev/rtengine/ipwavelet.cc
- darktable Pixelpipe architecture: https://github.com/darktable-org/darktable/blob/master/dev-doc/pixelpipe_architecture.md
- darktable memory/performance: https://darktable-org.github.io/dtdocs/en/special-topics/mem-performance/
- darktable module API: https://github.com/darktable-org/darktable/blob/master/dev-doc/IOP_Module_API.md
- vkdt graph design: https://github.com/hanatos/vkdt/blob/master/src/pipe/readme.md
- vkdt graph scheduler: https://github.com/hanatos/vkdt/blob/master/src/pipe/graph.h
- vkdt resource allocation: https://github.com/hanatos/vkdt/blob/master/src/pipe/graph-run-nodes-allocate.h
- vkdt cache and deferred resource release: https://github.com/hanatos/vkdt/blob/master/src/pipe/graph-run-cache.h
- ART project: https://github.com/artraweditor/ART

## Reuse and licensing

The user has approved use of third-party code under its applicable licenses. That approval does not remove obligations to preserve copyright notices, license texts, attribution, source-offer or copyleft requirements where applicable. Before importing a source file or algorithm, record its exact upstream path, revision, license and modifications. Prefer adapting a narrow, well-understood component over copying a large subsystem with incompatible assumptions.
