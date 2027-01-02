## RAW masked-sample validity — 2027-01-02

- `DevelopedRawImage::output_validity_plane()` exports a row-major output-space validity plane from resolved geometry and checks that image and geometry dimensions agree.
- `DevelopedRawTileSource` is the production-facing `TileSource` adapter for a developed RAW image. It validates full-resolution ROI bounds, checks cancellation between rows, emits scene-linear RGB as RGBA with alpha fixed to 1, and slices the precomputed validity plane into every tile.
- CPU `TileRgba32f` stores validity independently from RGBA alpha. The validity plane survives ROI cropping and CPU tile-cache serialization.
- CPU graph outputs inherit invalidity from all upstream inputs. Neighborhood operations must use `valid_pixel_at` or inspect the validity plane and exclude masked neighbors; a 3×3 mean regression verifies exclusion of an extreme masked sample.
- The strict GPU linear-chain executor rejects any masked source tile before cache lookup/upload. The current GPU ABI and resident cache carry RGBA only; silently dropping validity is prohibited.
- This is the first RAW-to-CPU-tile source connection, not complete application-level mask enforcement. Production graph construction must use `DevelopedRawTileSource`; source/cache fingerprints must change whenever the developed image, resolved geometry or validity mask changes. Statistics, preview and export consumers still require auditing and end-to-end verification.
- Exact-head CI for source adapter commit `c3c48885b31e987a20d17627f2916e46a5ea3078`: formatting passed; isolated cancellation regression passed; DNG-only check and five-camera fixture validation were still running at the last status check. Full workspace tests, Clippy and GPU checks had not yet run.


## Geometry follow-up verification — 2027-01-02

- Latest PR #92 head: `ba70546e40b55b23b46bfd3895fa3d6bf3d79e98`.
- Rust/GPU CI run `53322695487` passed on this exact head: formatting, cancellation regression, DNG-only develop smoke, workspace tests, Clippy, GPU feature check and GPU feature tests.
- Canon/Nikon/Sony fixture workflow `53322688946` passed on this exact head; all five pinned fixtures validated and the manifest uploaded.
- The additional asymmetric pixel regression checks every output pixel and output-to-sensor mapping with non-zero ActiveArea/crop origins for all eight EXIF orientations.
- PR #92 remains open and unmerged. `main` is unchanged at `6738ab48b90402f830b4e2d8845f217f3d979aec`.
- These are geometry and build checks, not full-resolution pixel goldens or independent colorimetric validation.

## Latest geometry regression — 2027-01-02

- Added an asymmetric pixel-level regression that combines non-zero ActiveArea/crop origins with every EXIF orientation.
- The test verifies output dimensions, every output pixel's exact value, and the absolute output-to-sensor mapping for all eight orientations.
- This closes the synthetic-test gap where non-zero crop origins had only been exercised with Normal orientation. It does not replace real-camera pixel goldens or the independent colorimetric gate.
- Follow-up CI on exact PR head `ba70546e40b55b23b46bfd3895fa3d6bf3d79e98` passed: Rust/GPU run `53322695487` and five-camera fixture run `53322688946`.

## Real-camera geometry metadata audit — five fixtures (2027-01-02)

Windows fixture workflow `53307631360` passed on implementation commit `6d929c91ab363d5913fb433d4d19d5ad7f965d4a`. The metadata-only resolver accepted all five full-resolution camera metadata sets and verified output-to-sensor mapping at the first and last output pixels:

| Camera | ActiveArea (x, y, width, height) | RecommendedCrop (x, y, width, height) | Masked areas | Orientation |
|---|---|---|---|---|
| Canon EOS R | (144, 46, 6742, 4498) | (156, 58, 6720, 4480) | none | Normal |
| Canon EOS 5D Mark IV | (136, 42, 6744, 4502) | (148, 54, 6720, 4480) | top and left border rectangles | Normal |
| Canon EOS D60 | (64, 12, 3088, 2056) | none | left border rectangle | Normal |
| Nikon Z6III | (0, 0, 6064, 4040) | (8, 4, 6048, 4032) | none | Normal |
| Sony a7 III | (0, 0, 6048, 4024) | (12, 12, 6000, 4000) | none | Normal |

