# RAW pipeline contract

## Required stages

1. Container parsing and metadata extraction.
2. Sensor sample unpacking with original bit depth and decoder provenance.
3. Black/white level normalization, preserving per-channel/per-row/per-tile metadata where present.
4. Sensor-domain corrections (masked pixels, bad pixels, linearization and camera-specific corrections as applicable).
5. Demosaic selected by CFA and quality tier (current CPU reference: bilinear Bayer only).
6. Camera white balance in the correct sensor/channel domain.
7. Camera characterization (DCP or validated matrix/profile path).
8. Conversion into the declared scene-linear working space.
9. Shared image graph for exposure, tone, color, local adjustments and output rendering.

Do not apply display gamma, creative tone curves or output ICC conversion to sensor samples. Do not silently clamp highlights during normalization.

## Decoder integration

`rawler` 0.8.0 is integrated behind the optional `rawler-decoder` Cargo feature. The adapter calls `decode_file` and intentionally does not call `apply_scaling` or `develop`: integer sensor samples and level metadata are passed to NewDay's RAW contract separately. The dependency is LGPL-2.1 and requires Rust 1.89; see `docs/THIRD_PARTY.md`.

Rawler's published camera support lists the Nikon D850 for 12-bit and 14-bit NEF. This is upstream support information, not validation of NewDay's adapter. No real D850 NEF fixture has yet been decoded in this repository.

## Adapter coverage and known limits

The adapter currently transfers integer sample buffers, dimensions, Rawler's decoded-container bit-depth field, component count, make/model, repeating CFA, black/white level maps, camera white balance (when valid), the XYZ-to-camera matrix, per-illuminant camera color matrices, active/crop/masked areas and orientation.

Implementation details:

- For a single-plane mosaic, Rawler's RGBE plane black/white levels are expanded into a repeating spatial map using the CFA pattern and the least-common-multiple of spatial/CFA periods. This preserves per-color levels without changing the one-sample-per-pixel buffer.

Known limitations are explicit:

- Float DNG buffers return `UnsupportedSampleFormat`; they are not coerced to integers.
- CFA colors other than red, green (including Fuji green) and blue are represented as `Extra`; richer sensor color labels are not yet retained.
- DNG profile/tag data (including profile hue/sat maps, look tables and calibration metadata) are not yet preserved. Per-illuminant color matrices are retained as illuminant-code plus flattened coefficients; matrix interpolation and complete DCP interpretation are not yet implemented. The transferred XYZ-to-camera matrix is not a substitute for complete DCP support.
- The adapter does not yet expose decoder warnings or a verified statement about optical-black margin inclusion/cropping semantics.

The core validates dimensions, bit depth, interleaved sample count, repeating CFA geometry, spatial black/white level maps, white-balance values, active/recommended areas and masked sensor areas. Level maps retain their own repeating width, height and component count. The core also provides an unclipped black-subtracted/white-normalized float conversion.

## Nikon D850 validation matrix

An opt-in fixture validator is provided:

`scripts/validate-d850-fixtures.ps1`

It downloads the eight public D850 NEF samples indexed by raw.pixls.us, records byte sizes and SHA-256 hashes in a local CSV manifest, then runs the ignored integration test with the optional Rawler adapter. The test verifies camera identity, 12/14-bit sample depth, CFA presence, unpacked sample count/range, metadata validation and finite unclipped normalization.

Run it from a PowerShell terminal with Rust 1.89+ and network access. The files are stored under the system temporary directory and are not added to Git. The archive describes these D850 originals as CC0; retain the generated source/hash manifest and re-check each item's archive metadata before redistributing fixtures.

The harness has completed successfully against all eight downloaded samples on Windows CI. Rawler reports a 16-bit decoded output container for these compressed and uncompressed files; this field must not be interpreted as the sensor's nominal 12/14-bit precision. The observed black/white levels are 100/3880 for the 12-bit variants and 400/15520 for the 14-bit variants.



A fixture corpus should cover, where legally available:

- 12-bit and 14-bit NEF;
- uncompressed and lossless-compressed variants;
- high-ISO and low-ISO scenes;
- saturated highlights and deep shadows;
- neutral/color chart and fine repeating detail;
- embedded preview and EXIF metadata.

Compare sensor metadata and unpacked sample statistics separately from rendered RGB. Then compare demosaic, white balance, camera profile, tone curve and output transform independently. The in-camera JPEG is a useful appearance reference, not a linear sensor ground truth.

CC0 D850 NEF samples are listed by the raw.pixls.us archive and can be used as candidate fixtures. Fixture files should remain outside Git history; record source URL, CC0 provenance and SHA-256, then fetch and verify them in a dedicated fixture-validation workflow or local test setup.

## Current implementation status

Implemented: RAW decoder trait; optional rawler 0.8.0 adapter; repeating CFA model; spatial/component level maps; sensor areas/orientation; sample layout and validation tests; unclipped sensor normalization.

Implemented demosaic baseline: conservative bilinear interpolation for standard 2×2 Bayer phase arrangements, after unclipped black/white normalization. It does not apply white balance, camera matrices, tone mapping or clipping. It is not an edge-aware quality algorithm.

Not implemented: float DNG support; complete CFA color labels; DNG tag/DCP profile preservation; camera-matrix interpolation; X-Trans/other CFA demosaic; rendered RAW pipeline; priority-aware tile scheduler.
