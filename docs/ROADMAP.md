# Roadmap

Updated 2026-12-28. PR #14 is merged at `f3e9d07272a07ed45b6ae563d73309c9dc5bcdeb`.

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
- [x] Define typed graph GPU operation registry and fingerprint-checked per-node parameter contract (PR #8).
- [x] Compile requested processing subgraphs into deterministic CPU/GPU schedules with explicit transfer boundaries and logical resource lifetimes (PR #8; planner only).
- [x] Add low-level out-of-place RGBA32F dispatch and sequential resident output primitives (PR #8).
- [x] Execute a validated unary RGBA32F graph chain entirely on GPU without intermediate host readback (PR #9; strict single-source, zero-halo scope).
- [ ] Add GPU-resident intermediate cache and general graph fan-out; keep it disabled until device generation, cancellation and multi-branch parity gates pass.
- [ ] Add global VRAM budget, safe eviction and cancellation-safe retirement.
- [ ] Add device-loss recovery and deterministic CPU fallback.
- [ ] Expand GPU operator coverage after shared CPU/GPU parity fixtures are established.
- [ ] Measure full-pipeline latency, transfer volume, peak VRAM and CPU/GPU utilization.

## GPU allocation and retirement milestones

- [x] Remove infallible handle cloning and serialize handle creation against final-owner retirement (PR #11).
- [x] Pin both input and output allocations before out-of-place dispatch and retain the leases until the accepted submission is recorded on both resources (PR #12).
- [x] Add durable recovery for an accepted submission if registration itself fails despite its leases (PR #13).
- [x] Add a device-owned asynchronous retirement queue with explicit tickets, out-of-order completion and safe final-owner fallback (PR #14).
- [ ] Merge and verify PR #16's owner-generation token and complete stale-handle/device-loss invalidation; its corrected CI is running on head `24c0e0547afc6f627609cbe3eb1f9e48f01c3bd1`.
- [ ] Keep fan-out disabled until stale-handle submission rejection, cancellation-safe resource retention and multi-branch parity are verified.
- [ ] Add cancellation-safe alias/output-retention tests and multi-branch parity before fan-out.

## Image quality and application

- [ ] Complete DNG/DCP profile interpretation and dual-illuminant interpolation.
- [ ] Add transform caching and broader ICC profile support.
- [ ] Add additional high-quality Bayer and X-Trans demosaic methods.
- [ ] Implement non-destructive document/history persistence.
- [ ] Implement preview, viewport and export render requests.
- [ ] Select and implement native Windows shell, editor UI, export queue and MSI packaging.