This confirms the current Rawler metadata coordinate interpretation for these five samples and that masked borders do not intersect the selected visible region. All five report Normal orientation, so the eight-orientation permutations remain covered by asymmetric synthetic unit tests rather than real-camera orientation variants. This is metadata geometry validation, not a full-resolution RGB render or colorimetric golden.

## Metadata-only RAW geometry resolver — 2027-01-02

- Split geometry validation from pixel permutation: `resolve_raw_geometry(&RawMetadata)` now computes the checked sensor region, crop provenance, output dimensions and output-to-sensor transform without allocating an RGB image.
- The full-resolution Canon/Nikon/Sony and Nikon D850 fixture tests now exercise this resolver on actual decoded camera metadata, then validate first/last output-pixel sensor mapping. This closes the previous gap where only a bounded tile with geometry metadata cleared was smoke-developed.
- `RawGeometryCropSource::DngDefaultCrop` distinguishes a Rawler crop backed by both DNG tags 50719/50720 from a generic decoder crop.
- This remains metadata/geometry validation, not a colorimetric or full-resolution pixel-rendering golden. The actual RAW develop smoke path remains bounded to 128×128.

## DNG default crop metadata — typed preservation (2027-01-02)

- The Rawler adapter now preserves DNG tags 50719 (`DefaultCropOrigin`) and 50720 (`DefaultCropSize`) in the typed `RawDngTag` list, including their original TIFF value types.
- Geometry still consumes Rawler's decoded `crop_area` as `recommended_crop`; Rawler's DNG decoder interprets DefaultCropOrigin relative to the ActiveArea and resolves the crop into the decoded sensor coordinate system.
- This avoids a second, potentially divergent rational-to-pixel rounding implementation in NewDay. The adapter test now verifies both crop tags survive TIFF parsing and remain sorted with the other DNG tags.
- Follow-up audit: Rawler 0.8.0's rational conversion path was inspected and pinned by regression tests. Integral RATIONAL pairs are accepted; fractional values and zero denominators fail closed. Fractional/sub-pixel crop semantics remain unsupported until a pixel-edge/resampling contract and independent reference fixtures exist.

## Checked post-demosaic geometry — branch v1 (2027-01-02)

The separate `raw_geometry::apply_raw_geometry` stage is implemented on `work/native-raw-geometry-v1` at `3c74bcf6b76a5585fa50a2f5cfd70f73f1b2819f` and is integrated into both DNG and native RAW develop outputs. It runs after demosaic and scene-linear exposure, never against the original Bayer mosaic.

- ActiveArea is the initial visible sensor region; absent ActiveArea means the full decoded frame.
- Rawler RecommendedCrop is interpreted as an absolute decoded-sensor rectangle and accepted only if valid and fully contained by ActiveArea. Its source is retained in `RawGeometryTransform`. For DNG, tags 50719/50720 are preserved in `RawDngTag`; Rawler resolves DefaultCropOrigin relative to ActiveArea and exposes the absolute crop rectangle. NewDay does not yet independently reproduce Rawler's rational-to-pixel rounding.
- All eight EXIF orientations are lossless pixel permutations. Transpose/90/transverse/270 swap output dimensions.
- The transform maps every output coordinate back to immutable decoded sensor coordinates.
- `resolve_raw_geometry` exposes the same checked metadata contract independently of pixel allocation; target camera fixture tests use it against full-resolution metadata.
- DNG DefaultCropOrigin (50719) and DefaultCropSize (50720) are preserved with original TIFF value types. Rawler interprets the origin relative to ActiveArea and produces `crop_area`; NewDay currently consumes that absolute rectangle rather than duplicating Rawler's rational rounding.
- Masked areas stay in sensor coordinates. A mask intersecting the visible region causes a fail-closed error; it is never silently treated as a crop.
- Unknown orientation, invalid rectangles, dimension mismatch and crop/ActiveArea conflicts are rejected.

Synthetic asymmetric tests cover all eight orientations and mapping. Exact-head Rust/GPU CI `53305363495` and Windows fixture CI `53305363513` passed. The five camera fixtures are still smoke coverage; no claim of full-resolution geometry correctness across all camera modes or colorimetric accuracy is made.

# RAW pipeline contract

## Current integrated status — PR #85 merged (2026-12-31)

