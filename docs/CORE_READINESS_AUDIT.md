## Geometry follow-up verification — 2027-01-02

- Latest PR #92 head: `ba70546e40b55b23b46bfd3895fa3d6bf3d79e98`.
- Rust/GPU CI run `53322695487` passed on this exact head: formatting, cancellation regression, DNG-only develop smoke, workspace tests, Clippy, GPU feature check and GPU feature tests.
- Canon/Nikon/Sony fixture workflow `53322688946` passed on this exact head; all five pinned fixtures validated and the manifest uploaded.
- The additional asymmetric pixel regression checks every output pixel and output-to-sensor mapping with non-zero ActiveArea/crop origins for all eight EXIF orientations.
- PR #92 remains open and unmerged. `main` is unchanged at `6738ab48b90402f830b4e2d8845f217f3d979aec`.
- These are geometry and build checks, not full-resolution pixel goldens or independent colorimetric validation.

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
- Rational crop validation is now implemented: integer SHORT/LONG and integral RATIONAL pairs are accepted; fractional, malformed, incomplete, zero-denominator and unresolved/out-of-bounds DNG crop metadata fail closed. Regression tests pin Rawler 0.8.0's conversion behavior. Fractional/sub-pixel crop remains deferred pending an explicit pixel-edge/resampling contract.

## Checked RAW geometry stage — implementation branch (2027-01-02)

The follow-up all-orientation/non-zero-origin pixel regression and both exact-head workflows passed on PR head `ba70546e40b55b23b46bfd3895fa3d6bf3d79e98` (Rust/GPU `53322695487`; five-camera fixtures `53322688946`). PR #92 remains open; main is unchanged.

- Implemented `raw_geometry::apply_raw_geometry` on `work/native-raw-geometry-v1` at `3c74bcf6b76a5585fa50a2f5cfd70f73f1b2819f`; integrated after demosaic in DNG and native RAW develop.
- Applies ActiveArea, a bounds-checked absolute-coordinate Rawler RecommendedCrop contained by ActiveArea, and all eight EXIF orientation permutations.
- Adds `RawGeometryTransform` to `DevelopedRawImage`, preserving sensor region, crop source, orientation, output dimensions and output-to-sensor mapping.
- Mask overlap is rejected fail-closed. DNG DefaultCropOrigin/Size are preserved as typed tags and resolved by Rawler; independent rational-coordinate cross-validation and explicit partial-mask output remain future work.
- Tests and Clippy passed; exact-head Rust/GPU CI `53305363495` and Windows fixture CI `53305363513` passed. No colorimetric accuracy claim follows from geometry tests.

## DNG isolation guard and post-sync exact-head CI (2027-01-02)

- The native camera profile builder rejects DNGVersion tag 50706. Files carrying embedded DNG profile data must use `develop_dng_*`; they are not silently re-profiled from the decoder camera database.
- Rust core/GPU CI run `53246027758` passed on branch head `516e90b0109a6c4ed92d6d68958aa00488416704`, including the explicit `cargo check -p newday-core --features raw-develop` check without `native-raw-develop`, workspace tests, Clippy and GPU checks/tests.
- Windows native RAW fixture workflow run `53245787603` passed on code head `77877cd3fbb69dc26407a77dce0e4d44aba27572`; this code was included unchanged in the later branch head `516e90b0109a6c4ed92d6d68958aa00488416704`.
## Native RAW profile adapter v1 — pre-merge exact-head validation (historical, 2027-01-02)

Historical implementation branch: `work/native-camera-profile-v1`, code head `516e90b0109a6c4ed92d6d68958aa00488416704`. This implementation was subsequently merged into `main` by PR #91 as `2ee10c05b99bee95e254072b13c1c7a5225b80af`.

