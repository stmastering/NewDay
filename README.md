# NewDay

NewDay is a native Windows-first, non-destructive photo editor. The engineering priority is a trustworthy image pipeline: RAW sensor decoding, explicit color management, and an incremental processing graph.

## Engineering status

The Rust core includes:
- optional Rawler 0.8.0 integer RAW decoding, with eight public Nikon D850 NEF fixtures validated in Windows CI;
- bilinear and Malvar-He-Cutler Bayer demosaic modes, plus optional RCD through a separately licensed crate;
- typed DNG profile metadata and an optional guarded three-plane ColorMatrix/AnalogBalance adapter, with Adobe DNG SDK binary interpolation parity for the validated 5000 K case;
- an opt-in `raw-develop` CPU path for three-plane DNG Bayer files: pre-demosaic camera white balance, Bilinear/MHC/optional RCD, camera-to-working-space conversion and scene-linear exposure;
- an opt-in `native-raw-develop` path using guarded Rawler camera-database Standard A/D65 profile pairs for supported three-plane Bayer inputs; it is experimental and does not imply universal camera-model or compression-mode coverage;
- a post-demosaic geometry stage wired into both DNG and native develop paths: ActiveArea, DNG DefaultCrop tags 50719/50720, decoder RecommendedCrop, MaskedAreas metadata, all eight EXIF orientations and output-to-sensor coordinate mapping;
- a priority-aware CPU worker scheduler with cooperative cancellation, ROI-aware graph tile execution and a bounded CPU tile cache;
- a strict unary RGBA32F GPU execution path and GPU resource-lifetime infrastructure; general graph-wide GPU execution/fan-out is not implemented;
- an optional Little CMS RGB-float ICC adapter, graph-facing tile node and explicit linear-sRGB working profile;
- optional JPEG/PNG/TIFF/WebP raster decoding that preserves supported pixel precision, alpha and embedded metadata, with explicit embedded-ICC-to-linear-sRGB conversion;
- scene-linear CPU image primitives, a deterministic DAG/ROI planner and bounded tile cache.

These are engine foundations, not a finished editor. The native proprietary-RAW profile path is opt-in and experimental: it currently accepts only three-plane Bayer inputs with a validated Rawler camera-database Standard A/D65 matrix pair. Metadata comparison with LibRaw is not rendered-color validation; full-resolution neutral/chart golden tests and model/compression-specific coverage remain outstanding. Geometry has synthetic tests and an end-to-end DNG crop regression, but no real-camera full-resolution geometry golden suite has passed. Raster writing/export and output ICC embedding, display/tone transform, transform caching, grayscale/CMYK color transforms, complete DCP interpretation, edge-aware/X-Trans demosaic, general graph-wide GPU rendering, document/history, desktop UI and installer remain outstanding.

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
| `raw-develop` | Composes `rawler-decoder` + `dng-color` into an unclipped scene-linear DNG Bayer develop path with As Shot/CCT-Duv white balance, geometry and working-space conversion. |
| `native-raw-develop` | Opt-in experimental native RAW develop using validated Rawler Standard A/D65 camera-database matrix pairs for supported three-plane Bayer inputs. |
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