The `raw-develop` feature in `main` remains the embedded-DNG path. The separate opt-in `native-raw-develop` feature was merged by PR #91 as `2ee10c05b99bee95e254072b13c1c7a5225b80af`. It uses Rawler camera-database A/D65 matrices through a dedicated native adapter. Do not route proprietary RAW files through the embedded-DNG tag parser or claim universal camera support from the five smoke-tested samples.

Native profile v1 has an explicit provenance contract: each A/D65 matrix must be tagged `DecoderCameraDatabase`; the set must contain exactly one A(17) and one D65(21); the sensor must be one-plane 2×2 RGB Bayer; and matrix/WB inputs must be valid for the selected WB mode. No hash-map iteration fallback, ForwardMatrix or CameraCalibration is synthesized. The embedded-DNG profile path remains separate. These checks are structural and are not a substitute for chart-level color validation.

The PR #85 exact-head Windows Rust/GPU CI run `53020355660` passed on `bddf95f4bcb86df8af5793e280814f5f457b306d`. This is pre-merge PR CI; do not represent it as a post-merge main CI run.



## Native RAW metadata and RGB white-balance audit — PR #87

The exact-head five-camera Windows fixture workflow `53046990007` passed on commit `a0026137c7f25eeea05fb7605f1d1eabf69cadd2`; artifact `18362009740` contains `RAW-CAMERA-METADATA-AUDIT.txt` and the fixture SHA-256 manifest. The five fixtures (Canon EOS R CR3, Canon EOS 5D Mark IV CR2, Canon EOS D60 CRW, Nikon Z6III NEF and Sony a7 III ARW) decode to one-plane RGGB mosaics.

Rawler 0.8.0 exposes `wb_coeffs` in RGBE layout. On these ordinary RGB Bayer files the first three channels are finite positive multipliers and the fourth E slot is `NaN` because there is no fourth plane. The NewDay adapter validates RGB independently, and marks WB applicable only if `components_per_pixel == 1`, the Rawler CFA is RGB, the plane-color mapping is exactly `[R,G,B]`, and the first three gains are finite and positive. The final artifact confirms this for all five. WB is applied to normalized CFA samples before demosaic. If a valid DNG `AsShotNeutral` exists it remains authoritative; decoder WB is only the fallback.

The five fixtures' 4×3 `xyz_to_camera` values remain all-zero. Their finite/nonzero per-illuminant 3×3 `color_matrix` entries are Rawler camera-database observations, not proof of a proprietary camera profile and not automatically interchangeable with embedded DNG profile tags. Do not feed them into the DNG `rawcolor` profile builder or create a native camera-to-working transform until source provenance, direction, normalization, channel mapping, illuminant semantics and camera/mode identity are validated. The 16-bit decoder/config bit-depth field does not establish true sensor precision. This is still decoder/WB metadata coverage, not native color-rendering or image-quality validation.

PR #87 merged into `main` by squash as `75d2feefbbb3c7e213073ca0447b12f3d22879e0`. Exact-head CI passed on the final PR head: push workflow `53046990006` and PR workflow `53046996752` (formatting, cancellation regression, workspace tests, Clippy, GPU feature check and GPU feature tests).
## Native proprietary RAW develop — opt-in feature merged by PR #91

**Format boundary:** the native profile adapter rejects files carrying DNGVersion tag `50706`. These files stay on `develop_dng_*` so their embedded DNG ColorMatrix/profile tags remain authoritative.

### Scope and API

- Feature: `native-raw-develop` (builds on the existing `raw-develop` feature). DNG `develop_dng_frame` / `develop_dng_path` are unchanged.
- New entry points: `develop_native_raw_frame` and `develop_native_raw_path`.
- Supported shape in v1: one-plane 2×2 RGB Bayer CFA with one red, two green and one blue site; explicit Rawler camera-database A(17)/D65(21) pair; no extra illuminant records or duplicate keys.
- Per-matrix `RawMatrixProvenance::DecoderCameraDatabase` is mandatory. Embedded DNG matrices are not accepted by this native profile builder.
- The A/D65 values are passed through the shared guarded matrix normalization helper and built as a dual-illuminant `rawcolor::CameraProfile`. No ForwardMatrix or CameraCalibration is invented.

### White balance and pixel path

