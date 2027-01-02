# Third-party components and model provenance

This file is the dependency decision register. A component listed as a candidate is
not yet integrated or redistributed by NewDay.

## Project policy

NewDay is currently intended to be non-commercial. This does not waive copyright or
license obligations. Before adding code, data, model weights or other assets, record:

- exact upstream project, version and immutable source revision;
- SPDX license identifier and the exact license text;
- whether the component is linked, dynamically loaded, modified or copied;
- source-offer, notice, attribution and redistribution obligations;
- model/data terms separately from the software license;
- Windows build status and transitive dependency licenses.

Do not infer model-weight terms from the source-code license. Do not copy assets with
unclear provenance. Keep upstream changes isolated behind narrow adapters.

## Evaluated components

| Component | Version | License | Status / constraint |
|---|---:|---|---|
| rawler | 0.8.0 | LGPL-2.1 | Integrated as optional `rawler-decoder` feature. Rust MSRV 1.89. Adapter accepts integer sample buffers and preserves CFA, levels, orientation, camera matrices and typed DNG tags; eight public Nikon D850 NEF fixtures pass on Windows CI. |
| rawcolor | 0.1.1 | MIT OR Apache-2.0 | Integrated behind optional `dng-color`; zero runtime dependencies. Current adapter is limited to three-plane ColorMatrix/AnalogBalance and dual-illuminant interpolation. ForwardMatrix, CameraCalibration and four-plane/ReductionMatrix profiles are explicitly rejected pending complete DNG reference validation. |
| RCD-Demosaicing | 2.3 / upstream commit `0aa9d6e234f55adb0abf55a82be371ad32dbc60d` | GPL-3.0-only | Integrated as optional `rawtherapee-rcd` feature through an isolated C/Rust adapter. Adapted from Luis Sanz Rodríguez's `rcd_demosaicing.c`; full upstream license and source provenance are in `crates/newday-rcd`. Uses float scene-linear samples, preserves the measured CFA photosite samples, and uses bilinear pixels at the 4-pixel boundary. Current RCD dispatch is deliberately limited to RGGB input; other Bayer phases use the core bilinear implementation. |
| LibRaw | 0.22.3 (source commit `cf02d66eb5c19d4e46df7aee0582e47a4918509a`) | LGPL-2.1 OR CDDL-1.0 | Diagnostic-only Windows metadata comparer (`raw-identify -v`) built from the upstream Visual Studio solution. No NewDay runtime dependency, linking, redistribution or image rendering; workflow source/tool remains temporary. |
| `lcms2` Rust wrapper + Little CMS (`lcms2-sys`) | `lcms2` 6.3.0 / `lcms2-sys` 4.2.0 / LCMS 2.19.1 | MIT | Integrated behind optional `icc-lcms2`; context-owned RGB float ICC transforms, four rendering intents, RGB profile validation, transactional in-place writes, out-of-place graph-tile transforms and an LCMS-generated linear-sRGB working profile. The optional `color_pipeline` module now exposes explicit sRGB transfer conversion and an ICC transform wrapper. Raster conversion uses the embedded RGB profile when available; transform caching, black-point compensation and grayscale/CMYK profile transforms remain pending. Windows can build bundled LCMS when pkg-config is unavailable. |
| image-rs | 0.25.10 | MIT OR Apache-2.0 | Integrated behind optional `raster-image`; JPEG/PNG/TIFF/WebP decoding, typed 8/16-bit and float pixel buffers, alpha preservation, ICC/EXIF/XMP/IPTC metadata and stored orientation. No implicit profile conversion or orientation mutation. |
| wgpu | To be pinned | MIT OR Apache-2.0 | Candidate GPU abstraction after CPU reference behavior and parity tests exist. |

## Model and profile assets

No external neural model, model weights, DCP camera profile, ICC profile or sample
photograph has been bundled yet. Each future asset needs its own provenance record,
including upstream URL, version/hash, license/terms and redistribution status.
Camera DCP profiles and monitor/output ICC profiles must not be conflated.

## Decision rule

Prefer correctness, reproducibility, supported camera coverage and maintainability
over minimizing dependency count. A copyleft dependency is acceptable for this
non-commercial project if its obligations can be met and documented.


## Native RAW test fixtures

The opt-in target-camera fixture suite uses CC0 1.0 sample files distributed by tellodaniel/revelraw-sample-raw-files (release v1), with SHA-256 values pinned in scripts/validate-target-camera-fixtures.ps1: Canon EOS R CR3, Canon EOS 5D Mark IV CR2, Canon EOS D60 CRW, Nikon Z6III NEF and Sony a7 III ARW. The repository README identifies these sample photographs as CC0 1.0. Re-check the upstream license statement and embedded metadata before any redistribution. These files are downloaded into the runner temp directory and are not committed to NewDay's Git history.


## Reference-only source: Adobe DNG SDK

The Adobe DNG SDK source was consulted as an algorithmic reference for the DNG ColorMatrix path, specifically nominal `CalibrationIlluminant` temperature mapping, `NormalizeColorMatrix` (PCS D50 scale guard and four-decimal rounding), and reciprocal-temperature interpolation. NewDay does not link to, bundle, or redistribute the Adobe SDK, its binaries, or copied source files. The Rust implementation and scalar reference tests were written independently from the documented/source-observed behavior.

Reference locations:
- `source/dng_camera_profile.cpp`: `IlluminantToTemperature` and `NormalizeColorMatrix`.
- `source/dng_color_spec.cpp`: `FindXYZtoCamera` reciprocal-temperature interpolation.
- Public SDK availability and licensing information: https://www.adobe.com/support/downloads/dng/dng_sdk.html

This is a reference-only provenance note, not a third-party runtime dependency. Reassess the current official SDK version and license terms before any future code or binary reuse.


### Adobe DNG SDK — temporary binary reference (2026-12-31)

The official Adobe DNG SDK 1.7.1 build 2835 archive was downloaded from Adobe's versioned endpoint for isolated Windows CI reference testing. Archive SHA-256: `4bd01a0346ab1cd41f971e644b94a94e4119311a7a7dea5568e3a258526294f3`. Adobe's included `LICENSE.txt` grants a non-exclusive, worldwide, royalty-free license to use, reproduce and prepare derivative works, subject to retaining copyright/other notices; commercial product distribution carries an indemnification clause. The included `DNG_ReadMe.txt` documents the Windows `Validate Release` configuration and Visual Studio/Clang requirements.

This is not a NewDay dependency. The SDK is downloaded and built only in the ephemeral Actions runner; no SDK source, binary or derived SDK component is committed, linked into NewDay, or redistributed. Only a short-lived audit text artifact (archive hash, license/build metadata and validator output) is retained. The official binary comparison was subsequently completed in isolated Windows CI run `53007354789`: Adobe DNG SDK 1.7.1 build 2835 executed its own `SetWhiteXY` / `FindXYZtoCamera` interpolation at 5000 K, and all nine coefficients matched the NewDay reference with maximum absolute delta `2.22e-16`. This completed the narrow three-plane ColorMatrix interpolation check; it does not establish full DNG/DCP conformance. See the later validation record in `docs/COLOR_MANAGEMENT.md`.
