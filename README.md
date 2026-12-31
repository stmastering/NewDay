# NewDay

NewDay is a native Windows-first, non-destructive photo editor. The engineering priority is a trustworthy image pipeline: RAW sensor decoding, explicit color management, and an incremental processing graph.

## Engineering status

The Rust core includes:
- optional Rawler 0.8.0 integer RAW decoding, with eight public Nikon D850 NEF fixtures validated in Windows CI;
- bilinear and Malvar-He-Cutler Bayer demosaic reference modes;
- an optional Little CMS RGB-float ICC adapter, graph-facing tile node and explicit linear-sRGB working profile;
- optional JPEG/PNG/TIFF/WebP raster decoding that preserves supported pixel precision, alpha and embedded metadata, with explicit embedded-ICC-to-linear-sRGB conversion;
- scene-linear CPU image primitives, a deterministic DAG/ROI planner and bounded tile cache.

These are engine foundations, not a finished editor. Raster writing/ICC embedding, transform caching, grayscale/CMYK color transforms, complete DCP interpretation, edge-aware/X-Trans demosaic, GPU rendering, document/history, desktop UI and export are still in development.

## Architecture direction

- **Rust workspace** for the image engine and application core.
- **RAW boundary** separates sensor decoding and metadata from demosaic/develop operations.
- **Linear-light scene-referred working data** with explicit color-space and transfer-function boundaries.
- **Typed processing DAG** with deterministic node fingerprints, dependency invalidation, ROI-aware cache identity and render quality tiers.
- **GPU backend** behind a capability-driven interface; CPU reference behavior remains authoritative for correctness.
- **ICC transforms** are delegated to Little CMS at an explicit adapter boundary; no implicit gamma, clipping or profile conversion is permitted.

See [Architecture](docs/ARCHITECTURE.md), [Research](docs/ARCHITECTURE_RESEARCH.md), [RAW pipeline](docs/RAW_PIPELINE.md), [Raster I/O](docs/RASTER_IO.md), [Color management](docs/COLOR_MANAGEMENT.md) and [third-party notices](docs/THIRD_PARTY.md).

## Optional build features

The default build stays lightweight. Enable a component only when needed:

| Feature | Purpose |
| --- | --- |
| `rawler-decoder` | RAW sensor decoding through Rawler (LGPL-2.1). |
| `dng-color` | Guarded three-plane DNG ColorMatrix and AnalogBalance adapter through `rawcolor` (MIT OR Apache-2.0). ForwardMatrix, CameraCalibration and four-plane profiles are rejected pending complete reference validation. |
| `icc-lcms2` | RGB-float ICC transforms and a linear-sRGB working profile through Little CMS (MIT). |
| `raster-image` | JPEG, PNG, TIFF and WebP decoding through image-rs (MIT OR Apache-2.0). Combine with `icc-lcms2` for explicit raster ICC-to-linear-sRGB conversion. |

The project targets Rust 1.89 or newer.

## Build and test

```sh
cargo test --workspace --all-targets
cargo test --workspace --all-targets --all-features
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
```

For optional real-camera testing, run `scripts/validate-d850-fixtures.ps1` in PowerShell. It downloads public CC0 Nikon D850 NEF samples to a temporary directory, records SHA-256 hashes, and runs the ignored fixture integration test. The eight-sample validation has passed on Windows CI.

The Windows desktop shell and installer remain deferred until the image-engine contracts are established and tested.


## Target camera ecosystem

NewDay's supported-camera priority is limited to **Canon, Nikon and Sony**. The primary native RAW families are Canon CR2/CR3 (and legacy CRW where feasible), Nikon NEF/NRW, and Sony ARW/SR2/SRF. Exact support is model- and compression-mode-specific and must be demonstrated by real-file fixtures; a brand name alone is not a compatibility guarantee.

Ricoh GR III DNG is retained only as a generic DNG-container/profile-parser smoke fixture. It is not a target camera, does not establish Canon/Nikon/Sony compatibility, and must not be used as the camera-characterization acceptance test. Camera-specific acceptance must use native Canon, Nikon and Sony RAW samples, with separate DNG fixtures only where DNG parsing itself is under test.


## Target-camera RAW validation

The supported-camera priority is Canon, Nikon and Sony. Run the manually triggered native RAW fixture suite on Windows with:

```powershell
./scripts/validate-target-camera-fixtures.ps1
./scripts/validate-d850-fixtures.ps1
./scripts/validate-dng-fixture.ps1
```

The first suite verifies pinned CC0 Canon CR3/CR2/CRW, Nikon Z6III NEF and Sony a7 III ARW samples. The second retains broader Nikon D850 compression-mode coverage. The third is a generic DNG parser smoke test only; Ricoh is not a target camera. External downloads are intentionally excluded from required PR CI.