1. Decode sensor samples and validate metadata.
2. Resolve the native camera profile by explicit illuminant identifiers.
3. For As Shot, require Rawler's validated RGB gains (finite, positive first three channels, matching one-plane RGB Bayer mapping).
4. For manual Kelvin/Duv, resolve WB from the requested temperature/tint; this mode does not require As Shot gains.
5. Apply WB to normalized CFA samples before demosaic, then demosaic, apply camera-to-working matrix and scene-linear exposure.
6. Return unclipped scene-linear working RGB, then apply the checked post-demosaic geometry stage. No display transform, tone mapping, ICC output or raster writer is added.

### Current evidence and limitations

- Rawler 0.8.0 and LibRaw 0.22.3 decode all five SHA-pinned samples. Rawler D65 matrices agree with LibRaw `cam_xyz` to approximately `4e-8` maximum absolute difference for these files.
- The Windows fixture workflow `53245787603` passed on code head `516e90b0109a6c4ed92d6d68958aa00488416704`; artifact `Windows fixture artifact from run `53245787603`` reports native scene-linear smoke output for EOS R CR3, 5D Mark IV CR2, D60 CRW, Z6III NEF and a7 III ARW.
- The native develop test uses a row-preserving 128×128 top-left sensor crop after full-file decode and metadata validation. It verifies finite pipeline output only; it is not a visual or colorimetric image-quality test.
- Rawler exposes three usable RGB gains for these samples; the fourth RGBE slot is non-finite/unused. A small normalized green-channel difference (about `0.001319`) remains between Rawler and LibRaw for the D60 sample due to LibRaw's separate green-plane multipliers; do not silently claim exact WB parity.
- These are five exact camera/file samples only. Other camera bodies, firmware revisions, RAW modes/compression variants (including separate Nikon Z6III modes), CFA layouts and image-quality goldens remain unvalidated.
- LibRaw is used only in the diagnostic CI workflow; it is not a NewDay runtime dependency.

## Rawler 0.8.0 camera-database matrix provenance audit


The pinned Rawler 0.8.0 source at commit `ae01bcb2d0f8a74f9dfbb9f7b5c7e315c8e668b7` establishes how the observed matrices enter the decoder structure:

- `Camera::update_from_toml` parses the `color_matrix` table by illuminant name and stores flat float values in `Camera.color_matrix`, keyed by `Illuminant`. The EOS R, 5D Mark IV, D60, Z6III and a7 III camera TOMLs each contain `A` and `D65` entries.
- The TOMLs do not identify their underlying profile source or document the matrix basis/reference, precision, normalization or colorimetric provenance. They are static camera database values, distinct from DNG profile tags extracted from an individual file.
- Rawler's legacy `RawImage::develop_params()` takes `.color_matrix.values().next()`, copies the first 3×3 into its transform and labels it `D65` regardless of the actual map key; the implementation carries the comment `TODO: need CAT`. NewDay must not reuse this shortcut. Any native adapter must select by an explicit illuminant key and prove the direction, white-point adaptation, matrix scaling, channel mapping and camera/mode identity.
- Rawler documents `xyz_to_cam` as XYZ→camera RGBE (deprecated in favor of `color_matrix`), but all five native fixture values are zero. Neither the zero matrix nor Rawler's pseudoinverse helpers provide a defensible substitute.
- Rawler's WB decoder paths are format-specific. The current five-file audit establishes usable RGB gains for these samples, but it does not prove that the matrix table and WB convention form a complete camera characterization.

The native adapter now uses the explicit A/D65 camera-database pair through a separate `rawcolor` profile builder; it does not use Rawler's legacy hash-map shortcut and it does not feed the arrays into the embedded-DNG parser. LibRaw numeric agreement supports the matrix contract for the five fixtures, but image quality is not yet established. Next validation is per-camera neutral/chart golden data, full-resolution stage checks and additional camera/mode coverage.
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
- Rawler 0.8.0's DNG decoder currently constructs `RawImage` with an empty `dng_tags` map, so copying `image.dng_tags` does not expose on-disk DNG profile tags. PR #78 corrects this in NewDay by parsing the DNG TIFF IFD tree through Rawler's public `GenericTiffReader` and extracting the bounded profile/plane tag set used by the current parser. TIFF payloads retain their original types; rationals retain exact numerator/denominator pairs. This is not a claim that every TIFF/DNG tag is retained. `dng_profile::DngProfileMetadata` extracts ColorMatrix1/2, CameraCalibration1/2, ForwardMatrix1/2, AnalogBalance, AsShotNeutral, BaselineExposure and CalibrationIlluminant1/2 with strict type, dimension, finiteness and rational-denominator checks. Metadata only: no DCP matrix composition/interpolation, profile hue/sat maps, look tables or camera-to-working-space conversion.
- The adapter does not yet expose decoder warnings or a verified statement about optical-black margin inclusion/cropping semantics.