- Exact-head Windows Rust/GPU CI `53246027758` passed: formatting, isolated cancellation regression, workspace tests (including native profile and manual/As Shot WB tests), Clippy, GPU feature check and GPU feature tests.
- Exact-head five-camera Windows fixture workflow `53245787603` passed; artifact `Windows fixture artifact from run `53245787603`` records `NATIVE_PROFILE_STATUS=developed_scene_linear`, `WB_STATUS=present` and `WB_NEW_DAY_WB_RGB_APPLICABLE=true` for all five target files.
- The native adapter consumes only Rawler camera-database `RawColorMatrix` records explicitly keyed A(17) and D65(21), with per-matrix provenance checks and strict one-plane RGB Bayer CFA validation. Duplicate, missing or additional illuminants fail closed.
- The separate `native-raw-develop` feature creates a dual-illuminant profile and provides `develop_native_raw_frame` / `develop_native_raw_path`; it does not modify or replace the DNG-only `develop_dng_*` entry points.
- As Shot WB requires validated RGB gains. Manual Kelvin/Duv does not require those gains. Both paths apply sensor-domain WB before demosaic and return finite, unclipped scene-linear working RGB in current smoke tests.
- The Windows native fixture tests decode the full file but develop only a row-preserving 128×128 top-left sensor crop. This is path/wiring coverage, not full-resolution color accuracy.
- Rawler 0.8.0 and LibRaw 0.22.3 both decode the five same SHA-pinned files; their D65 matrix values agree to within ~`4e-8` maximum absolute delta on these fixtures. This independent numerical agreement does not replace neutral/chart validation.
- Remaining gaps: per-camera neutral/chart golden images, D60 two-green WB parity (about `0.001319` normalized G1/G2 discrepancy), additional camera bodies, firmware/compression modes, active-area/masked-pixel/crop/orientation integration and raster/ICC export.
## Native RAW audit results — 2027-01-01

The five target fixtures (Canon EOS R CR3, Canon EOS 5D Mark IV CR2, Canon EOS D60 CRW, Nikon Z6III NEF and Sony a7 III ARW) all decode successfully to one-plane RGGB Bayer frames. Rawler supplies finite positive RGB WB gains in RGBE layout; its fourth E slot is `NaN` because these samples contain no fourth color plane. NewDay now validates the first three gains and explicitly validates the single-plane `[R,G,B]` plane mapping before marking WB applicable. The final per-camera report confirms `WB_STATUS=present` and `WB_NEW_DAY_WB_RGB_APPLICABLE=true` for all five.

Rawler's 4×3 `xyz_to_camera` remains zero-filled for every fixture. The two finite/nonzero 3×3 records for illuminants 17 and 21 are loaded from Rawler's camera database. Their appearance in metadata does not prove that they may be used directly as a proprietary RAW camera profile or as DNG-tag-equivalent matrices. Native color rendering remains unvalidated.

- Exact-head Windows push Rust/GPU workflow `53046990006` passed on `a0026137c7f25eeea05fb7605f1d1eabf69cadd2`, including formatting, cancellation regression, workspace tests, Clippy and GPU checks/tests.
- Exact-head PR Rust/GPU workflow `53046996752` passed on the same head.
- Exact-head Windows five-camera fixture workflow `53046990007` passed; final audit artifact `18362009740` contains `RAW-CAMERA-METADATA-AUDIT.txt` and `SHA256SUMS.csv`.
- Post-merge Windows Rust/GPU CI `53047774723` passed on merge commit `75d2feefbbb3c7e213073ca0447b12f3d22879e0`; formatting, cancellation regression, workspace tests, Clippy and GPU checks all passed.
- Rawler 0.8.0 source audit: camera-database `color_matrix` is loaded from illuminant-keyed TOML tables; the legacy develop helper picks `.values().next()` and hard-codes D65 with a `TODO: need CAT`. Do not reuse this behavior or treat TOML provenance as verified.
- PR #87 merged by squash into `main` as `75d2feefbbb3c7e213073ca0447b12f3d22879e0`.
- Next: inspect the pinned Rawler 0.8.0 per-format color-metadata population and compare it with a second decoder on the same fixtures before defining any native profile contract.
## Post-PR #85 main-branch status — 2026-12-31

Audited revision: `main` at `6df86723441b259c715d086bf4d49554cb925150`.

