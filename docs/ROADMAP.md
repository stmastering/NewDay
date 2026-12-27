# Roadmap

Updated 2026-12-27. Status is based on files currently present in this repository.

## Foundation (in progress)

- [x] Establish Rust workspace and core crate.
- [x] Define RAW sensor/decoder boundary and metadata validation.
- [x] Define explicit linear/encoded sRGB types and transfer functions.
- [x] Define deterministic DAG ordering, descendant invalidation and cache identity.
- [x] Add Windows CI workflow for format, test and clippy checks.
- [ ] Obtain and license a Nikon D850 NEF fixture corpus.
- [x] Run the first Windows CI workflow; format, tests and Clippy passed.

## Image engine

- [ ] Implement raster IO and metadata/orientation handling.
- [x] Add optional rawler 0.8.0 (LGPL-2.1) decoder adapter preserving sensor samples and metadata.
- [ ] Validate decoder metadata and image output against licensed D850 NEF fixtures.
- [x] Implement unclipped black-subtracted/white-normalized sensor sample conversion.
- [ ] Implement CFA-aware demosaic.
- [ ] Add camera characterization and DCP support.
- [ ] Implement ICC transforms through Little CMS.
- [x] Add scene-linear RGB float buffer and unclamped exposure reference operation.
- [x] Add deterministic ROI tile planning with clipped operation halos.
- [x] Add graph-level backward ROI propagation for same-scale, spatially aligned nodes.
- [ ] Add bounded CPU tile scheduler/cache storage.
- [ ] Add wgpu backend and CPU/GPU parity tests.

## Application

- [ ] Document and select native Windows shell.
- [ ] Implement non-destructive document/history persistence.
- [ ] Implement preview, viewport and export render requests.
- [ ] Add editor UI, library, export queue and MSI packaging.
