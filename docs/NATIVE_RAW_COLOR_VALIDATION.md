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
- Outstanding validation: compare Rawler's crop result against independently calculated rational-coordinate fixtures, including fractional and zero-denominator rational edge cases, and verify crop metadata on actual DNG camera files.

## Geometry implementation status — branch v1 (2027-01-02)

The post-demosaic geometry stage is implemented on `work/native-raw-geometry-v1` at `3c74bcf6b76a5585fa50a2f5cfd70f73f1b2819f`. It applies checked ActiveArea, Rawler RecommendedCrop (absolute decoded-sensor coordinates, contained by ActiveArea), and all eight EXIF orientations. The returned transform retains output-to-sensor mapping and crop provenance. Masked-area overlap is rejected fail-closed. Exact-head Rust/GPU CI `53305363495` and Windows five-camera fixture CI `53305363513` passed.

Still outstanding: independent rational-coordinate validation of Rawler's DefaultCropOrigin/Size interpretation, explicit partial-mask output, per-decoder crop semantics across a wider camera corpus, and real-camera asymmetric geometry fixtures. This work does not close the independent neutral/chart colorimetric validation gate below.

# Native RAW camera color validation gate

Updated: 2027-01-02
Baseline: `work/native-camera-profile-v1` at `a46773153c12cdb159adffbd724314694e66122c`
Purpose: keep decoder metadata agreement separate from proof of colorimetric rendering accuracy.

## Current implementation boundary

The opt-in `native-raw-develop` adapter accepts one-plane 2x2 RGB Bayer input and exactly one Rawler camera-database Standard A (17) matrix plus one D65 (21) matrix. It rejects embedded DNGVersion tag 50706 and leaves embedded-DNG development on `develop_dng_*`. It resolves As Shot WB only when validated RGB gains exist, or manual Kelvin/Duv independently, applies WB before demosaic and returns unclipped scene-linear working RGB.

The five current fixture files decode in both Rawler 0.8.0 and LibRaw 0.22.3. The metadata-only LibRaw audit records:
- Rawler/LibRaw D65 matrix agreement to approximately 4e-8 maximum absolute difference on these exact files.
- A D60 green-plane WB difference of approximately 0.001319 normalized remains.
- LibRaw's RGB_CAM is populated for all five; Sony a7 III also has a nonzero CCM, while Rawler's two camera-database matrices are the only inputs consumed by the NewDay v1 adapter.
- The audit deliberately does not call LibRaw postprocessing, demosaic, color conversion or image rendering.

These facts establish a useful cross-decoder metadata comparison for five pinned samples. They do not establish matrix direction/basis, camera characterization, correct dual-illuminant interpolation for native files, neutral reproduction, hue accuracy, highlight behavior or perceptual image quality.

## Key validation concern

The current native adapter reuses DNG ColorMatrix normalization and the DNG ColorMatrix-only inverse plus chromatic-adaptation pathway for Rawler camera-database matrices. Matching LibRaw's `cam_xyz` values verifies numeric transfer of the table for these files, but does not independently prove that the DNG interpretation is correct for every native decoder entry.

Before broad release claims, independently establish:
1. Semantic identity, orientation, row/column convention and white-point meaning of Rawler's Standard A and D65 camera-database matrices.
2. Whether the values are source camera characterization data or decoder-derived/converted values, their normalization, channel ordering and measurement reference.
3. Whether a native adapter should consume `cam_xyz`, `rgb_cam`, `ccm`, or a camera-database A/D65 pair for each decoder/model/mode; do not infer interchangeability from one fixture.
4. Whether As Shot WB gains are sensor-plane multipliers in the exact channel order expected by the CFA path, including distinct green planes.
5. The correct handling of black/white levels, per-channel/per-row black offsets, active area, masked pixels, crop, orientation and lossless/compressed RAW modes.

## Required test ladder

### A. Metadata contract
- Pin decoder versions and exact fixture SHA-256 values.
- Record make/model/mode, unpack route, CFA, plane mapping, black/white levels, active area, masked areas, crop, orientation, all candidate color matrices and WB coefficients.
- Compare Rawler with an independent decoder and explicitly map each field by documented meaning rather than matching field names.
- Fail closed on missing, duplicated, non-finite, singular or semantically unverified inputs.