- PR #85 is merged. The first integrated CPU DNG develop path is now in `main`; remove any remaining wording that says it exists only on a feature branch.
- The integrated path is opt-in and limited to three-plane Bayer DNG sources. It outputs unclipped scene-linear RGB and does not apply display rendering, active-area/crop/orientation, raster encoding or output ICC embedding.
- The five pinned Canon/Nikon/Sony RAW samples currently validate decoder contracts only. They do not prove native proprietary RAW camera characterization or end-to-end image quality.
- PR #85 exact-head CI run `53020355660` passed on `bddf95f4bcb86df8af5793e280814f5f457b306d`. The current post-merge commit status endpoint has no individual check records and reports pending; do not claim post-merge CI is green.
- Immediate priority remains a native Canon/Nikon/Sony camera-color path with explicit Rawler matrix semantics and per-camera golden-stage tests. Fail closed for insufficient metadata; do not copy DNG tag assumptions into proprietary RAW.

# NewDay core readiness audit

Date: 2026-12-31
Audited revision: `main` at `54e5b1775a379612264d825bb327184b72013100`
Purpose: establish the real maturity of the image core and finish it as a dependable RAW-development engine, not expand GPU graph research for its own sake.

## Executive verdict

**Status: early engine alpha / research-grade foundations; embedded-DNG and native RAW profile paths are merged into main, while checked RAW geometry is being validated on a separate branch.**

The repository contains substantial, real infrastructure: RAW sensor contracts and decoding, Bayer demosaic references, guarded DNG and native camera-profile adapters, ICC primitives, raster decoding, CPU graph/ROI/cache foundations, and a sizeable wgpu resource/runtime subsystem. The native Canon/Nikon/Sony profile/develop path was merged into `main` by PR #91. The checked post-demosaic geometry stage is now implemented on `work/native-raw-geometry-v1` and has passed exact-head Rust/GPU and five-camera Windows fixture CI.

The most important gap remains measured image-quality parity and full product-path validation. The native fixture checks are bounded scene-linear smoke tests; they do not prove color accuracy, full-resolution behavior across camera modes, editability, preview responsiveness or export.

Do not describe the core as complete based on passing unit tests or fixture decode tests. Decode-contract validation, color-matrix parity and GPU resource-lifetime tests prove narrow contracts only.

## What exists in the audited main branch

