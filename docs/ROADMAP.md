# Roadmap

Updated 2026-12-27. Status is based on files currently present in this repository.

## Foundation (in progress)

- [x] Establish Rust workspace and core crate.
- [x] Define RAW sensor/decoder boundary and metadata validation.
- [x] Define explicit linear/encoded sRGB types and transfer functions.
- [x] Define deterministic DAG ordering, descendant invalidation and cache identity.
- [x] Add Windows CI workflow for format, test and clippy checks.
- [ ] Obtain and license a Nikon D850 NEF fixture corpus.
- [ ] Run the first CI workflow and resolve any failures.

## Image engine

- [ ] Implement raster IO and metadata/orientation handling.
- [ ] Integrate one RAW decoder behind the adapter; compare rawler and LibRaw on D850 fixtures.
- [ ] Implement CFA-aware demosaic and sensor normalization.
- [ ] Add camera characterization and DCP support.
- [ ] Implement ICC transforms through Little CMS.
- [ ] Add scene-linear image buffer and pixel-format contracts.
- [ ] Add ROI propagation and operation-specific halo contracts.
- [ ] Add bounded CPU tile scheduler and cache storage.
- [ ] Add wgpu backend and CPU/GPU parity tests.

## Application

- [ ] Document and select native Windows shell.
- [ ] Implement non-destructive document/history persistence.
- [ ] Implement preview, viewport and export render requests.
- [ ] Add editor UI, library, export queue and MSI packaging.