The core validates dimensions, bit depth, interleaved sample count, repeating CFA geometry, spatial black/white level maps, white-balance values, active/recommended areas and masked sensor areas. Level maps retain their own repeating width, height and component count. The core also provides an unclipped black-subtracted/white-normalized float conversion.

## Typed DNG camera-profile metadata (initial stage)

The core exposes `dng_profile::DngProfileMetadata::from_tags` to interpret a bounded set of DNG tags while preserving the original tag payloads in `RawMetadata`. The current parser extracts:

- ColorMatrix1/2 and their CalibrationIlluminant1/2 identifiers;
- CameraCalibration1/2 and ForwardMatrix1/2;
- AnalogBalance, AsShotNeutral and BaselineExposure.

Matrix coefficients are converted from exact TIFF rational/signed-rational values (or floating-point payloads) to finite f64 values. ColorMatrix and ForwardMatrix payloads must contain 9 or 12 coefficients; square CameraCalibration payloads must contain 9 or 16. AnalogBalance and AsShotNeutral vectors must contain 3 or 4 positive values. Zero rational denominators, duplicate tags, invalid types, invalid lengths and missing illuminants for supplied color matrices are rejected. Tag identifiers and DNG-defined matrix domains are retained; the parser does not infer a transform direction or apply a matrix. The separate `validate_color_planes(n)` gate cross-checks every present matrix/vector against the containing profile's `ColorPlanes` dimensionality (3 or 4): rectangular matrices are 3×n, CameraCalibration is n×n, and per-plane vectors have n values. Callers must supply the count from the enclosing RAW/DNG metadata; parsing alone does not guess it.

This is a typed metadata boundary, not a complete DCP implementation. The parser now exposes an explicit color-plane dimension validation gate; wiring the correct ColorPlanes count from real camera metadata and asserting it against reference fixtures remains next. Then implement DNG-defined dual-illuminant interpolation and matrix composition with independently verified fixtures, followed by profile hue/saturation maps and look tables. No camera-to-working-space transform is currently applied.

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

Not implemented: float DNG support; complete CFA color labels; full DCP matrix composition and profile-table support (ForwardMatrix, CameraCalibrationSignature matching, ReductionMatrix and four-plane profiles); camera-matrix application as part of a complete RAW-to-working-space develop path; AHD/AMaZE/LMMSE Bayer demosaic; X-Trans/other CFA demosaic; end-to-end rendered RAW pipeline. The priority-aware CPU scheduler and graph-aware ROI tile executor already exist, but the RAW develop stages are not yet wired into one complete pipeline.


The DNG profile follow-up exposes `cfa_plane_color_count(dng_tags)`, which reads the count of DNG `CFAPlaneColor` tag 50710 only when its payload is the specified BYTE type. DNG defines this tag's count as `ColorPlanes`; the helper returns `None` when the tag is absent rather than guessing a value. Callers must apply the standard default only when they have established that the input is DNG and the default is applicable. Non-DNG NEF metadata must not be assigned a plane count from this tag's absence.


## DNG-aware ColorPlanes resolution — working branch work/dng-profile-color-plane-integration-v1

The profile boundary now adds `DngProfileMetadata::from_dng_tags(tags, has_cfa)`. It first requires a valid four-byte `DNGVersion` tag (50706), so ordinary proprietary RAW metadata is not treated as DNG merely because a numeric tag is present. For DNG inputs, `CFAPlaneColor` (50710) supplies the plane count from its BYTE element count. If that optional tag is absent on a DNG CFA image, the DNG-defined default `0,1,2` resolves to three planes. If the source is not identified as DNG, or is a non-CFA DNG without `CFAPlaneColor`, the method returns `None` rather than guessing. A resolved count is passed directly to `validate_color_planes`; the method returns the validated profile and count together. This remains metadata-only and does not apply camera transforms.
## Rawler DNG tag extraction correction — merged PR #78; fixture retry PR #79

