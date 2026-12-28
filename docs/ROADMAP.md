# Roadmap

Updated 2026-12-27. Status is based on files currently present in this repository.

## Foundation (in progress)

- [x] Establish Rust workspace and core crate.
- [x] Define RAW sensor/decoder boundary and metadata validation.
- [x] Define explicit linear/encoded sRGB types and transfer functions.
- [x] Define deterministic DAG ordering, descendant invalidation and cache identity.
- [x] Add Windows CI workflow for format, test and clippy checks.
- [x] Add optional rawler 0.8.0 integer-sample decoder adapter (LGPL-2.1).
- [x] Add an opt-in script and integration test to download, checksum and validate the public Nikon D850 NEF corpus.
- [x] Add a scheduled and manually triggerable Windows workflow for real D850 fixture validation.
- [x] Execute the D850 fixture validator against all eight public D850 NEF samples; record decoder results in CI logs.
- [x] Configure Windows CI to run formatting, all-feature tests and Clippy.

## Image engine

- [x] Add optional JPEG/PNG/TIFF/WebP raster decoding with preserved 8/16-bit and float pixel types, alpha, ICC/EXIF/XMP/IPTC metadata and non-destructive EXIF orientation.
- [x] Preserve integer RAW samples and supported metadata through the rawler adapter.
- [x] Validate adapter metadata and sample buffers against real D850 NEF variants (eight fixtures; Rawler reports a 16-bit output container for all tested modes).
- [x] Implement unclipped black-subtracted/white-normalized sensor sample conversion.
- [x] Preserve Rawler per-illuminant camera color matrices in RAW metadata.
- [x] Preserve Rawler-exposed DNG/TIFF tags as typed, deterministically ordered metadata.
- [ ] Interpret DNG profile hue/sat maps, look tables and calibration metadata for DCP processing.
- [ ] Implement dual-illuminant camera-matrix interpolation and complete DCP interpretation.
- [ ] Support float DNG buffers and richer CFA sensor color labels.
- [x] Implement conservative bilinear demosaic for all four standard Bayer phases.
- [x] Implement Malvar-He-Cutler 5×5 linear Bayer demosaic for all four standard Bayer phases, with bilinear border fallback.
- [ ] Add edge-aware/AHD Bayer demosaic and X-Trans support.
- [ ] Add camera characterization and DCP support.
- [x] Integrate an optional Little CMS RGB-float ICC adapter and graph-facing tile node with profile validation and four rendering intents.
- [x] Define an initial scene-linear sRGB working profile and explicit RGB/RGBA raster-to-linear-sRGB conversion through Little CMS.
- [ ] Add transform-cache keys, black-point compensation/adaptation policy, and grayscale/CMYK profile transforms.
- [x] Add scene-linear RGB float buffer and unclamped exposure reference operation.
- [x] Add deterministic ROI tile planning with clipped operation halos.
- [x] Add graph-level backward ROI propagation for same-scale, spatially aligned nodes.
- [x] Add bounded byte-budgeted LRU tile cache for CPU tiles.
- [x] Add priority-aware CPU worker scheduler with cooperative cancellation, FIFO ordering within priority, panic isolation and task-owned in-flight resource lifetimes.
- [x] Define backend-neutral GPU adapter, capability, buffer-layout, allocation and readback contracts.
- [x] Add an optional wgpu backend with explicit buffer uploads/readbacks and an RGBA32F exposure compute kernel with CPU parity coverage; Windows GPU-feature CI passes.
- [x] Define a backend-neutral compute-dispatch contract for RGBA32F exposure.
- [x] Add an operation-level CPU/GPU exposure executor for packed RGBA32F images, with explicit transfers and transactional host readback.
- [x] Add graph-node CPU tile execution using backward ROI propagation, clipped tile planning, the priority scheduler and the bounded tile cache.
- [x] Add explicit GPU-resident RGBA32F tile ownership with repeated in-place dispatch and readback only at a CPU boundary.
- [ ] Extend graph operator dispatch so GPU-capable operations execute directly on resident graph intermediates without host round trips.

## Application

- [ ] Document and select native Windows shell.
- [ ] Implement non-destructive document/history persistence.
- [ ] Implement preview, viewport and export render requests.
- [ ] Add editor UI, library, export queue and MSI packaging.