### B. Numeric profile contract
- Use independently sourced neutral and ColorChecker/chart captures under known illuminants (including tungsten/Standard A and D65/daylight).
- Add golden tests for matrix and white-balance resolution at illuminant endpoints and intermediate CCT values.
- Validate matrix inversion/conditioning, neutral-axis behavior, chromatic adaptation, channel order and green-plane behavior.
- Keep expected values sourced from a documented reference pipeline or measured chart data, not generated from the implementation under test.

### C. Pixel pipeline contract
- Use full-resolution RAW captures for each supported camera and mode.
- Validate black subtraction, white-level normalization, WB before demosaic, demosaic edge behavior, camera-to-working conversion and exposure separately.
- Compare neutral patches, color patches, clipping/headroom and spatial artifacts against trusted reference outputs.
- Add a small image-diff report with per-patch Delta E metrics and tolerances chosen from measurement uncertainty.
- Run regression fixtures on Windows CI with exact-head artifacts and manifests.

### D. Format coverage
- Add multiple Canon, Nikon and Sony bodies and multiple RAW compression modes/firmware generations.
- Treat each model/mode combination as separately unsupported until its fixture contract passes.
- Include DNG-tagged files in tests proving dispatch to the embedded-DNG path, never native database substitution.

## Decision gate

Until A-D are satisfied, describe native RAW output as an opt-in experimental scene-linear pipeline with limited fixture coverage. Do not claim accurate or universal Canon/Nikon/Sony color rendering. Do not merge a claim of colorimetric accuracy based only on successful decode, finite output or cross-decoder matrix agreement.

## Immediate next implementation steps

1. Obtain or generate properly licensed neutral/chart RAW reference captures for the five existing camera models and pin their hashes and capture metadata.
2. Extend the audit harness to emit the exact `rgb_cam`, `cam_xyz`, `ccm`, matrix tables, WB coefficients and black/white/active-area fields in a machine-readable format.
3. Add a documented field-semantics comparison for Rawler and LibRaw, with no silent substitutions between similarly named fields.
4. Implement golden-stage tests for normalized mosaic, WB gains, demosaic and camera-to-working RGB; retain the current crop smoke test only as pipeline wiring coverage.
5. Revisit the native adapter's reuse of DNG normalization after the source matrix semantics are proven. If semantics remain ambiguous, keep native color transform disabled and expose decoder/metadata support only.
6. Synchronize `ROADMAP.md`, `RAW_PIPELINE.md`, `CORE_READINESS_AUDIT.md`, `CHANGELOG.md` and `SESSION_HANDOFF.md` as evidence changes.

## Native RAW color validation gate (2027-01-02)

- Validation criteria: see `docs/NATIVE_RAW_COLOR_VALIDATION.md`.
- The current five-file Rawler/LibRaw comparison is metadata-only. No LibRaw demosaic, color conversion or image rendering is run. The ~4e-8 D65 matrix agreement is not evidence that the DNG ColorMatrix interpretation is correct for native camera-database entries.
- The native adapter currently reuses DNG ColorMatrix normalization and ColorMatrix-only inverse/CAT processing for Rawler camera-database matrices. This remains an explicit validation risk pending independently sourced neutral/chart RAWs and per-stage golden tests.
- Do not claim accurate or universal Canon/Nikon/Sony color rendering. Current 128x128 crop smoke fixtures prove finite pipeline wiring only.
- Next gate: document matrix field semantics and direction; source licensed neutral/chart RAWs; compare Rawler/LibRaw `cam_xyz`, `rgb_cam`, `ccm`, WB and sensor metadata; add full-resolution per-stage and patch Delta E regressions; revisit DNG normalization if provenance does not support it.

## Geometry implementation gate

Native geometry requirements and the sensor-coordinate ordering contract are specified in `docs/RAW_PIPELINE.md`. The immediate next stage is post-demosaic checked geometry (ActiveArea, crop, masked-area policy and all eight EXIF orientations) with an output-to-sensor coordinate mapping. The decoder already captures these metadata fields, but develop entry points do not yet apply them. No display-ready framing or orientation correctness is claimed until asymmetric pixel-order and coordinate-mapping golden tests pass.

## Geometry implementation gate

Native geometry requirements and sensor-coordinate ordering are specified in `docs/RAW_PIPELINE.md`. The next stage is post-demosaic checked geometry (ActiveArea, crop, masked-area policy and all eight EXIF orientations) with output-to-sensor mapping. Decoder metadata is retained today, but current develop entry points do not yet apply it. No display-ready framing or orientation correctness is claimed until asymmetric pixel-order and coordinate-mapping golden tests pass.
