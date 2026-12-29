# RAW pipeline contract

## Required stages

1. Container parsing and metadata extraction.
2. Sensor sample unpacking with original bit depth and decoder provenance.
3. Black/white level normalization, preserving per-channel/per-row/per-tile metadata where present.
4. Sensor-domain corrections (masked pixels, bad pixels, linearization and camera-specific corrections as applicable).
5. Demosaic selected by CFA and quality tier (CPU modes: bilinear Bayer, Malvar-He-Cutler 5×5 Bayer, and optional RCD Bayer).
6. Camera white balance in the correct sensor/channel domain.
7. Camera characterization (DCP or validated matrix/profile path).
8. Conversion into the declared scene-linear working space.
9. Shared image graph for exposure, tone, color, local adjustments and output rendering.

Do not apply display gamma, creative tone curves or output ICC conversion to sensor samples. Do not silently clamp highlights during normalization.

## Decoder integration

`rawler` 0.8.0 is integrated behind the optional `rawler-decoder` Cargo feature. The adapter calls `decode_file` and intentionally does not call `apply_scaling` or `develop`: integer sensor samples and level metadata are passed to NewDay's RAW contract separately. The dependency is LGPL-2.1 and requires Rust 1.89; see `docs/THIRD_PARTY.md`.

Rawler's published camera support lists the Nikon D850 for 12-bit and 14-bit NEF. NewDay's adapter has also been exercised against eight public D850 NEF samples across compressed, lossless, lossy and uncompressed variants.

## Adapter coverage and known limits

The adapter currently transfers integer sample buffers, dimensions, Rawler's decoded-container bit-depth field, component count, make/model, repeating CFA, black/white level maps, camera white balance (when valid), the XYZ-to-camera matrix, per-illuminant camera color matrices, active/crop/masked areas and orientation.

Implementation details:

- For a single-plane mosaic, Rawler's RGBE plane black/white levels are expanded into a repeating spatial map using the CFA pattern and the least-common-multiple of spatial/CFA periods. This preserves per-color levels without changing the one-sample-per-pixel buffer.

Known limitations are explicit:

- Float DNG buffers return `UnsupportedSampleFormat`; they are not coerced to integers.
- CFA colors other than red, green (including Fuji green) and blue are represented as `Extra`; richer sensor color labels are not yet retained.
- All DNG/TIFF tag entries exposed by Rawler are retained by numeric tag ID and typed payload. Integer/floating values remain typed, rationals retain exact numerator/denominator pairs, ASCII retains parsed strings plus source bytes, and undefined/unknown values retain their byte payloads. The adapter does not yet interpret profile hue/sat maps, look tables, calibration semantics or other tags as a complete DCP; the transferred matrices are data, not a fully calibrated camera profile.
- The adapter does not yet expose decoder warnings or a verified statement about optical-black margin inclusion/cropping semantics.

The core validates dimensions, bit depth, interleaved sample count, repeating CFA geometry, spatial black/white level maps, white-balance values, active/recommended areas and masked sensor areas. Level maps retain their own repeating width, height and component count. The core also provides an unclipped black-subtracted/white-normalized float conversion.

## Nikon D850 validation matrix

An opt-in fixture validator is provided:

`scripts/validate-d850-fixtures.ps1`

It downloads the eight public D850 NEF samples indexed by raw.pixls.us, records byte sizes and SHA-256 hashes in a local CSV manifest, then runs the ignored integration test with the optional Rawler adapter. The test verifies camera identity, the 12/14-bit fixture variants, CFA presence, unpacked sample count, non-constant sensor signal, metadata validation and finite unclipped normalization. It also checks deterministic ordering of preserved illuminant matrices and DNG tag IDs.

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

Implemented demosaic modes: conservative bilinear interpolation and Malvar-He-Cutler (MHC) 5×5 linear filters for all four standard 2×2 Bayer phases, after unclipped black/white normalization. MHC uses a two-pixel interior halo and falls back to bilinear at the outer two pixel rows/columns. The optional RCD mode uses Luis Sanz Rodríguez's GPL-3.0-only RCD 2.3 implementation through a separate C/Rust crate; it accepts scene-linear float mosaics, preserves values above 1.0, and retains bilinear edge pixels outside its four-pixel support. Enable it with the `rawtherapee-rcd` Cargo feature. No demosaic mode applies white balance, camera matrices or tone mapping. RCD provenance and modifications are recorded in `crates/newday-rcd/UPSTREAM.md` and `docs/THIRD_PARTY.md`. MHC is a gradient-corrected linear filter, not an edge-adaptive AHD method. Reference: Malvar, He and Cutler, “High-quality linear interpolation for demosaicing of Bayer-patterned color images”, ICASSP 2004, DOI: 10.1109/ICASSP.2004.1326587 (https://doi.org/10.1109/ICASSP.2004.1326587).

Not implemented: float DNG support; complete CFA color labels; semantic DNG profile/DCP interpretation; camera-matrix interpolation; AHD/AMaZE/LMMSE Bayer demosaic; X-Trans/other CFA demosaic; rendered RAW pipeline; priority-aware tile scheduler.
