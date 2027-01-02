# RAW pipeline contract

## Current integrated status — PR #85 merged (2026-12-31)

The `raw-develop` feature is now in `main` (merge commit `6df86723441b259c715d086bf4d49554cb925150`). It composes Rawler DNG decode, the guarded three-plane DNG ColorMatrix adapter, pre-demosaic white balance, Bayer demosaic, camera-to-working-space conversion and scene-linear exposure. The API remains intentionally DNG-only: do not infer that a proprietary CR2/CR3, NEF/NRW or ARW frame can pass through this DNG profile path.

Next native-RAW work must establish decoder-specific matrix semantics and provenance for each supported target format/camera. The presence of `xyz_to_camera` or `color_matrices` in a generic metadata structure is not sufficient by itself to claim the values are appropriate for the same `rawcolor` profile constructor. A native adapter must validate matrix direction, illuminant IDs, normalization, WB domain and camera identity, then fail closed on missing/ambiguous data. Keep DNG profile handling independent.

The PR #85 exact-head Windows Rust/GPU CI run `53020355660` passed on `bddf95f4bcb86df8af5793e280814f5f457b306d`. This is pre-merge PR CI; do not represent it as a post-merge main CI run.



## Native RAW metadata and RGB white-balance audit — PR #87

The exact-head five-camera Windows fixture workflow `53046990007` passed on commit `a0026137c7f25eeea05fb7605f1d1eabf69cadd2`; artifact `18362009740` contains `RAW-CAMERA-METADATA-AUDIT.txt` and the fixture SHA-256 manifest. The five fixtures (Canon EOS R CR3, Canon EOS 5D Mark IV CR2, Canon EOS D60 CRW, Nikon Z6III NEF and Sony a7 III ARW) decode to one-plane RGGB mosaics.

Rawler 0.8.0 exposes `wb_coeffs` in RGBE layout. On these ordinary RGB Bayer files the first three channels are finite positive multipliers and the fourth E slot is `NaN` because there is no fourth plane. The NewDay adapter validates RGB independently, and marks WB applicable only if `components_per_pixel == 1`, the Rawler CFA is RGB, the plane-color mapping is exactly `[R,G,B]`, and the first three gains are finite and positive. The final artifact confirms this for all five. WB is applied to normalized CFA samples before demosaic. If a valid DNG `AsShotNeutral` exists it remains authoritative; decoder WB is only the fallback.

The five fixtures' 4×3 `xyz_to_camera` values remain all-zero. Their finite/nonzero per-illuminant 3×3 `color_matrix` entries are Rawler camera-database observations, not proof of a proprietary camera profile and not automatically interchangeable with embedded DNG profile tags. Do not feed them into the DNG `rawcolor` profile builder or create a native camera-to-working transform until source provenance, direction, normalization, channel mapping, illuminant semantics and camera/mode identity are validated. The 16-bit decoder/config bit-depth field does not establish true sensor precision. This is still decoder/WB metadata coverage, not native color-rendering or image-quality validation.

PR #87 merged into `main` by squash as `75d2feefbbb3c7e213073ca0447b12f3d22879e0`. Exact-head CI passed on the final PR head: push workflow `53046990006` and PR workflow `53046996752` (formatting, cancellation regression, workspace tests, Clippy, GPU feature check and GPU feature tests).
## Rawler 0.8.0 camera-database matrix provenance audit

The pinned Rawler 0.8.0 source at commit `ae01bcb2d0f8a74f9dfbb9f7b5c7e315c8e668b7` establishes how the observed matrices enter the decoder structure:

- `Camera::update_from_toml` parses the `color_matrix` table by illuminant name and stores flat float values in `Camera.color_matrix`, keyed by `Illuminant`. The EOS R, 5D Mark IV, D60, Z6III and a7 III camera TOMLs each contain `A` and `D65` entries.
- The TOMLs do not identify their underlying profile source or document the matrix basis/reference, precision, normalization or colorimetric provenance. They are static camera database values, distinct from DNG profile tags extracted from an individual file.
- Rawler's legacy `RawImage::develop_params()` takes `.color_matrix.values().next()`, copies the first 3×3 into its transform and labels it `D65` regardless of the actual map key; the implementation carries the comment `TODO: need CAT`. NewDay must not reuse this shortcut. Any native adapter must select by an explicit illuminant key and prove the direction, white-point adaptation, matrix scaling, channel mapping and camera/mode identity.
- Rawler documents `xyz_to_cam` as XYZ→camera RGBE (deprecated in favor of `color_matrix`), but all five native fixture values are zero. Neither the zero matrix nor Rawler's pseudoinverse helpers provide a defensible substitute.
- Rawler's WB decoder paths are format-specific. The current five-file audit establishes usable RGB gains for these samples, but it does not prove that the matrix table and WB convention form a complete camera characterization.

The native RAW path therefore remains decode/metadata plus validated RGB WB extraction only. Do not feed camera database arrays into the DNG-only `rawcolor` constructor, do not choose a matrix by hash-map iteration order, and do not claim native camera rendering. Next step is a diagnostic comparison against LibRaw 0.22.3 on the exact same SHA-pinned files, followed by neutral/chart golden tests before any transform is enabled.
## LibRaw 0.22.3 diagnostic comparison — harness added, first run pending

A separate Windows Actions workflow builds LibRaw 0.22.3 from pinned source commit `cf02d66eb5c19d4e46df7aee0582e47a4918509a` using the upstream Visual Studio solution, then runs the upstream `raw-identify -v` utility against the same five SHA-verified fixtures used by the Rawler audit. Upstream's verbose identify path calls `adjust_sizes_info_only()`; it reports metadata and does not unpack/develop the image pixels.

The output is diagnostic evidence only. Keep LibRaw's `cam_mul` (as-shot multipliers), `pre_mul` (derived multipliers), `cam_xyz` (XYZ→camera), `rgb_cam` (camera→RGB), and DNG-specific color records as distinct fields with their original labels. Do not equate any of these with Rawler's camera-database `color_matrix`, assume a common WB domain, or normalize/interpolate matrices until source paths and conventions are independently verified.

LibRaw's upstream distribution offers LGPL-2.1 or CDDL-1.0. This workflow builds a temporary diagnostic executable only; no LibRaw crate, DLL, static library, code or binary is linked into NewDay or shipped in the installer. The first Windows result is pending. A successful identify run still proves metadata availability only, not camera-color accuracy.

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