| Area | Verified repository state | Readiness |
|---|---|---|
| RAW input | Optional Rawler 0.8 adapter; integer samples, dimensions, CFA, black/white maps, WB metadata, camera matrices, active/crop areas and orientation | Foundation |
| Native camera fixtures | Five pinned samples: Canon CR3/CR2/CRW, Nikon Z6III NEF, Sony a7 III ARW; separate eight-sample Nikon D850 suite | Decode smoke tests, not image-quality coverage |
| Demosaic | Bilinear and Malvar-He-Cutler Bayer; optional GPL RCD in isolated crate | Baseline algorithms |
| DNG metadata | Typed parser and guarded three-plane ColorMatrix/AnalogBalance adapter; Adobe DNG SDK matrix parity at 5000 K | Partial DNG color support |
| Integrated DNG develop (PR #85 merged) | Opt-in `raw-develop`: DNG decode → profile → pre-demosaic WB → Bayer demosaic → working-space matrix → scene-linear exposure | Implemented on feature branch; not yet in the audited `main` revision |
| ICC | Optional Little CMS RGB-float transform adapter and explicit linear-sRGB type boundary | Partial color-management foundation |
| Raster input | Optional JPEG/PNG/TIFF/WebP decoder preserving supported precision/metadata | Decode only |
| CPU image math | Scene-linear RGB image and exposure primitive in audited `main`; integrated DNG develop entry points are proposed in PR #85 | Partial pipeline; output/display/export stages remain missing |
| Graph and CPU tile rendering | Typed deterministic DAG, invalidation, ROI propagation, halo-aware tile planning, priority-scheduled `GraphTileExecutor`, bounded CPU tile cache and tile-vs-full-frame regression | Implemented CPU graph-tile path; global memory/in-flight deduplication and UI render-generation orchestration remain incomplete |
| GPU | wgpu backend, upload/dispatch/readback, budget, cache, residency, retirement, cancellation and device lifecycle infrastructure | Advanced infrastructure, narrow execution |
| GPU graph execution | Strict unary, zero-halo linear-chain execution; planner regression for two branches | Not a general GPU DAG executor |
| Application layer | No desktop shell, document model, edit history, persistent catalog or production export path in workspace | Not present |
| Raster output | No complete JPEG/TIFF/PNG writer with output ICC embedding | Not present |

Important qualifications:

- The five Canon/Nikon/Sony fixtures establish only those exact files and decoder contracts, not broad model/compression coverage.
- The eight Nikon D850 fixtures establish useful bit-depth/compression decode coverage, not color accuracy.
- The Ricoh DNG is a generic DNG parser/profile smoke fixture only; Ricoh is not a target camera.
- The DNG adapter deliberately rejects ForwardMatrix, CameraCalibration signature matching, ReductionMatrix and four-plane profiles.
- DNG SDK parity validates one narrow matrix/interpolation path, not full camera rendering.
- The optional RCD implementation is GPL-3.0-only and isolated. Its license/provenance must remain explicit in any distribution decision.
- The dual-branch GPU test validates planning and resource lifetime expectations; it does not mean multi-branch GPU runtime execution exists.

## Comparative architecture findings

### Adobe Lightroom Classic — product workflow and non-destructive state

What to adopt:

1. Treat edits as a versioned parameter recipe, never overwrite the source RAW.
2. Keep the document state separate from rendered pixels. History, snapshots, presets and virtual copies refer to edit states.
3. Maintain preview tiers: embedded/minimal for immediate browsing, standard/larger previews for fit view, and full-resolution rendering for 1:1 inspection and export.
4. Keep a persistent catalog of file identity, metadata, ratings, collections, edit state and preview locations.
5. Export is a separate full-resolution evaluation of the current recipe; preview-quality shortcuts must not leak into export.

Lightroom's Smart Preview behavior is also instructive: an appropriately sized proxy can drive interactive editing, while full-size originals are used for pixel-critical inspection/export.

Sources: Adobe Help, Develop module and non-destructive editing; Adobe performance guidance on preview tiers, Camera Raw cache and catalog optimization; Smart Previews documentation.

### RawTherapee — RAW image quality and staged processing

What to adopt:

1. Keep a clearly ordered RAW pipeline with RAW-specific stages before general RGB editing.
2. Provide separate fast-preview and full-quality paths. RawTherapee's fast path can resize earlier, while its normal path preserves full-resolution processing order.
3. Use operation-aware tiles with overlap/halo for neighborhood filters. Tile dimensions, temporary workspace and worker count must be budgeted together.
4. Preserve editable processing parameters in versioned sidecar/profile data.
5. Use RawTherapee as an image-quality reference for demosaic, highlight recovery, denoise, sharpening and tone/color behavior.

Do not transplant GPL-3.0 code into NewDay without an explicit licensing decision. Prefer independently licensed libraries or isolated optional components; record provenance per file.

Sources: RawTherapee current `rtengine/simpleprocess.cc` normal/fast pipeline; RawTherapee internal workflow reference; project source and documentation.

### RapidRAW — responsive GPU-first interaction

What to adopt:

1. Keep image data GPU-resident across repeated interactive adjustments whenever the selected operations and memory budget justify it.
2. Use Rust for orchestration and WGSL/wgpu for portable GPU kernels.
3. Make CPU/GPU boundaries explicit; do not assume every operation belongs on the GPU.
4. Prioritize interactive preview updates and avoid UI stalls caused by synchronous full-resolution readbacks.
5. Keep AI execution as a separate backend boundary rather than entangling it with core RAW color science.

RapidRAW's own documented pipeline includes CPU stages, GPU stages and explicit transfer boundaries. Its project README also cautions that it prioritizes a fluid creative workflow rather than absolute color precision and is less mature than Lightroom, RawTherapee and darktable. Therefore NewDay should combine its interaction model with RawTherapee-grade validation and Lightroom-style document workflow, not copy its quality trade-offs.

Sources: RapidRAW Rendering Pipeline technical reference; RapidRAW README; RapidRAW wgpu renderer engineering article.

## Target NewDay architecture

The core should be a compact, modular image engine with a Lightroom-like application model above it:

```
Photo Workspace / Desktop UI
  Application Core
    Catalog + Asset Identity
    Document + Edit Recipe + History/Snapshots
    Preview Manager + Export Jobs
  Develop Engine
    RAW Develop Pipeline
    Raster Develop Pipeline
    Shared scene-linear image operations
    Masks / local adjustments (later)
  Render Coordinator
    CPU tile scheduler + cancellation + quality tiers
    Incremental graph + ROI + cache
    GPU backend for supported operations
  I/O and Color Boundaries
    Rawler/LibRaw adapter
    DNG/DCP camera characterization
    ICC display/output transforms
    JPEG/TIFF/PNG writers
```

The GPU graph is an implementation detail inside the render coordinator. Do not let GPU DAG design dictate the whole product architecture.

## Work required before calling the image core usable

### Gate 1 — end-to-end RAW development (highest priority)

Build one real, deterministic path:

1. Decode a pinned native RAW fixture.
2. Apply active-area and sensor-level handling without clipping.
3. Apply camera white balance in the correct sensor/camera domain.
4. Demosaic with explicit algorithm and edge policy.
5. Apply validated camera characterization to the declared scene-linear working space.
6. Apply exposure and a minimal tone/color transform.
7. Apply orientation/crop and explicit output/display transform.
8. Produce a raster preview and a full-resolution output buffer.

The current code has pieces of this path, but no repository evidence yet proves the complete sequence and numerical/color semantics end to end. Build the first integration test around a neutral target/chart capture if available; otherwise use deterministic synthetic sensor patterns for stage contracts and a real fixture for decoder integration. Do not use an in-camera JPEG as linear ground truth.

### Gate 2 — color correctness

- Separate camera characterization (DNG/DCP or validated camera matrices) from ICC display/output transforms.
- Complete or explicitly scope unsupported DNG features; never silently approximate rejected profiles.
- Define white-balance order, highlight headroom, transfer functions, clipping policy and alpha semantics.
- Add golden reference tests for intermediate stages, not just final image checks.
- Validate at least one representative native RAW from each target ecosystem (Canon, Nikon, Sony) through the rendered path.

### Gate 3 — usable raster output and preview contracts

- Add JPEG, TIFF and PNG writing with bit-depth, orientation and ICC embedding tests.
- Define preview quality tiers and cache identity by source fingerprint, recipe/version, profile, ROI, quality and output color context.
- Ensure stale interactive generations are cancelled and never overwrite newer results.
- Ensure export always uses full source resolution and full-quality settings.

### Gate 4 — CPU render reliability

- Harden and measure the existing priority-scheduled tile/ROI execution: verify end-to-end memory bounds, in-flight deduplication policy, cancellation under application render generations and performance baselines.
- Add tile halo/overlap contracts for neighborhood operators.
- Bound peak RAM and temporary workspaces under concurrent jobs.
- Keep a deterministic CPU reference path for every production operation.

### Gate 5 — GPU as an optimization, not a milestone by itself

- Retain the current unary GPU executor where it is reliable.
- Add GPU implementations only for operations with CPU reference parity and measured benefit.
- Avoid full-frame upload/readback between adjacent GPU-capable operations.
- Enable branch execution only when a real develop operation graph requires it and runtime parity/cancellation/memory tests pass.
- Benchmark CPU versus GPU including transfer, allocation, tiling and synchronization costs.
- Keep CPU fallback first-class.

### Gate 6 — Lightroom-like document/application foundation

After the render path is stable, add:
- non-destructive edit recipe with schema/version migration;
- undo/redo history and snapshots;
- source asset identity and sidecar persistence;
- preview cache and background prefetch;
- catalog metadata, ratings and collections;
- batch export and a native Windows desktop shell.

## Definition of “core ready for first usable alpha”

The core is ready only when all are true:

- A Canon, Nikon and Sony native RAW sample each completes decode → develop → output without unsupported metadata being silently guessed.
- A real RAW can be rendered to a correctly tagged TIFF/JPEG/PNG and reopened with the expected orientation, dimensions and profile.
- Exposure/white-balance/tone edits are non-destructive, serializable and reproducible after reopening the edit recipe.
- Interactive preview and full-resolution export share the same operation semantics and differ only by declared quality/resolution settings.
- CPU output is deterministic within documented tolerances; GPU output matches the CPU reference for every GPU-enabled operation.
- Cancellation, cache eviction, low-memory behavior and device loss do not corrupt the current document or leak resources.
- A benchmark records cold decode, first preview, slider update, 1:1 render and export time plus peak RAM/VRAM on a named Windows machine.

Until these gates pass, report the project as an engine prototype with validated subsystems, not a finished RAW core.

## Immediate implementation order

1. Extend the new DNG-only develop path to validated native Canon/Nikon/Sony RAW characterization and golden-stage image-quality tests.
2. Complete raster output encoding and ICC embedding, then define preview quality tiers.
3. Harden and measure the existing CPU graph-tile path: establish end-to-end memory bounds, in-flight deduplication policy, cancellation behavior under real render generations and performance baselines.
4. Expand camera characterization and target-camera image-quality fixtures.
5. Connect existing GPU execution to the same operation contracts; only then decide whether branch-aware execution is actually needed.
6. Add edit recipe/document/history persistence.
7. Add catalog and Windows UI.

This order deliberately moves image correctness and usable editing ahead of further GPU infrastructure work.

## Native RAW color validation gate (2027-01-02)

- Added `docs/NATIVE_RAW_COLOR_VALIDATION.md` to distinguish decoder metadata agreement from validated colorimetric rendering.
- The current five-file Rawler/LibRaw comparison is metadata-only: no LibRaw demosaic, color conversion or image rendering is run. The ~4e-8 D65 matrix agreement is not evidence that the DNG ColorMatrix interpretation is correct for native camera-database entries.
- The native adapter currently reuses DNG ColorMatrix normalization and ColorMatrix-only inverse/CAT processing for Rawler camera-database matrices. This remains an explicit validation risk pending independently sourced neutral/chart RAWs and per-stage golden tests.
- Do not claim accurate or universal Canon/Nikon/Sony color rendering. Current 128x128 crop smoke fixtures prove finite pipeline wiring only.
- Next gate: document matrix field semantics and direction; source licensed neutral/chart RAWs; compare Rawler/LibRaw `cam_xyz`, `rgb_cam`, `ccm`, WB and sensor metadata; add full-resolution per-stage and patch Delta E regressions; revisit use of DNG normalization if provenance does not support it.

## Native RAW geometry implementation gate (2027-01-02)

- The Rawler adapter captures ActiveArea, RecommendedCrop, MaskedAreas and EXIF orientation, but current DNG/native develop functions do not apply these fields. This is a confirmed pipeline gap.
- Implement the operation as a separate checked stage after sensor-domain level normalization and Bayer demosaic, preserving CFA phase and sensor-neighbor halos. Keep all geometry source fields and coordinate spaces distinct.
- Required coverage: rectangle bounds/overflow, non-zero ActiveArea origin, DNG crop versus decoder recommended crop precedence, masked-area exclusion, all eight orientation permutations, and output-to-sensor coordinate mapping.
- The complete ordering and tests are specified in `docs/RAW_PIPELINE.md`; the separate colorimetric validation gate remains in `docs/NATIVE_RAW_COLOR_VALIDATION.md`.


### RAW geometry validity-query hardening — 2027-01-02

The public `is_output_pixel_valid` query now uses widened edge arithmetic, preventing `u32` overflow when callers construct a `RawGeometryTransform` directly with malformed mask rectangles. Regression coverage verifies safe results near `u32::MAX`. This is defensive API hardening; it does not close downstream mask-consumer integration or GPU validity transport.