Rawler 0.8.0's `DngDecoder::raw_image` creates a `RawImage` through `new_with_data`; that constructor initializes `dng_tags` to an empty map. The NewDay adapter therefore cannot rely on `image.dng_tags` for actual DNG files. PR #78 reads the DNG TIFF container separately with `GenericTiffReader`, requires `DNGVersion` in the root IFD, then extracts the currently modeled DNG profile/plane tags from the parsed IFD tree. Non-DNG files are not reparsed by this DNG-only path. The extracted tag set is intentionally bounded; it is not a general-purpose TIFF metadata dump.

The fixture validator also downloads the CC0 Ricoh GR III native DNG (raw.pixls.us item 3115), verifies its pinned SHA-256, and runs an ignored integration test. Windows CI run `52831963099` passed: the 6112×4064 DNG 1.2 image decoded as CFA, omitted optional CFAPlaneColor, resolved the DNG-defined three-plane default, and yielded eight typed tags including both nine-coefficient ColorMatrices and illuminants 17/21. The file remains outside Git history. The real decoder-to-profile path is fixture-validated. PR #78 merged as `ef50baa45acc348925d306c691fd50c05aa2b46c`; exact-head Windows Rust/GPU CI run `52832439262` passed formatting, isolated cancellation regression, 182 workspace tests, Clippy, GPU feature check and GPU feature tests. The post-merge combined D850 NEF + Ricoh DNG fixture run failed before any decode because raw.pixls.us timed out while downloading the first NEF. PR #79 adds five-attempt exponential backoff and a 120-second request timeout to both fixture download scripts. Since raw.pixls.us remained unreachable across all five attempts, the combined external-fixture workflow is restricted to scheduled/manual dispatch instead of gating code PRs or every main push. This is a fixture-host availability issue, not a RAW decode regression.


## External RAW fixture reliability — PR #79 merged (2026-12-31)

- Added bounded retries, exponential backoff, request timeouts, a User-Agent and partial-file cleanup to the D850 and DNG fixture download scripts.
- The combined D850 NEF + Ricoh DNG workflow is now scheduled/manual rather than a required pull-request/push check because raw.pixls.us was unavailable during repeated attempts. This isolates external hosting outages from code validation.
- Post-merge Windows Rust/GPU CI run `52932622154` passed on merge commit `29b75cb72f4b850566781119c44f9141a3c8f4d9`. This does not claim that the external D850 fixture download or decode was rerun successfully.


## DNG camera characterization status

A feature-gated three-plane adapter (`dng-color`) now stages typed DNG ColorMatrix, CalibrationIlluminant and AnalogBalance metadata through upstream `rawcolor 0.1.1`. It does not alter normalized sensor samples or apply the transform during decode.

The adapter rejects four-plane DNG, rejects unknown illuminants, and currently refuses CameraCalibration until camera-signature matching is implemented. Manual DNG fixture workflow run #17 (`52942039831`) passed on head `28dea984295f873811735ee10a735b437b768c47`: the CC0 Ricoh GR III file decoded as 6112×4064 with CFA and three color planes, and the adapter produced finite coefficients at 5000 K. This confirms fixture decoding and adapter acceptance, not independent numerical parity against Adobe DNG SDK output. DNG ReductionMatrix and three-illuminant profiles remain unsupported. Profiles containing ForwardMatrix are rejected until the full white-balance transform is shown to match DNG SDK reference behavior. The CPU reference remains authoritative; GPU integration is deferred until numerical parity is demonstrated.


## Target camera formats and fixture policy (2026-12-31)

The target camera ecosystem is restricted to Canon, Nikon and Sony. Native RAW validation must cover Canon CR2/CR3 (legacy CRW where feasible), Nikon NEF/NRW, and Sony ARW/SR2/SRF. Support is recorded by exact camera model, bit depth and compression mode after real-file decode tests. The existing Nikon D850 NEF fixtures remain relevant but do not establish coverage for all Nikon cameras or for Canon/Sony.

