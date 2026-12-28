# Roadmap

Updated 2026-12-28. PR #8 graph-planning and resident-dispatch primitives are merged in `main` at `2cfbc8a`. The strict unary chain runner is being validated on `work/gpu-chain-executor-v1`; keep its milestone unchecked until full CI passes.

## Core foundation

- [x] Establish Rust workspace and core crate.
- [x] Define RAW sensor/decoder boundary and metadata validation.
- [x] Define explicit linear/encoded sRGB types and transfer functions.
- [x] Define deterministic DAG ordering, descendant invalidation and cache identity.
- [x] Add Windows CI for formatting, tests and Clippy.
- [x] Add optional Rawler decoder adapter and real Nikon D850 fixture coverage.
- [x] Add optional raster decoding and Little CMS ICC adapter.
- [x] Add bilinear and Malvar-He-Cutler Bayer demosaic; optional isolated RCD adapter.
- [x] Add deterministic ROI tile planning, backward ROI propagation and halo correctness coverage.
- [x] Add bounded CPU tile cache and priority-aware CPU scheduler with cancellation.
- [x] Add graph-node CPU tile execution.

## GPU engine

- [x] Define backend-neutral GPU adapter, capability, buffer-layout, allocation and readback contracts.
- [x] Add optional wgpu 31.0.1 backend and RGBA32F exposure compute kernel with CPU parity coverage.
- [x] Add low-level GPU-resident RGBA32F tile ownership, repeated in-place exposure dispatch and explicit readback.
- [x] Define typed graph GPU operation registry and fingerprint-checked per-node parameter contract (PR #8 merged).
- [x] Compile requested processing subgraphs into deterministic CPU/GPU schedules with explicit transfer boundaries and logical resource lifetimes (PR #8 merged; planner only).
- [x] Add low-level out-of-place RGBA32F dispatch and sequential resident output primitives (PR #8 merged; not yet a general graph executor).
- [ ] Execute a validated unary RGBA32F graph chain entirely on GPU without intermediate host readback (implementation on `work/gpu-chain-executor-v1`, CI pending).
- [ ] Add GPU-resident intermediate cache, fan-out and consumer-lifetime tracking.
- [ ] Add global VRAM budget, safe eviction and cancellation-safe retirement.
- [ ] Add device-loss recovery and deterministic CPU fallback.
- [ ] Expand GPU operator coverage after shared CPU/GPU parity fixtures are established.
- [ ] Measure full-pipeline latency, transfer volume, peak VRAM and CPU/GPU utilization.

## Image quality and application

- [ ] Complete DNG/DCP profile interpretation and dual-illuminant interpolation.
- [ ] Add transform caching and broader ICC profile support.
- [ ] Add additional high-quality Bayer and X-Trans demosaic methods.
- [ ] Implement non-destructive document/history persistence.
- [ ] Implement preview, viewport and export render requests.
- [ ] Select and implement native Windows shell, editor UI, export queue and MSI packaging.