The Ricoh GR III DNG fixture exercises the generic DNG TIFF/profile parsing path only. Ricoh is not a target camera. Keep this test separate from native Canon/Nikon/Sony decode fixtures and from color-transform reference-parity tests. Pin external fixture source, license and SHA-256; keep network-dependent downloads out of required pull-request CI and run them manually or on a schedule.


## Native camera fixture coverage — 2026-12-31

The opt-in native target suite now covers five pinned samples: Canon EOS R CR3, Canon EOS 5D Mark IV CR2, Canon EOS D60 CRW, Nikon Z6III NEF and Sony a7 III ARW. The test validates camera make/model, CFA presence, mosaic dimensions, unpacked sample count, sample variation and finite normalized sensor values. This is a decoder smoke/contract test, not yet a full image-quality or color-accuracy benchmark. Nikon D850 compression-mode tests remain a separate suite. Generic Ricoh GR III DNG parsing is isolated in validate-dng-fixture.ps1 and is not used as evidence for target camera support.


## Current DNG adapter validation — 2026-12-31

PR #81 merged the guarded `dng-color` adapter. It supports the validated three-plane ColorMatrix1/2, CalibrationIlluminant1/2 and AnalogBalance path. The official Adobe DNG SDK 1.7.1 build 2835 was executed in isolated Windows CI at 5000 K; all nine matrix coefficients matched the independent NewDay reference with maximum absolute delta `2.22e-16` (run `53007354789`). This is narrow matrix/interpolation parity, not full DNG/DCP conformance or camera-rendering accuracy. ForwardMatrix, CameraCalibrationSignature matching, ReductionMatrix, four-plane profiles and additional profile tables remain unsupported and must be rejected rather than approximated. The adapter stages metadata/math only; it is not yet wired into a complete RAW-to-working-space develop pipeline.


## First integrated CPU DNG develop path — PR #85

The opt-in Cargo feature `raw-develop` composes the existing Rawler decoder and guarded `dng-color` adapter into a first executable vertical slice:

1. Decode a DNG Bayer file through `RawlerDecoder` and validate its sensor contract.
2. Extract typed DNG tags and resolve the three-plane CFA color count.
3. Build the guarded `rawcolor` camera profile. Unsupported ForwardMatrix, CameraCalibration-signature, ReductionMatrix and four-plane cases continue to fail closed.
4. Resolve As Shot white balance from `AsShotNeutral` (or validated Rawler RGB gains when the DNG tag is absent), or resolve an explicit CCT/Duv setting.
5. Apply the camera-native gains to normalized CFA samples **before** demosaic. This is required for MHC and nonlinear RCD; a post-demosaic RGB multiplier is not substituted.
6. Run Bilinear, MHC or optional RCD Bayer demosaic, apply the camera-to-working-space matrix, then scene-linear exposure.

Public entry points are `raw_develop::develop_dng_path` and `raw_develop::develop_dng_frame`. Supported working primaries are linear sRGB, Rec.2020 and ProPhoto. The result remains scene-linear and unclipped; no display transfer, tone curve, orientation, active-area/recommended-crop application, raster writer or output ICC embedding is performed.

This is deliberately scoped to three-plane DNG Bayer inputs. It does **not** yet turn native proprietary Canon CR2/CR3, Nikon NEF/NRW or Sony ARW files into fully characterized working-space images. Rawler already decodes several pinned native fixtures, but a validated native camera-matrix/profile path and golden-stage color/image-quality comparisons are still required. Do not treat the generic Ricoh DNG parser fixture as a target-camera acceptance test.

## Native RAW color validation gate (2027-01-02)

- Added `docs/NATIVE_RAW_COLOR_VALIDATION.md` to distinguish decoder metadata agreement from validated colorimetric rendering.
- The current five-file Rawler/LibRaw comparison is metadata-only: no LibRaw demosaic, color conversion or image rendering is run. The ~4e-8 D65 matrix agreement is not evidence that the DNG ColorMatrix interpretation is correct for native camera-database entries.
- The native adapter currently reuses DNG ColorMatrix normalization and ColorMatrix-only inverse/CAT processing for Rawler camera-database matrices. This remains an explicit validation risk pending independently sourced neutral/chart RAWs and per-stage golden tests.
- Do not claim accurate or universal Canon/Nikon/Sony color rendering. Current 128x128 crop smoke fixtures prove finite pipeline wiring only.
- Next gate: document matrix field semantics and direction; source licensed neutral/chart RAWs; compare Rawler/LibRaw `cam_xyz`, `rgb_cam`, `ccm`, WB and sensor metadata; add full-resolution per-stage and patch Delta E regressions; revisit use of DNG normalization if provenance does not support it.

## Next implementation decision — stage ordering

The existing contracts already preserve sensor metadata needed by downstream geometry handling: `active_area`, `recommended_crop`, `masked_areas` and EXIF `orientation` are captured in `RawMetadata`. However, the current `develop_dng_frame` and `develop_native_raw_frame` paths only normalize/demosaic/convert/expose; they do not consume those geometry fields. Keep the decoded sensor buffer and its coordinates immutable.

Implement geometry as a separate, testable post-demosaic stage before any display/export transform:
1. Validate rectangles with checked arithmetic against the decoded sensor dimensions; reject zero-sized, overflowing or out-of-bounds active/crop regions instead of clamping silently.
2. Intersect the sensor image with ActiveArea. Keep masked optical-black rectangles in sensor coordinates and exclude them from visible image data; they must not be reinterpreted as crop rectangles.
3. Use the decoder's validated absolute crop rectangle after ActiveArea translation; for DNG retain the original DefaultCropOrigin/Size tag values and cross-check rational rounding against independent fixtures. Preserve provenance identifying the crop source.
4. Apply all eight EXIF orientation states with lossless pixel permutation and width/height swap for transpose/90/transverse/270. Do not rewrite sensor metadata in-place.
5. Return a geometry transform record mapping output coordinates back to sensor coordinates so ROI, masks, cache identity, and export metadata stay consistent.

Do not apply these transforms inside the RAW decoder adapter or before black-level/white-level normalization. Bayer demosaic requires the original CFA phase and sensor-neighbor halo; early cropping can shift the CFA origin or truncate edge neighborhoods. For future ROI processing, propagate the requested output ROI through the geometry transform and add the demosaic halo in sensor coordinates.

## Required geometry tests

- Every supported rectangle edge, empty, overflow, negative-source conversion and out-of-bounds case fails or succeeds explicitly.
- Non-zero ActiveArea origin maps crop/mask coordinates correctly.
- Crop and all orientation variants have asymmetric test patterns proving exact pixel order, output dimensions and inverse sensor mapping.
- A 2x2 Bayer fixture demonstrates that crop-before-demosaic is not equivalent to sensor-domain demosaic-then-crop when crop origin changes CFA phase.
- Masked-area exclusion does not alter visible image bounds except where a documented active-area rule requires it.
- DNG DefaultCrop and decoder RecommendedCrop conflicts follow a documented deterministic precedence and are reported, not silently merged.

## Fractional DNG DefaultCrop guard — 2027-01-02

- Audited the exact pinned Rawler 0.8.0 source (`ae01bcb2d0f8a74f9dfbb9f7b5c7e315c8e668b7`). Its DNG decoder converts `DefaultCropOrigin`/`DefaultCropSize` RATIONAL values through `f32` and casts to `usize`; fractional values are truncated (for example, 3/2 becomes 1). A zero denominator can also produce a misleading integer cast. The independent RawSpeed DNG decoder rejects both fractional values and zero denominators for these crop tags.
- NewDay now explicitly validates typed crop tags before accepting decoder geometry. Integer SHORT/LONG pairs and integral RATIONAL pairs are accepted; fractional, malformed, incomplete, zero-denominator, or unresolved/out-of-bounds DNG crop metadata fail closed with `UnsupportedDngCropRepresentation`.
- This is intentionally a safety gate, not a sub-pixel crop implementation. Correct fractional crop support requires an explicit pixel-edge/resampling contract and cross-backend golden fixtures; do not silently trust Rawler 0.8.0's integer rectangle for fractional metadata.
- Unit tests pin the dependency conversion behavior and NewDay's fail-closed policy.


## Mask validity query overflow hardening — 2027-01-02

`RawGeometryTransform::is_output_pixel_valid` now widens rectangle edge arithmetic to `u64` before containment checks. The transform is public and can be constructed outside the checked metadata resolver, so the query must remain panic-free even for malformed rectangles near `u32::MAX`. A regression covers overflowing right/bottom edges and out-of-bounds output coordinates. This does not change the resolved geometry or mask semantics.
