## Latest RAW validity propagation state — 2027-01-02

- PR #92 remains open on `work/native-raw-geometry-v1`; RAW-to-CPU source adapter commit `c3c48885b31e987a20d17627f2916e46a5ea3078`.
- `DevelopedRawImage::output_validity_plane()` exposes output-space mask bits. `DevelopedRawTileSource` now implements `TileSource`, validates full-resolution ROI bounds, observes cancellation between rows and transfers RGB plus validity into CPU tiles.
- CPU `TileRgba32f` carries a separate validity plane; crop and CPU cache preserve it, and graph nodes intersect output validity with upstream masks.
- Neighborhood operations have a validity-aware sampling contract. The 3×3 mean regression verifies an extreme masked sample is excluded from the kernel.
- The strict GPU linear-chain path rejects masked inputs because its RGBA-only ABI does not transport validity.
- Latest exact-head CI for `c3c48885`: formatting and isolated cancellation regression passed; DNG-only check and five-camera fixture workflow were still running at last check. Full tests, Clippy and GPU checks remain unconfirmed.
- [ ] Verify source adapter under the full all-features workspace test and Clippy runs.
- [ ] Ensure production graph construction uses this source and source/cache fingerprints include source content, geometry and validity metadata.
- [ ] Audit statistics, all neighborhood operators, preview and export for invalid-sample exclusion; add end-to-end contamination tests.
- [ ] Define GPU validity-plane transport and include it in resident-cache semantics before enabling masked inputs on GPU.
- [ ] Add real-camera pixel-level geometry goldens and independent neutral/chart color validation.
- `main` remains unchanged; PR #92 is intentionally not merged.


## Partial RAW mask geometry — 2027-01-02

- [x] Clip `MaskedAreas` to the selected visible sensor region and transform each overlap into output coordinates for all eight EXIF orientations.
- [x] Expose `RawGeometryTransform.masked_regions`, `sensor_to_output`, `output_to_sensor` and `is_output_pixel_valid`.
- [ ] Integrate validity checks into downstream statistics, neighborhood filters, preview and export paths; do not treat masked RGB values as valid samples.
- [ ] Add end-to-end tests proving masked samples cannot contaminate downstream output or statistics.
- [ ] Continue real-camera pixel-level geometry goldens and the separate neutral/chart colorimetric gate.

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
- Rational crop validation is now implemented: integral SHORT/LONG/RATIONAL pairs are accepted; fractional, malformed, incomplete, zero-denominator and unresolved/out-of-bounds DNG crop metadata fail closed. Fractional/sub-pixel crop remains deferred pending an explicit pixel-edge/resampling contract.

## Native RAW geometry v1 — implementation branch (2027-01-02)

- Branch: `work/native-raw-geometry-v1`; code head `3c74bcf6b76a5585fa50a2f5cfd70f73f1b2819f`.
- Added `raw_geometry.rs` and integrated it after demosaic in both DNG and native RAW develop paths.
- Applies checked ActiveArea selection, a decoder RecommendedCrop only when it is a valid absolute sensor-coordinate rectangle contained by ActiveArea, and all eight EXIF orientations.
- `DevelopedRawImage.geometry` retains the sensor rectangle, crop provenance, orientation, output dimensions and output-to-sensor coordinate mapping.
- Masked areas remain sensor-coordinate metadata. If a masked rectangle intersects the selected visible region, the stage fails closed rather than silently exposing optical-black pixels or treating the mask as a crop.
- Unknown orientation, invalid/out-of-bounds rectangles, dimension mismatch and ambiguous crop/active-area relationships are rejected.
- Unit coverage exercises all eight pixel permutations, non-zero crop origins, sensor mapping, mask overlap and invalid inputs.
- Exact-head Rust/GPU CI `53305363495` and Windows five-camera fixture CI `53305363513` passed on this code head. Formatting, isolated cancellation regression, DNG-only feature check, workspace tests, Clippy, GPU check/tests and five-camera smoke validation succeeded.
- Remaining geometry work: define a consumer-facing mask representation for partial overlaps and add real-camera asymmetric geometry fixtures. Fractional/sub-pixel crop support remains deferred pending an explicit pixel-edge/resampling contract and independent reference fixtures. Neutral/chart color goldens remain a separate mandatory gate.

## DNG isolation guard and post-sync exact-head CI (2027-01-02)

- The native camera profile builder rejects DNGVersion tag 50706. Files carrying embedded DNG profile data must use `develop_dng_*`; they are not silently re-profiled from the decoder camera database.
- Rust core/GPU CI run `53246027758` passed on branch head `516e90b0109a6c4ed92d6d68958aa00488416704`, including the explicit `cargo check -p newday-core --features raw-develop` check without `native-raw-develop`, workspace tests, Clippy and GPU checks/tests.
- Windows native RAW fixture workflow run `53245787603` passed on code head `77877cd3fbb69dc26407a77dce0e4d44aba27572`; this code was included unchanged in the later branch head `516e90b0109a6c4ed92d6d68958aa00488416704`.
# Roadmap

Updated 2027-01-02. Latest code merge in `main`: PR #91, squash merge `2ee10c05b99bee95e254072b13c1c7a5225b80af`. Native RAW A/D65 profile v1 is in `main`. Current geometry work is on `work/native-raw-geometry-v1`; PR #92 remains open at `ba70546e40b55b23b46bfd3895fa3d6bf3d79e98`. Exact-head Rust/GPU CI `53322695487` and five-camera metadata validation `53322688946` passed, including the all-orientation/non-zero-origin pixel regression. Next gates: expand real-camera asymmetric geometry fixtures, define partial-mask output semantics, and retain neutral/chart tests as the color-accuracy gate.

## Native RAW decoder metadata audit — result and next gate

- [x] Five-file native Canon/Nikon/Sony audit completed in Windows workflow `53046990007`; artifact `18362009740` contains the SHA-256 manifest and `RAW-CAMERA-METADATA-AUDIT.txt`.
- [x] Canon EOS R CR3, Canon EOS 5D Mark IV CR2, Canon EOS D60 CRW, Nikon Z6III NEF and Sony a7 III ARW all decode to a single-plane 2×2 RGGB mosaic.
- [x] All five report finite, positive Rawler RGB white-balance multipliers. The fourth RGBE slot is `NaN` (unused E plane); NewDay validates RGB separately and marks RGB WB applicable only for the matching single-plane RGB Bayer layout.
- [x] The final audit report confirms `WB_NEW_DAY_WB_RGB_APPLICABLE=true` and `WB_STATUS=present` for each of the five cameras.
- [x] Rawler's 4×3 `xyz_to_camera` remains zero-filled across all five. Its two finite/nonzero 3×3 `color_matrix` entries for illuminants A(17) and D65(21) originate from Rawler's camera database; do not treat them as proven native render transforms or DNG ColorMatrix tags.
- [x] Exact-head Windows Rust/GPU CI passed on `a0026137c7f25eeea05fb7605f1d1eabf69cadd2`: formatting, cached cancellation regression, workspace tests, Clippy, GPU feature check and GPU feature tests. Native fixture workflow passed on the same head.
- [x] PR #87 merged by squash into `main` as `75d2feefbbb3c7e213073ca0447b12f3d22879e0`.
- [x] Post-merge Windows Rust/GPU CI run `53047774723` passed on merge commit `75d2feefbbb3c7e213073ca0447b12f3d22879e0`: formatting, cancellation regression, workspace tests, Clippy, GPU feature check and GPU feature tests.
- [x] Main documentation-sync commit `9005f48095c8940c6323ead36016b5b617676059` passed Rust core CI run `53048094051`.
- [x] Compare Rawler 0.8.0 with LibRaw 0.22.3 on the same five SHA-pinned files. All five decode in both; D65 camera matrices agree to within approximately `4e-8` maximum absolute difference. LibRaw is CI-diagnostic only, not a NewDay runtime dependency.
- [x] Add an opt-in `native-raw-develop` profile adapter on `work/native-camera-profile-v1`: explicit A(17)/D65(21) matrix selection, per-matrix `DecoderCameraDatabase` provenance, 3-channel RGB Bayer validation and fail-closed handling for missing/duplicate/extra illuminants.
- [x] Windows native scene-linear smoke test passed on all five pinned files (128×128 top-left sensor crop); artifact `Windows fixture artifact from run `53245787603``.
- [ ] Add neutral/chart reference imagery and per-stage golden tests before asserting native color rendering accuracy. Current smoke tests prove finite output and wiring, not colorimetric image quality.
- [ ] Expand validation beyond these five files to other camera models and RAW compression modes. Do not claim universal Canon/Nikon/Sony support.
## Rawler 0.8.0 matrix provenance audit — findings and safety gate

- [x] Pinned source inspection confirms `Camera::update_from_toml` loads each camera-database `color_matrix` table entry into a `HashMap<Illuminant, FlatColorMatrix>`. The values in the five fixture reports therefore originate from Rawler's bundled camera database, not from per-file embedded DNG profile tags.
- [x] The corresponding camera TOMLs contain `A` and `D65` tables but no source/provenance annotation that establishes the measurement source, matrix basis, precision, normalization convention or target colorimetric reference.
- [x] Rawler's legacy `RawImage::develop_params()` selects `.color_matrix.values().next()` and labels it `D65` with a `TODO: need CAT` comment. Do not copy this selection rule: map iteration order is not an illuminant contract and it discards the original key.
- [x] Rawler's `xyz_to_cam` is a separate 4×3 field; it is documented in source as XYZ→camera RGBE and is all-zero for the five native fixtures. It is not a fallback matrix.
- [ ] Do not pass camera-database matrices into the DNG `rawcolor` profile builder or create a native camera-to-working transform until source, direction, precision, white-point/illuminant semantics, channel order, camera/mode identity and WB domain are independently established.
- [ ] Compare the exact five SHA-pinned fixtures with a second decoder. Initial diagnostic target: LibRaw 0.22.3 metadata only; no LibRaw runtime dependency or pixel rendering integration is planned in this step.
- [ ] Promote only if the alternate decoder provides independent, consistent camera metadata and per-camera neutral/chart golden tests pass. Otherwise retain extraction-only support and fail closed.

## Native RAW profile adapter v1 — branch validation

- [x] Added `native-raw-develop`, separate from `raw-develop`; the existing DNG path remains unchanged and is still the only native develop path in `main` until this branch merges.
- [x] Added `RawMatrixProvenance` to each `RawColorMatrix`. The native adapter accepts only Rawler camera-database provenance and exactly one A(17) plus one D65(21) matrix; it never chooses `.values().next()` and never re-labels an unknown illuminant.
- [x] Reused the guarded DNG ColorMatrix normalization and illuminant-temperature helpers, then built an explicit dual-illuminant `rawcolor::CameraProfile`. No ForwardMatrix or CameraCalibration is synthesized.
- [x] Added `develop_native_raw_frame` / `develop_native_raw_path`. WB is applied to normalized CFA samples before demosaic; As Shot requires validated RGB gains; manual Kelvin/Duv does not require As Shot gains.
- [x] Exact-head Windows Rust/GPU workflow `53246027758` passed: formatting, cancellation regression, workspace tests, Clippy, GPU feature check and GPU feature tests.
- [x] Exact-head Windows five-camera workflow `53245787603` passed; artifact `Windows fixture artifact from run `53245787603`` reports `NATIVE_PROFILE_STATUS=developed_scene_linear` for EOS R CR3, 5D Mark IV CR2, D60 CRW, Z6III NEF and a7 III ARW.
- [ ] Remaining validation: neutral/chart golden images, full-resolution stages, alternative camera modes/compression variants, active-area/crop/orientation and visual comparisons. The 128×128 sensor crop is smoke coverage only.
## Core foundation

- [x] Establish Rust workspace and core crate.
- [x] Define RAW sensor/decoder boundary and metadata validation.
- [x] Define explicit linear/encoded sRGB types and transfer functions.
- [x] Define deterministic DAG ordering, descendant invalidation and cache identity.
- [x] Add Windows CI for formatting, tests and Clippy.
- [x] Add optional Rawler decoder adapter and real Nikon D850 fixture coverage.
- [x] Add optional raster decoding and Little CMS ICC adapter.
- [x] Add bilinear and Malvar-He-Cutler Bayer demosaic; optional isolated RCD adapter.
- [x] Add deterministic ROI tile planning, backward ROI propagation and halo correctness coverage.
- [x] Add bounded CPU tile cache and priority-aware CPU scheduler with cancellation.
- [x] Add graph-node CPU tile execution.

## GPU engine

- [x] Define backend-neutral GPU adapter, capability, buffer-layout, allocation and readback contracts.
- [x] Add optional wgpu 31.0.1 backend and RGBA32F exposure compute kernel with CPU parity coverage.
- [x] Add low-level GPU-resident RGBA32F tile ownership, repeated in-place exposure dispatch and explicit readback.
- [x] Define typed graph GPU operation registry and fingerprint-checked per-node parameter contract (PR #8).
- [x] Compile requested processing subgraphs into deterministic CPU/GPU schedules with explicit transfer boundaries and logical resource lifetimes (PR #8; planner only).
- [x] Add low-level out-of-place RGBA32F dispatch and sequential resident output primitives (PR #8).
- [x] Execute a validated unary RGBA32F graph chain entirely on GPU without intermediate host readback (PR #9; strict single-source, zero-halo scope).
- [x] Integrate the bounded GPU-resident intermediate cache into the strict unary zero-halo linear-chain executor (working branch `work/gpu-linear-cache-integration-v2`; GPU fan-out remains disabled).
- [ ] Add global VRAM budget, safe eviction and cancellation-safe retirement.
- [ ] Add device-loss recovery and deterministic CPU fallback.
- [ ] Expand GPU operator coverage after shared CPU/GPU parity fixtures are established.
- [ ] Measure full-pipeline latency, transfer volume, peak VRAM and CPU/GPU utilization.

## GPU allocation and retirement milestones

- [x] Remove infallible handle cloning and serialize handle creation against final-owner retirement (PR #11).
- [x] Pin both input and output allocations before out-of-place dispatch and retain the leases until the accepted submission is recorded on both resources (PR #12).
- [x] Add durable recovery for an accepted submission if registration itself fails despite its leases (PR #13).
- [x] Add a device-owned asynchronous retirement queue with explicit tickets, out-of-order completion and safe final-owner fallback (PR #14).
- [x] Add process-unique GPU device-owner generation identity and reject cross-generation retirement/dispatch (PR #16; Windows CI #858 passed on exact head `a6db7b100c45e343c7f71174afc8d7d37a7563ea`). This is not complete stale-handle invalidation or device-loss recovery; those remain follow-on work.
- [x] Add cooperative cancellation to the strict GPU linear-chain executor (PR #22; cancellation does not interrupt already-submitted native commands).
- [x] Verify cancellation after an accepted dispatch synchronizes both input/output allocations and skips readback (PR #24).
- [x] Add planner regression coverage for disabled-node aliases extending the shared physical resource through its last consumer (PR #25).
- [x] Add runtime preflight regression proving aliased fan-out is rejected before any GPU backend work (PR #27).
- [ ] Add executable multi-branch CPU/GPU parity and runtime alias/output-retention coverage before fan-out.

## Image quality and application

- [x] Add an explicit DNG profile dimension-validation gate for 3/4 ColorPlanes (PR #72; parser API only, caller-supplied count).
- [ ] Wire ColorPlanes from real RAW/DNG metadata and verify parsed matrices against real-camera reference fixtures.
- [ ] Complete DNG/DCP profile interpretation and dual-illuminant interpolation.
- [ ] Integrate camera characterization into RAW decode/develop using a verified DCP-capable implementation; do not treat the generic raster ICC adapter as DCP support.
- [ ] Add transform caching and broader ICC profile support.
- [ ] Add additional high-quality Bayer and X-Trans demosaic methods.
- [ ] Implement non-destructive document/history persistence.
- [ ] Implement preview, viewport and export render requests.
- [ ] Select and implement native Windows shell, editor UI, export queue and MSI packaging.


## Recent update — PR #17 merged

- PR #17, `work/color-pipeline-port-v1`, was merged into `main`.
- Merge commit: `5c1d24d0890518d49d33910d8d9e3a8e31995775`.
- Adds explicit sRGB transfer helpers and a thin Little CMS RGB-float transform adapter behind `icc-lcms2`.
- This is not DCP interpretation, camera characterization, dual-illuminant interpolation or complete RAW output color management.

## Current continuation — PR #16 (verified CI; synchronization pending)

- PR #16: https://github.com/stmastering/NewDay/pull/16
- Branch: `work/gpu-device-generation-v1`.
- Current observed head: `a6db7b100c45e343c7f71174afc8d7d37a7563ea`.
- Windows CI run #858 (`52385988405`) passed formatting, workspace tests, Clippy, GPU feature check and GPU feature tests on this exact head.
- PR #16 was superseded and closed without merging; do not reopen or merge its stale divergent branch.
- Device-generation ownership is not equivalent to full device-loss recovery. GPU fan-out remains disabled.


## PR #20 — resident GPU device-generation lifetime (merged 2026-12-29)

- PR: https://github.com/stmastering/NewDay/pull/20
- Merge commit: `7c9591eea1cc6eb269a895389cea0fb4f6114abf`.
- Final PR head: `02594fcc520218641b5176abdcfab684b5fd3254`.
- Resident allocations are stamped with the exact `GpuDeviceGeneration` and shared activity gate belonging to their owner.
- Retirement rejects a resource from a different owner generation even when the backend `Arc` is reused.
- Resident upload, dispatch, output allocation and readback acquire an activity read guard. Invalidation takes the write side, waits for admitted operations to finish and rejects subsequent operations. Dropping the owner invalidates surviving handles; retirement remains available to drain old resources.
- Windows PR CI #907 and post-merge main CI #908 both passed formatting, workspace tests, Clippy, GPU feature check and GPU feature tests.
- This does not detect native device loss, recreate a wgpu device, recover work or implement CPU fallback. Fan-out remains disabled.


## PR #22 — cooperative GPU-chain cancellation (merged 2026-12-29)

- PR: https://github.com/stmastering/NewDay/pull/22; merge commit: `bb2592371275313ee8f99d57646534f0e7eeaf7d`.
- Final head `ab450596dcee8d896670c874ce7a00ad0ae355a0` passed Windows CI #924 and #925: formatting, workspace tests, Clippy, GPU feature check and GPU feature tests.
- `GpuLinearChainExecutor::execute_cancellable` uses the existing scheduler token; `execute` remains a compatibility wrapper. Cancellation is cooperative and does not interrupt native work already submitted.
- GPU fan-out remains disabled. Multi-branch CPU/GPU parity, cache pins, VRAM budget/eviction and device-loss recovery remain outstanding.


## PR #23 — GPU status documentation (merged 2026-12-29)

- Merge: `9ee73c6884d84a1a82f82774ff969b3f3a75e906`.
- Updated `GPU_ENGINE.md`, `ROADMAP.md` and `SESSION_HANDOFF.md` to record PR #22 and clarify the cooperative-only cancellation boundary.
- Windows CI #927 passed on PR head `c163808d4170191c7530c31c4fee3b51a04590d3`.

## PR #24 — post-dispatch cancellation regression (merged 2026-12-29)

- Merge: `33849688c57262b8e9f87d58a6c34c72fe82798d`.
- Adds a deterministic test that cancels immediately after a mock GPU dispatch is accepted; confirms both referenced allocations are synchronized, no readback occurs and both buffers are released.
- Windows CI #931/#932 passed on exact PR head `c73b01b48cbe329af84bb696540c1b0edbce21c8`.
- Post-merge Windows CI #934 validates current `main`.


## PR #25 — aliased GPU last-consumer planner regression (merged 2026-12-29)

- PR: https://github.com/stmastering/NewDay/pull/25; merge commit: `348121fa2bbcf9e332bbbbe706c2f7913ebd6e3f`.
- Adds a regression case where a disabled passthrough aliases a GPU-resident node while a sibling branch consumes the same physical resource. The planner must retain that resource through the terminal consumer reached via the alias and schedule the CPU-boundary readback against the physical resource.
- Windows CI passed on the exact PR head `3c68b21b1423e2e2fcad3083854ecc34ed554866` (format, tests, Clippy, GPU feature check and GPU feature tests).
- This validates planner lifetime accounting only; it does not enable runtime fan-out.

## PR #27 — aliased fan-out preflight rejection (merged 2026-12-29)

- PR: https://github.com/stmastering/NewDay/pull/27; merge commit: `6659f0df8a0a921f99c7fc8f21546c6526072c9d`.
- Adds a runtime regression graph with a disabled alias, sibling GPU branch and two-input join. The strict unary executor rejects it during preflight with `NotLinearChain`.
- Confirms the rejected graph performs zero uploads, allocations, dispatches or readbacks and leaves no backend buffers behind.
- Windows CI passed on the exact PR head `018eab8ce1ee6a0967282d3b87f1492cfbd5bc98`.
- General fan-out remains disabled; multi-branch execution and parity are still required.


## GPU allocation budget — PR #33 (in progress; do not mark complete yet)

- [x] Add checked reservation/accounting primitives (PR #29; not merged independently).
- [x] Define generation-scoped budget contract and correct its unit/accounting test expectations (PR #32; Windows CI #985 passed on the corrected head; not merged independently).
- [x] Attach reservations to graph resident upload and output allocation paths on the PR #33 work branch.
- [x] Retain resource charges through resident allocation lifetime and release them only after confirmed native release.
- [x] Add temporary `ImageExecutor` upload-buffer accounting.
- [x] Pass the complete Windows CI matrix on exact head `8a3dfe4bb8e195d9eb34554747d9769df9af95ab` (run #1056: formatting, workspace tests, Clippy, GPU feature check and GPU feature tests).
- [x] Add regression coverage for confirmed native release and ambiguous release failure retaining budget charges; review descriptor-rejection and owner-drop paths.
- [ ] Complete final diff review, update PR #33 from draft, and merge the integrated implementation; then close overlapping PR #29 and #32 as superseded.
- [ ] Extend accounting to GPU cache pins, in-flight submissions and deterministic eviction; never evict live or pinned allocations.
- [ ] Add device-loss recovery and deterministic CPU fallback.
- [ ] Add executable multi-branch GPU graph runtime only after resource lifetime and CPU/GPU parity gates pass.

PR #33 status at documentation time: draft; latest code head `80b6293f09b8d3ee0e1d0377fcc90c8966e82ffb`; Windows Actions run #1025 (ID `52426224055`) pending. Implementation items checked above describe committed code scope, not CI-verified completion.


## GPU resident cache ownership — PR #34

- [x] Add a generation-scoped bounded LRU cache with explicit cache pins and deterministic eviction order.
- [x] Return evicted allocations to the caller without bypassing device-owned retirement.
- [x] Cover LRU/capacity behavior, pin-protected retirement and cross-generation rejection with tests.
- [ ] Integrate the cache with graph tile/cache lookup, resource pin/lease and in-flight submission lifecycles.
- [ ] Add robust caller-side retirement retry/reconciliation after external pins and leases are released.
- [ ] Extend allocation coverage across remaining backend paths and design device-loss recovery.
- [ ] Only after those safety gates, implement executable GPU multi-branch/fan-out with CPU parity.

PR #34 code head `d01e637fc4ad0d34a758c5f6dccceb2ab469cd8b` passed Windows CI runs #1074 and #1075 (format, workspace tests, Clippy, GPU feature check and GPU feature tests). The cache is an ownership primitive, not complete VRAM management or graph-executor integration.


## GPU cache lease and retirement retry — work branch `work/gpu-cache-retirement-v1`

- [x] Add an explicit cache-hit API returning both a cache pin and a read lease.
- [x] Add a generation-scoped retirement backlog that retains rejected evictions and retries them after external handles are released.
- [x] Add regression coverage proving a live pin/read lease defers retirement and the same allocation is later accepted and released.
- [ ] Integrate the cache and backlog with the GPU execution boundary, including submission lifetime and cache-key construction.
- [ ] Add cache-hit numerical/output parity tests and miss/upload/insert tests at the executor boundary.
- [ ] Extend allocation coverage across remaining backend paths and design device-loss recovery.
- [ ] Only after those safety gates, implement executable GPU multi-branch/fan-out with CPU parity.

The new primitives do not change the execution boundary: `GraphTileExecutor` remains CPU-backed and `GpuLinearChainExecutor` remains unary/zero-halo. They are not yet wired into either executor.

## Recent GPU cache prerequisite — PR #36

- [x] Add non-destructive resident snapshot readback for source tiles and intermediate outputs; preserve the allocation for later GPU consumers and verify with a mock-backend regression test (PR #36).
- [x] Integrate the existing bounded GPU resident cache into the strict linear-chain executor: complete cache identity, hit/miss/upload/insert, read leases retained across accepted submissions, and eviction through deferred retirement (working branch `work/gpu-linear-cache-integration-v2`).
- [ ] Add an explicit deterministic CPU-reference parity fixture before expanding beyond unary zero-halo chains.


## GPU linear-chain cache integration — working branch `work/gpu-linear-cache-integration-v2`

- [x] Integrate the bounded `GpuResidentCache` into the strict unary zero-halo `GpuLinearChainExecutor` with canonical CPU-compatible cache identity.
- [x] Retain cache pins and read leases across the full consumer interval and route eviction through deferred device-owned retirement.
- [x] Use non-destructive terminal snapshot readback to preserve resident cache entries.
- [x] Add a repeated-execution regression proving cached intermediates are reused without a second upload or dispatch.
- [x] Pass full Windows CI run #1124 on exact head `38bf4ff8f67df435c667533082f7a6358cfe0fdf` (format, workspace tests, Clippy, GPU feature check and GPU feature tests).
- [x] Review the complete five-file implementation/documentation diff against `main`.
- [x] Synchronize documentation and open PR #37.
- [x] Pass final Windows CI #1134 on exact docs-inclusive head `b578010f8c3a23a02f851739d3345c0aa3a8eeb1` (format, workspace tests, Clippy, GPU feature check and GPU feature tests).
- [x] PR #37 merged as `4a29dd93f6d4e134674c4ef26c4a933eb0393168`; post-merge Windows Rust core CI #1135 passed on `main`.

This milestone covers only the strict unary zero-halo GPU linear-chain path. `GraphTileExecutor` remains CPU-backed; GPU fan-out, arbitrary DAG execution, device-loss recovery and comprehensive backend-wide VRAM management remain out of scope.

## Deterministic CPU-reference parity — working branch work/gpu-linear-cpu-parity-v1

- [x] Add an end-to-end CPU GraphTileExecutor reference fixture for the two-pass exposure chain.
- [x] Compare cached GPU output against CPU output for every RGB channel (1e-6 absolute tolerance) and alpha (exact equality).
- [ ] Pass the full Windows Rust core CI matrix on the exact final PR head.
- [ ] Review the final test diff and merge only after exact-head CI is green.

This parity fixture covers only the mock GPU backend and the strict unary zero-halo chain. Expand operator and hardware parity coverage incrementally before enabling fan-out.


## Current continuation — PR #38 CPU-reference parity (2026-12-29)

- PR #37 is merged at `4a29dd93f6d4e134674c4ef26c4a933eb0393168`; post-merge Windows CI #1135 passed on `main`.
- PR #38 adds a deterministic CPU `GraphTileExecutor` reference and compares every RGB channel within 1e-6 plus exact alpha equality against the cached GPU linear-chain output.
- Windows CI #1154 (run ID `52522281752`) passed on code head `19db1c8962493b9e328d91e1284a9e4c9d8fcf13`. The later docs-inclusive PR head must receive its own full CI result before merge.
- The parity fixture uses the mock GPU backend and covers only a two-pass exposure chain. It is not hardware parity, broad operator parity or proof of general DAG correctness.
- Next GPU gates, in order: finish full exact-head validation; integrate allocation-budget accounting with cache pins and in-flight submissions across remaining backend paths; prove deterministic eviction never releases live/pinned/in-flight resources; add device-loss recovery and deterministic CPU fallback; then expand multi-branch runtime and parity.
- GPU fan-out remains disabled. Do not mark the global VRAM manager or device-loss recovery complete based on the existing budget/cache primitives.

## GPU budget-aware cache eviction — working branch work/gpu-budget-aware-cache-eviction-v1

- [x] Expose deterministic least-recently-used eviction from the resident cache.
- [x] Before source upload and each output allocation in the strict linear-chain executor, check the device-generation allocation budget.
- [x] Under budget pressure, evict LRU cache entries and route them through device-owned retirement; retry deferred retirements and poll accepted releases before attempting allocation.
- [x] Add constrained-budget admission coverage that rejects a live-source allocation before overcommit and verifies no leaked cache entries.
- [x] Add pinned-entry coverage using explicit cache pins and read leases: cache entries are removed from ownership, retirement remains deferred and charged while external handles live, then both releases complete after all blockers are dropped.
- [ ] Pass a full Windows Rust core CI run on the exact final docs-inclusive PR head: formatting, workspace tests, Clippy, GPU feature check and GPU feature tests. Previous attempts were cancelled during rustup/toolchain provisioning or when an overlapping run was superseded; no CI failure on the current code head is currently evidenced.
- [ ] Review concurrent/pinned/in-flight behavior and retain safe failure when eviction cannot release enough physical memory.

This is budget-aware admission for the strict unary zero-halo executor, not a complete backend-wide VRAM manager. Eviction removes cache ownership only; outstanding pins, leases and submissions continue to hold physical allocation charges. GPU fan-out remains disabled.


## Validation update — 2026-12-29 (PR #39)

- Windows CI #1206 on code head `dc62fa6e82970dd46001bd42647455a8f8f1ad68` passed formatting and all 174 tests, then Clippy failed because the new pin/lease regression retained an unused local import. The import was removed in `a3057439b44ff90f45770d20efb02221f109ffb9`.
- CI #1210 on `eafa12565d2d16aa08e65f2593d738e10d7086eb` passed formatting but was cancelled during test execution when a newer commit was pushed; do not treat it as a pass.
- Current PR head: `57ffa78a59f0e2516ce852da55a41341f39495bf`. Exact-head CI is #1212 (run ID `52542787552`), currently in progress; the older code-only run #1208 is superseded and not a final docs-inclusive validation.
- PR #39 remains Draft and unmerged; `main` remains at `59bf6b4a76ceb12985da9422789f7948cea5d9bd`.


## CI retry note — 2026-12-29 (PR #39)

- Exact docs-inclusive head `e6c7bf7a77a61634a2863acb8a53805cd6d6d4cd` triggered CI #1213 and #1214; #1214 was cancelled during rustup/toolchain provisioning. These are infrastructure cancellations, not code failures.
- Rerun of CI #1212 attempt 2 is now running on code head `57ffa78a59f0e2516ce852da55a41341f39495bf`, which predates the latest docs-only handoff update. Formatting is green; workspace tests are running. The result cannot satisfy the final docs-inclusive PR gate.
- No new source changes are needed after removal of the unused test import; no Clippy or GPU result is claimed yet.


## Latest validation status — 2026-12-29 (PR #39)

- The full Windows run #1212 on previous head `57ffa78a59f0e2516ce852da55a41341f39495bf` was cancelled during cargo dependency downloads after formatting passed; no test, Clippy or GPU result is established by that run.
- Full docs-inclusive run #1216 (ID `52543243418`) was queued on previous docs head `6aebc4bfc824bceaa37bb14655f6e7b6b13a23ed`. The current PR head is `884ae9099e76baec48eedfaf2623be15857be22b`; a separate exact-head CI is required for this docs-inclusive commit.
- Repeated cancellations occurred during Rust toolchain/dependency provisioning. No code failure is evidenced on the current source head after the Clippy unused-import fix.
- PR #39 remains Draft and unmerged. `main` remains `59bf6b4a76ceb12985da9422789f7948cea5d9bd`. GPU fan-out remains disabled.


## Final exact-head validation — 2026-12-29 (PR #39)

- Supersedes the earlier pending/cancelled-run status above: Windows Rust core CI #1219 (run ID `52543397299`) completed successfully on exact PR HEAD `7ec14ea8c2966b18d11504899eba51ac575fdc62`.
- Formatting, all workspace tests, Clippy, GPU feature check and GPU feature tests all passed.
- [x] Exact docs-inclusive PR head passed the full configured Windows Rust core CI gate.
- This is not a full desktop application/installer build or real-hardware GPU certification. The completed scope remains budget-aware admission in the strict unary zero-halo executor, not a backend-wide VRAM manager. GPU fan-out remains disabled.
- PR #39 is open and Draft at this recorded point; `main` remains `59bf6b4a76ceb12985da9422789f7948cea5d9bd`.


## Device-loss recovery — current implementation stage

- [x] Register wgpu device-lost callback and store a terminal loss reason per backend.
- [x] Expose typed device-loss state through the backend-neutral GPU trait and reject new work after loss.
- [x] Keep resource release available after loss so host-side handles can be retired safely.
- [x] Add a unit test for terminal device-loss state.
- [ ] Integrate backend loss with `GpuDeviceOwner` generation invalidation and retirement policy.
- [ ] Add deterministic CPU fallback for affected graph requests, without reusing stale GPU cache entries.
- [ ] Add recovery/recreation policy and tests for old-generation resources.

Detection is not full recovery. Until the integration gates above pass, callers must treat the lost backend as unavailable and route work through the existing CPU executor explicitly. Do not enable GPU fan-out.


## Device-loss recovery — synchronized status (2026-12-29)

- [x] Register wgpu device-lost callback and retain terminal loss reason.
- [x] Expose typed device-loss error through the backend-neutral GPU trait and reject new work after loss.
- [x] Keep release available after loss for retirement cleanup.
- [x] Add terminal-state unit test; exact original source-head CI passed on `3d1e5d5a294532f7143c3da9622caf2af6c11827` (runs #1240 and #1241).
- [ ] Integrate loss with `GpuDeviceOwner` generation invalidation and retirement policy.
- [ ] Add deterministic CPU fallback for affected graph requests without reusing stale GPU cache entries.
- [ ] Add device recreation and old-generation resource tests.

PR #40's CI optimization was merged as `f5baaa52e951eed80d76014798cb768744b10c96`. The synchronized device-loss branch must pass a new exact-head CI gate before merge. Detection is not recovery; GPU fan-out remains disabled.


## Device-loss recovery — owner integration stage (2026-12-29)

- [x] Observe backend terminal loss in `GpuDeviceOwner` and invalidate the active generation.
- [x] Reject new work guards once loss is reported.
- [x] Drain sealed retirement allocations after device loss without waiting for completion receipts that can no longer arrive; preserve normal completion polling on healthy devices.
- [x] Add mock-backend tests for generation invalidation and loss-safe retirement cleanup.
- [ ] Invalidate or purge stale GPU cache entries and prevent cache reuse across device generations.
- [ ] Add deterministic one-shot CPU fallback for affected graph tile requests.
- [ ] Add explicit device recreation and old-generation lifecycle tests.

The loss cleanup path is limited to allocations already sealed for retirement and verifies that no readers/cache pins remain before abandoning completion receipts. It is not a general force-release path. Exact-head CI is pending; GPU fan-out remains disabled.


## Device-loss recovery — stale-cache invalidation stage (2026-12-29)

- [x] Reject GPU cache hits once the allocation's shared device-activity generation is invalid.
- [x] Preserve stale entries as cache-owned until explicit extraction; do not silently drop native allocations on lookup miss.
- [x] Add `GpuResidentCache::invalidate_stale` to validate owner-generation identity and extract all stale entries in deterministic LRU order for explicit retirement.
- [x] Test device-loss cache miss, extraction, retirement queue completion and ticket state with a mock backend.
- [ ] Add deterministic one-shot CPU fallback for affected graph tile requests; never reuse stale GPU outputs.
- [ ] Add explicit replacement-device creation and old-generation lifecycle tests.

The cache object remains bound to one immutable generation. A replacement device requires a new cache; this stage only prevents stale reuse and provides an explicit ownership-preserving purge path. GPU fan-out remains disabled.


## Device-loss recovery — one-shot CPU fallback stage (2026-12-29)

- [x] Preserve typed terminal `GpuError::DeviceLost` through resident work admission boundaries.
- [x] Add an explicit device-loss classifier; do not treat generic backend errors, preflight failures, cancellation, budget errors or manually invalidated owners as recoverable loss.
- [x] Add a one-shot GPU-to-CPU coordinator using the existing `GraphTileExecutor`.
- [x] Validate CPU request identity against the GPU cache identity and require a single CPU tile for the original ROI.
- [x] Test CPU fallback after injected device loss, CPU source invocation count, generic backend non-fallback and cancelled no-fallback.
- [x] Run exact-head full CI; formatting, workspace tests, Clippy, GPU feature check and GPU feature tests passed in PR #45 CI #1288.
- [x] Add explicit replacement-device creation and old-generation lifecycle tests (PR #46).

CPU fallback is delegated to caller-registered CPU `TileOperation` implementations and CPU `TileSource`; there is no implicit GPU-parameter translation. The coordinator attempts GPU once and CPU once only for a typed terminal device-loss report. GPU fan-out remains disabled.


## Device recreation — core lifecycle management

- [x] Add a backend-neutral lifecycle controller with a caller-provided factory.
- [x] Create and validate replacement backend before swapping active owner; preserve active generation on factory failure.
- [x] Invalidate and retain previous owner after successful replacement; each replacement receives a fresh generation, allocation budget and retirement queue.
- [x] Verify that the new generation rejects old allocations while the old owner can still retire them.
- [x] Retain the old generation until external allocation handles are dropped and retirement queues are drained.
- [x] Add concrete asynchronous wgpu adapter/device re-request factory; install only after successful creation (PR #48).
- [x] Add application-level recovery policy primitive and guard against out-of-order concurrent recreation requests.
- [ ] Validate loss/recreate cycle on real GPU hardware and document backend/device-loss reasons surfaced by wgpu.

The controller does not migrate native allocations. Cached GPU outputs are generation-bound and must be discarded; callers should rerender from CPU source using the one-shot CPU fallback until a replacement GPU generation is active. GPU fan-out remains disabled.


## Device recreation — wgpu backend factory

- [x] Add an async wgpu factory entry point that creates a fresh Instance, adapter, device and device-loss callback.
- [x] Install the fully created backend through `GpuDeviceLifecycle`; do not invalidate or replace the active owner when backend creation fails.
- [x] Keep device creation asynchronous for UI/event-loop safety; retain the sync helper only for non-UI/test callers.
- [x] Add fallback-adapter integration test for generation change, stale native buffer rejection, old-owner retirement and collection.
- [ ] Validate loss/recreate lifecycle on actual integrated and discrete GPUs, including device-loss reason handling and startup/fallback behavior.
- [x] Integrate the async wgpu factory with the generation-safe runtime coordinator.
- [ ] Integrate a desktop application runtime/UI event-loop with async recreation and a visible recovering/unavailable state.

No old GPU allocations are migrated to a replacement device. Callers must rerender from source through CPU fallback until the new generation has been installed. GPU fan-out remains disabled.


## GPU recreation request ordering — working branch (2026-12-30)

- [x] Add monotonic request tickets issued before asynchronous adapter/device creation.
- [x] Reject a completed backend candidate when a newer recreation request has already been issued.
- [x] Preserve the active device generation when backend creation fails.
- [x] Add deterministic tests for stale completion ordering, factory failure, and exactly-once factory invocation.
- [ ] Connect the coordinator to the application runtime/event loop and rebuild generation-bound graph/cache state after installation.
- [ ] Validate loss/recreate cycles on integrated and discrete hardware and expose recovering/unavailable application state.

This is an ordering primitive above the existing `GpuDeviceLifecycle`, not a replacement for it. GPU fan-out remains disabled; old native allocations are never migrated.


## Generation-bound GPU executor state — merged PR #54 (2026-12-30)

- [x] Merge generation-bound executor manager into `main` after exact-head CI #1443 passed on `5947a266605f955e074318e6e7815c352ab27a4e`.
- Merge commit: `5a2d6df10b3152328ff65d7ecdebf9143a75cfeb`.

- [x] Allow graph executors to share the lifecycle-managed device owner.
- [x] Add a manager that constructs a new executor/cache for a new owner and clears the detached executor's cache through its original retirement queue.
- [x] Add regression coverage proving an invalidated generation is not returned as active and a replacement generation gets a distinct executor.
- [x] Extend the regression to populate the old generation's cache, hold an external read lease across replacement, and verify retirement completes only through the original owner after the lease is released.
- [ ] Wire the manager into the eventual desktop runtime/event loop after coordinator installation and drive retirement polling from that loop.
- [ ] Add end-to-end recovery tests that cover in-flight graph work, outstanding resident handles and CPU fallback during device replacement.

The manager does not migrate native allocations. Old executor handles remain generation-bound and become unusable when their owner is invalidated. GPU fan-out remains disabled.

## Device-loss after an intermediate cached pass — working branch (2026-12-30)

- [x] Add deterministic mock coverage where the first GPU graph pass completes and is cached, then the second dispatch reports terminal device loss.
- [x] Verify one-shot CPU fallback renders the original ROI from the CPU source, performs no stale GPU readback, and stale cache ownership is explicitly transferred to the original generation's retirement queue.
- [ ] Exact-head CI initially exposed a regression-test mock-counter mismatch; the mock was corrected to count only `dispatch_into` calls. Exact-head CI is pending again.

This test targets the previously uncovered ordering: device loss after a successful cached intermediate, rather than at the first GPU dispatch. No production behavior is changed until the regression is validated. GPU fan-out remains disabled; no native allocations migrate across generations.


## Device loss after cached GPU intermediate — PR #59 merged (2026-12-30)

- [x] Add deterministic regression: first GPU pass completes and is cached; the second dispatch reports terminal device loss.
- [x] Verify CPU fallback renders the original ROI exactly once and no stale GPU readback occurs.
- [x] Verify stale cached allocation is retired through its original generation owner; no native allocation is migrated.
- [x] Exact-head Windows CI #1485 (run `52726774165`) passed formatting, workspace tests, Clippy, GPU feature check and GPU feature tests on `cf0eeab883cde702329a066b89749dd99bd4730d`.
- [x] PR #59 squash-merged as `e609c52c1e6a21009f67a7dc3008121d3e68bb57`.

This adds regression coverage, not automatic application-level recovery. Desktop event-loop integration and real-hardware loss/recreation validation remain outstanding; GPU fan-out remains disabled.


## Cancellation while consuming a cached GPU intermediate — merged PR #61 (2026-12-30)

- [x] Add a deterministic regression that pre-populates a generation-bound cache entry, then starts a downstream GPU dispatch while holding the cached entry's pin and read lease.
- [x] Cancel immediately after the downstream submission is accepted; verify the submission synchronizes, no additional readback occurs, and the cached intermediate remains valid.
- [x] Clear the cache after the cancelled call returns and verify the allocation retires, proving the execution released its pin/read lease.
- [x] Exact-head Windows CI #1528 (run `52756782216`) passed formatting, the isolated cancellation regression, workspace tests, Clippy, GPU feature check and GPU feature tests on `df52400bd2dda264b63b3d551e76d7b42bb73558`. The initial zero-test filter and Windows stack-overrun investigation are resolved; the suite is serialized in CI.

This covers cancellation during downstream work while an upstream cached allocation is leased. It does not change device-loss recovery policy or enable GPU fan-out.


## PR #61 validation history (resolved)

The isolated regression now runs and exposed a test expectation error: the backend records three synchronizations, not two. Dispatch and readback counts were as expected; the assertion panic poisoned the mock synchronization mutex during unwinding, which caused the secondary Windows stack-overrun termination. A follow-up review caught that the first correction had changed a neighboring test instead of the new cancellation regression. The neighboring test's original count is restored, and the cancellation regression now expects the observed three synchronization events; production code is unchanged.

## Cached GPU cancellation regression — merged (2026-12-30)

- [x] PR #61 merged as `cdc96e96de04682333675de156524f6255d780e7`.
- [x] Exact-head Windows CI #1528 (run `52756782216`) passed formatting, the isolated cancellation regression, workspace tests, Clippy, GPU feature check and GPU feature tests on `df52400bd2dda264b63b3d551e76d7b42bb73558`.
- [x] Verified cancellation after downstream dispatch while the upstream cached allocation was pinned/read-leased; cache retirement completed after execution returned.

This remains regression-test coverage only; no production behavior changed. GPU fan-out remains disabled.

## Device loss during final GPU readback — merged (2026-12-30)

- [x] PR #64 squash-merged as `61c29ac6e0fbb08cefb73b0ffbc0356301a8a7c2`.
- [x] Exact-head Windows CI run `52759936499` passed on `a566f75e0ccbb820841cf79e9dece8ff32237eaf`: formatting, isolated regression, workspace tests, Clippy, GPU feature check and GPU feature tests.
- [x] Verified typed device loss during final resident-output readback after both GPU passes complete and populate cache.
- [x] Verified exactly one CPU fallback render and retirement of both stale cached allocations through their original device owner.

This is test-only regression coverage; production behavior is unchanged. GPU fan-out remains disabled.

## Automatic stale-cache retirement on GPU loss — merged PR #66 (2026-12-30)

- [x] PR #66 squash-merged as `f04833195bdb614e9e8f93c6cdf940f6b0e115a4`.
- [x] Exact-head Windows CI run `52767923657` passed on `3087385590e652f27bd6dc32c209c9bd3444af22`: formatting, isolated cached-cancellation regression, workspace tests, Clippy, GPU feature check and GPU feature tests.
- [x] Typed device loss in the CPU-fallback path now invalidates the failed generation-bound owner, clears stale cache entries and polls/retries deferred retirement before returning the CPU result.
- [x] Dispatch-loss and final-readback-loss regressions verify automatic cleanup by production code; stale cache entries and mock native buffers are gone after fallback.

Outstanding external pins, leases and submissions remain protected by deferred retirement. GPU fan-out remains disabled.


## DNG camera-profile metadata — merged PR #69 (2026-12-30)

- [x] PR #69 squash-merged as `9a5edccbd80e41b6cc71e84726a6a5f20dffb511`.
- [x] Typed extraction for ColorMatrix1/2, CameraCalibration1/2, ForwardMatrix1/2, AnalogBalance, AsShotNeutral, BaselineExposure and CalibrationIlluminant1/2.
- [x] Validate TIFF value types, rational denominators, matrix/vector dimensions (including square 3×3/4×4 CameraCalibration), finite/positive values, duplicate tags and required illuminant associations.
- [x] Exact-head Windows CI #1578 (run `52783386404`) passed on `631a28f72a1ecf8d06dee6d61e19d164f3a3aae4`: formatting, isolated cached cancellation regression, workspace tests, Clippy, GPU feature check and GPU feature tests.
- [ ] Validate parsed DNG matrix dimensions against sensor channel count and add reference-fixture assertions for representative camera metadata.
- [ ] Implement DNG-defined dual-illuminant interpolation and camera-matrix composition with independently verified numeric fixtures.
- [ ] Implement profile hue/saturation maps and look tables; connect camera characterization to the scene-linear working-space boundary.

This stage interprets metadata only. It does not apply camera matrices, perform interpolation or claim complete DCP support. PR #69 post-merge `main` CI passed in run `52784630604`; PR #70 documentation sync merged as `4e914743dc8cb5f2e56d1a96acf7b0dab027c46d`, and PR #71 corrected the final CI record (main run `52788079140` passed). Keep the existing RAW sensor boundary and demosaic outputs unchanged until the numerical transform is independently validated.


## DNG profile dimension validation — PR #72 (merged)

- PR #72 merged as `840534b8b45a627c3ab7c2362a96edd3aa6f420d`; exact-head CI run `52788548004` passed formatting, isolated cached-cancellation regression, workspace tests, Clippy, GPU feature check and GPU feature tests.
- Adds `DngProfileMetadata::validate_color_planes(n)` to check all present ColorMatrix/ForwardMatrix (3×n), CameraCalibration (n×n), AnalogBalance and AsShotNeutral (n) fields against a caller-supplied DNG ColorPlanes count.
- Supports the currently modeled 3- and 4-plane camera spaces. This does not infer ColorPlanes, parse ReductionMatrix tags, interpolate illuminants or apply any camera transform.
- Next: connect the authoritative count from RAW/DNG metadata and validate real camera fixtures before implementing matrix composition. Post-merge `main` CI run `52799914807` is still running; do not mark the merge's main-branch CI complete until it passes.


## DNG CFA plane-count source — PR #75 (merged 2026-12-30)

- [x] PR #75 squash-merged as `e6bc70b925623115a029c8efd742d055110e5155`.
- [x] Added `cfa_plane_color_count(dng_tags)` to derive a 3-/4-plane count from the BYTE count of DNG tag `CFAPlaneColor` (50710), whose count is defined as `ColorPlanes`.
- [x] Missing tag returns `None`; the helper does not guess defaults or treat absence in proprietary NEF metadata as evidence of a three-plane camera space.
- [x] Exact-head Windows CI run `52800466471` passed formatting, isolated cached-cancellation regression, workspace tests, Clippy, GPU feature check and GPU feature tests on `8a8a66d342f7ca4748d27a1d3f5b5f19b55f875f`.
- [ ] Next: connect this helper at the DNG profile validation boundary and exercise it against real DNG fixtures; keep proprietary NEF camera-plane interpretation separate unless the decoder exposes an authoritative source.

The merge commit has no matching `push` workflow run returned by the Actions query; do not claim a separate post-merge main-branch code CI pass.


## DNG-aware ColorPlanes integration — PR #77/#78 merged; fixture retry PR #79

- [x] PR #77 squash-merged as `3650ce92f630de57844cdd56ac678bbcbe34dca2`.
- [x] Added `dng_color_plane_count(tags, has_cfa)`: requires a four-byte BYTE `DNGVersion` tag 50706 before interpreting DNG-specific metadata.
- [x] Resolve `ColorPlanes` from the BYTE count of `CFAPlaneColor` (50710); apply the DNG default three-plane mapping only for an identified DNG CFA image when the optional tag is absent.
- [x] Added `DngProfileMetadata::from_dng_tags` to resolve the count, parse profile tags and validate matrix/vector dimensions in one operation.
- [x] Exact-head Windows CI run `52826086838` passed formatting, isolated cached-cancellation regression, workspace tests, Clippy, GPU feature check and GPU feature tests on `19f32d76ca94f5932177cba4c547cecb1e8fb0cf`.
- [x] Real decoder-to-profile path validated against a CC0 Ricoh GR III DNG fixture in Windows CI run `52831963099`.
- [x] Exact-head Windows Rust/GPU matrix passed on code commit `e20e1d35aa7cea2b1545724d903a99f88656f5bd` in run `52832439262`; real DNG fixture run `52832439324` also passed.

A source review found that Rawler 0.8.0's DNG decoder constructs `RawImage` with an empty `dng_tags` map. Merged PR #78 (`ef50baa45acc348925d306c691fd50c05aa2b46c`) corrects this by parsing the DNG TIFF IFD tree through Rawler's public `GenericTiffReader`, then merging any additional tags supplied by Rawler. The real Ricoh GR III DNG (6112×4064) decodes as CFA; the fixture omits optional `CFAPlaneColor`, and NewDay correctly resolves the DNG default to three planes. Eight tags reach the typed profile parser, including both nine-coefficient ColorMatrices and illuminants 17/21. PR #78's exact-head Rust/GPU matrix and DNG fixture test passed. The post-merge combined fixture workflow then hit a transient raw.pixls.us connection timeout before downloading the first Nikon NEF; no decoder test ran. PR #79 adds bounded retry/backoff to the CC0 fixture downloads. Because raw.pixls.us remained unreachable across all five attempts, the combined external-fixture workflow is kept on scheduled/manual dispatch rather than gating code PRs or every main push; exact fixture validation remains available when the host recovers. Metadata-only: no matrix composition/interpolation, demosaic, RAW sensor boundary or GPU execution behavior changes.


## DNG camera color processing — upstream evaluation (2026-12-31)

- [x] Confirm DNG tag extraction from real Ricoh DNG and full post-merge Rust/GPU CI after PR #79.
- [x] Evaluate upstream `rawcolor 0.1.1` and integrate its guarded three-plane ColorMatrix/AnalogBalance path; its ForwardMatrix path remains gated pending complete DNG white-balance parity.
- [x] Confirm Rawler 0.8.0 public TIFF reader is used for typed DNG tag extraction; retain LGPL-2.1 notices and prefer public APIs.
- [ ] Establish a separate 4-plane path covering ColorPlanes, CameraCalibration, ForwardMatrix and ReductionMatrix with independent reference fixtures.
- [ ] Compare CPU outputs against Adobe DNG SDK reference behavior before wiring camera-to-working-space transforms into the render graph.


## DNG color characterization

- [x] Add an opt-in three-plane adapter using upstream `rawcolor 0.1.1` for ColorMatrix, dual-illuminant interpolation and AnalogBalance.
- [x] Reject profiles with ForwardMatrix until full DNG white-balance transform parity is verified; reject unsupported illuminants and four-plane profiles explicitly.
- [x] Pass full Windows CI run #1759 (`52936656506`) on exact code head `df64b454ccfde112c2c6523b0b216bcb49e369ee` (format, isolated regression, workspace/all-features tests, Clippy, GPU check and GPU tests).
- [x] Run the manual CC0 Ricoh GR III fixture workflow with `dng-color` enabled; workflow #17 (`52942039831`) passed on exact head `28dea984295f873811735ee10a735b437b768c47` and the adapter returned finite coefficients.
- [ ] Validate fixture numerical output against an independent Adobe DNG SDK reference before merge.
- [ ] Implement and validate ForwardMatrix handling using the complete DNG formula, including white-balance normalization.
- [ ] Add CameraCalibrationSignature matching before enabling CameraCalibration application.
- [ ] Parse and implement DNG ReductionMatrix and full four-plane matrix handling.
- [ ] Extend DNG metadata coverage for three-illuminant profiles and profile hue/saturation/look tables.
- [ ] Keep camera characterization CPU-authoritative until reference parity is proven; GPU fan-out remains disabled.


## Target camera validation policy (2026-12-31)

NewDay's target camera ecosystem is **Canon, Nikon and Sony only**. Build a model/format/compression fixture matrix for native Canon CR2/CR3 (legacy CRW only if practical), Nikon NEF/NRW, and Sony ARW/SR2/SRF. Include multiple generations and compression modes, and pin fixture provenance, license and SHA-256. Do not claim universal brand support from one camera sample.

The Ricoh GR III DNG sample is a generic DNG parser/profile smoke test only. It is not a target camera and is not evidence of Canon/Nikon/Sony RAW support. Keep generic DNG-container tests distinct from native-camera decode and camera-color validation. Next validation increment: acquire/pin CC0 native fixtures for Canon, Nikon and Sony; retain the existing Nikon D850 NEF corpus; test each supported format/model on Windows. Public CC0 sample inventory includes Sony a7 III ARW, Canon EOS R CR3 and Nikon Z6/Z6III NEF in the sample corpus catalog; verify the exact current release manifest and hashes before pinning files.


## Native target-camera fixture suite — 2026-12-31

- [x] Add an ignored Rawler integration test for pinned native Canon CR3/CR2/CRW, Nikon Z6III NEF and Sony a7 III ARW samples.
- [x] Add scripts/validate-target-camera-fixtures.ps1 with release asset SHA-256 verification and a generated fixture manifest.
- [x] Separate generic Ricoh DNG parser smoke validation from Nikon D850 native RAW validation; DNG tests are not camera-support evidence.
- [ ] Execute the new five-file suite on Windows and record exact per-file decoder outcomes. Do not claim support for a format/model until the decode test passes.
- [ ] Expand each vendor matrix across newer/older bodies, bit depth, lossless/lossy/uncompressed modes and crop/small RAW modes where available.


## DNG numerical parity gate — update 2026-12-31

- [x] Add an independent scalar interpolation assertion to the real CC0 Ricoh GR III DNG fixture test.
- [x] Execute the focused manual DNG fixture workflow against a real file (workflow #19, run `52949928603`). The RAW decode and typed profile extraction completed, but the scalar reference failed at [0][0] for 5000 K: actual 0.6258625671863056 vs expected 0.6259451518811678 (Δ ≈ 8.26e-5).
- [ ] Diagnose whether the discrepancy is caused by matrix/illuminant ordering, CCT derivation, AnalogBalance composition or the scalar reference implementation. Add diagnostic values and an independently sourced expected matrix before changing production math.
- [ ] Rerun the manual DNG workflow on the current PR head after the correction; do not infer success from the older run #17, which only asserted finite coefficients.
- [ ] Keep PR #81 unmerged until real-fixture scalar parity is demonstrated. Passing standard Rust/GPU CI is necessary but not sufficient.


## DNG numerical fixture gate — result update 2026-12-31

- [x] Correct the fixture's scalar reference to use the illuminants' derived CCT values rather than nominal Kelvin labels.
- [x] Run the focused Windows DNG workflow on exact adapter-branch commit `d9677b317d76fc4de734bfbf7957665766128964`: run `52974381526` passed. The pinned Ricoh GR III DNG decoded as 6112×4064 CFA, three color planes, both 3×3 matrices and illuminants 17/21; scalar reciprocal-CCT interpolation and AnalogBalance comparison passed at `1e-10`.
- [ ] Compare the complete transform against independently generated Adobe DNG SDK reference output before claiming full DNG numerical parity or merging PR #81.
- [ ] Validate ForwardMatrix, CameraCalibrationSignature, ReductionMatrix and four-plane handling independently; these remain rejected or unsupported.
- [ ] Execute the five pinned Canon/Nikon/Sony native RAW fixtures and record per-file outcomes.
- [x] Keep the DNG fixture workflow separately triggered by pushes to the adapter working branch; external fixture downloads remain outside required PR CI.


## Native target-camera fixture execution — result update 2026-12-31

- [x] Execute the five pinned CC0 Canon/Nikon/Sony fixtures on Windows: workflow run `52975105406`, exact test code commit `d4de812c2629b6b4b5d2bb9175ca6f02d2db56de`, passed all five files.
- [x] Canon EOS R CR3 decoded at 6888×4546; Canon 5D Mark IV CR2 at 6880×4544; Canon EOS D60 CRW at 3152×2068; Nikon Z6III NEF (Rawler model identifier `NIKON Z6_3`) at 6064×4040; Sony a7 III ARW (`ILCE-7M3`) at 6048×4024.
- [x] Verify pinned SHA-256 for all five downloaded assets and validate single-channel CFA sensor samples, dimensions, variation and finite normalized samples.
- [x] Correct the Nikon model assertion to accept Rawler's actual normalized identifier `z63`; no decoder change was required.
- [ ] Expand native fixtures across additional camera bodies, sensor modes and compression variants before making broad brand-wide support claims.


## Exact-head Rust/GPU CI confirmation — 2026-12-31

- [x] Full Windows Rust/GPU CI passed on code/test commit `d4de812c2629b6b4b5d2bb9175ca6f02d2db56de`: push run #1829 / `52975105410` (formatting, isolated regression, workspace tests, Clippy, GPU feature check and GPU feature tests).
- [x] Documentation-only finalization commit `e6d50cbec3b7c9463e318ccbf0997db75ef84dbc` passed push CI #1834 / `52975547777` and PR CI #1835 / `52975558733`.
- [ ] Independent Adobe DNG SDK matrix reference comparison remains the outstanding numerical acceptance gate before PR #81 can be merged.


## Adobe DNG SDK source-derived scalar parity — 2026-12-31

- [x] Match Adobe DNG SDK nominal CalibrationIlluminant temperatures for supported codes (Standard A 2850 K, D65 6500 K, plus the mapped EXIF/DNG illuminant set) rather than rawcolor's chromaticity-derived CCT.
- [x] Match Adobe `NormalizeColorMatrix`: D50 PCS scale guard [0.99, 1.01] and coefficient rounding to four decimal places.
- [x] Independently reproduce these SDK source rules in the fixture reference test. Real Ricoh GR III DNG workflow `52979353656` passed on code/test commit `2996004f67418f1bad07048ecc46a1bddc13dff1`; maximum coefficient delta at 5000 K was approximately `3.85e-14`.
- [x] Full required Windows Rust/GPU CI passed on the same code/test commit: run `52979353648` (formatting, isolated regression, workspace tests, Clippy, GPU feature check and GPU feature tests).
- [x] The five pinned Canon/Nikon/Sony native RAW fixtures passed on the same code/test commit: run `52979353599`.
- [ ] Run an actual Adobe DNG SDK binary/reference pipeline against the same fixture and compare the emitted transform; source-derived scalar parity is not a substitute for end-to-end SDK output.
- [ ] Keep PR #81 unmerged until the independent SDK output check and remaining profile gates are reviewed.


## Official Adobe DNG SDK binary reference — 2026-12-31

- [x] Resolve and download the official Adobe DNG SDK 1.7.1 build 2835 archive from Adobe's versioned download endpoint; verify archive SHA-256 `4bd01a0346ab1cd41f971e644b94a94e4119311a7a7dea5568e3a258526294f3`.
- [x] Verify the pinned CC0 Ricoh GR III DNG fixture hash `05513ee72f7cac4165534c9f64995412084f414a033c80c473c79fd94154292e` in the same Windows runner.
- [x] Inspect the official SDK license and build instructions. The archive supplies a Windows `dng_validate.sln`; the documented configuration is `Validate Release` with Visual Studio 2022 + Clang tools.
- [ ] Build and execute the official `dng_validate` binary against the fixture, recording its validation and floating-point render result.
- [ ] Add a temporary SDK-backed matrix probe (outside the NewDay repository) that emits Adobe-parsed/normalized ColorMatrix values, calibration temperatures and AnalogBalance composition; compare all nine coefficients with NewDay's adapter at 5000 K.
- [ ] Complete the actual SDK binary comparison before any merge decision for PR #81. Source-derived scalar parity (`3.85e-14` maximum delta) remains a separate, already-passed check.


### Adobe SDK binary build — follow-up (2026-12-31)

- [x] Isolate the failure in the first validator build: the JXL project references inherited `Validate Release|x64`, unavailable in those projects (MSB8013); the JXL Release dependency build itself succeeded.
- [x] Update the temporary Windows CI project copy to explicitly map the validator's JXL references to `Release|x64`, leaving the official SDK archive untouched.
- [ ] Verify corrected validator build and run. Workflow `52991644341` queued at last update.
- [ ] Produce a matrix-level reference and compare all nine coefficients at 5000 K. No Adobe SDK binary parity claim yet.


### Adobe DNG SDK binary reference — harness refinement (2026-12-31)

- [x] Add an isolated temporary-source probe that emits Adobe-parsed ColorMatrix1/2, nominal calibration temperatures and AnalogBalance from the official SDK's own DNG parser.
- [x] Keep the DNG/JXL implementation path enabled and build the official JXL dependencies in Release; map validator project references to Release rather than inheriting the validator's custom configuration.
- [x] Compile the SDK-bundled zlib C sources into the temporary validator target to satisfy DNG compressed-tile support.
- [x] Disable XMP only in the temporary profile-validation build; remove XMP translation units and XMP library links because they are not needed to inspect the color profile.
- [ ] Complete the official validator build and run against the pinned Ricoh GR III DNG.
- [ ] Compare Adobe SDK's normalized matrices, temperatures and AnalogBalance-composed 5000 K result coefficient-by-coefficient with NewDay's adapter.
- Current audit run: `52993631358` on commit `a8649a1a6c234bb57e29ab546b75fbaeb99d896f`; JXL dependency build was still running at last check.


### Adobe DNG SDK binary reference — build harness update (2026-12-31)

- [x] Build the bundled Adobe XMPCore and XMPFiles static libraries in the isolated Windows runner, preserving XMP support rather than disabling it in the validator.
- [x] Retarget the temporary bundled XMP projects to the runner's VS2022-compatible v143 toolset.
- [x] Build JPEG XL dependencies in their native Release configuration.
- [ ] Finish the official `dng_validate` build and run it against the pinned Ricoh DNG.
- [ ] Compare the SDK-emitted profile matrices/temperatures/AnalogBalance with NewDay's nine coefficients at 5000 K.

Latest audit run `53000672195`: XMP static libraries passed; JPEG XL build is in progress. Previous failed attempts are harness configuration failures, not NewDay runtime regressions. Do not mark the Adobe SDK binary gate complete until the official validator and matrix-level probe both pass.


### Adobe DNG SDK binary audit — duplicate zlib link fix (2026-12-31)
- The isolated SDK audit successfully downloaded and hash-verified the official Adobe SDK and CC0 DNG fixture, built XMPCore/XMPFiles, and built the SDK's JPEG XL dependencies.
- `dng_validate` linking then failed because the workflow injected a second copy of Adobe's bundled zlib C sources while `XMPFilesStaticRelease.lib` already contained those same zlib objects (`compress`, `inflate`, `uncompress`, etc.). This was a CI harness duplicate-symbol error, not a NewDay runtime failure.
- Removed the redundant temporary zlib source injection. The official SDK target now relies on the zlib objects already packaged in XMPFilesStaticRelease.lib. No Adobe SDK code/binaries are committed or redistributed; no runtime/GPU code changed.
- The workflow reruns automatically from this workflow-only commit. Adobe binary matrix parity remains unverified until `dng_validate` builds, executes, and emits the matrix probe output.


### Adobe SDK binary probe expansion (2026-12-31)
- The first fully successful official Adobe DNG SDK audit is run `53005530959`: XMPCore, XMPFiles, JPEG XL and official `dng_validate` all built; the validator parsed the pinned CC0 Ricoh GR III DNG and emitted a 32-bit floating-point TIFF.
- The instrumented official binary reported three color channels, Standard A/D65 nominal calibration temperatures of 2850/6500 K, both full-precision 3×3 ColorMatrix values, and AnalogBalance `[1, 1, 1]`.
- The SDK probe is being strengthened to invoke Adobe's own `dng_color_spec::SetWhiteXY` at 5000 K and instrument its internal `FindXYZtoCamera` interpolation output. This avoids treating a separately reimplemented scalar formula as the final binary-parity result.
- The updated isolated workflow is `53007202920`; its SDK build is in progress. Binary interpolation parity is not yet claimed until the SDK-native 5000 K matrix is emitted and compared coefficient-by-coefficient.
- This remains temporary SDK instrumentation only; no Adobe SDK source or binary is committed or redistributed. NewDay runtime and GPU code remain unchanged.


## DNG three-plane adapter — PR #81 merged (2026-12-31)

- [x] Add the optional `dng-color` adapter using `rawcolor 0.1.1` for validated three-plane ColorMatrix1/2, dual-illuminant interpolation and AnalogBalance.
- [x] Validate five pinned CC0 native RAW fixtures: Canon EOS R CR3, Canon EOS 5D Mark IV CR2, Canon EOS D60 CRW, Nikon Z6III NEF and Sony a7 III ARW. This is exact-file decoder coverage, not universal brand support.
- [x] Match Adobe DNG SDK source normalization and reciprocal-CCT interpolation in independent scalar tests.
- [x] Build and run the official Adobe DNG SDK 1.7.1 build 2835 in isolated Windows CI; invoke Adobe's own `SetWhiteXY` / `FindXYZtoCamera` path at 5000 K.
- [x] Compare all nine SDK-emitted matrix coefficients with the NewDay independent reference; maximum absolute difference: `2.22e-16`.
- [x] Merge PR #81 by squash as `16235974221bf86e192e591177b31226ff082faa`.
- [ ] Extend DNG support to ForwardMatrix, CameraCalibrationSignature matching, ReductionMatrix, four-plane profiles and additional profile tables. Keep unsupported combinations explicitly rejected until independently validated.
- [ ] Validate camera color accuracy against target-camera reference captures and complete end-to-end RAW develop integration.

The Adobe SDK is reference-only and was used in a temporary Windows runner. No Adobe SDK source or binary is included in NewDay. This adapter is CPU-only; no GPU color kernel or fan-out capability was introduced.


## GPU DAG planning follow-up — 2026-12-31

- [x] Add a planner regression for one shared GPU intermediate consumed by two GPU branches and then joined by a CPU node.
- [x] Verify one source upload, no premature shared-intermediate readback, last-consumer lifetime, and explicit readback of both GPU branch results at the CPU boundary.
- [ ] Implement a runtime multi-branch executor with independently owned branch outputs and last-consumer retirement.
- [ ] Add executable CPU/GPU parity and cancellation/cache-retention regressions before enabling fan-out.
- [ ] Keep arbitrary multi-input GPU dispatch disabled until a concrete kernel contract and supported operation semantics exist.

The new test validates planning only; it is not evidence that multi-branch GPU execution is implemented.


## Core readiness audit — 2026-12-31

- Added [CORE_READINESS_AUDIT.md](CORE_READINESS_AUDIT.md), an evidence-based inventory of implemented subsystems, explicit limitations, comparison with Lightroom Classic / RawTherapee / RapidRAW, and acceptance gates for a first usable RAW core.
- Current verdict: early engine alpha / research-grade foundations. The repository has RAW decoding contracts, Bayer demosaic baselines, partial DNG camera characterization, ICC/raster input, CPU graph/ROI execution with a priority-aware scheduler and bounded tile cache, and GPU resource infrastructure with a strict unary execution path. There is still no demonstrated end-to-end native RAW develop → tagged raster output path.
- Priority is now end-to-end CPU RAW development and golden-stage tests, then raster output/ICC, preview tiers, validation and measurement of the existing bounded CPU graph-tile path, and target-camera image-quality tests. CPU scheduler/ROI tile execution is already implemented; do not schedule it as a new subsystem. GPU branch execution is not the next product milestone; keep existing unary execution and add GPU paths only behind CPU parity and measured benefit.
- No runtime code changed in this audit-only branch. `main` remains untouched.


## First integrated CPU DNG develop path — PR #85

- [x] Add opt-in `raw-develop` feature composing Rawler decode, typed DNG tags, the guarded three-plane DNG adapter, pre-demosaic white balance, Bayer demosaic, camera-to-working conversion and scene-linear exposure.
- [x] Support As Shot and explicit CCT/Duv white balance with linear sRGB, Rec.2020 and ProPhoto working primaries.
- [x] Add synthetic DNG develop, non-DNG rejection, exposure-headroom, MHC sensor-space WB and optional RCD-path tests.
- [ ] Add end-to-end golden-stage validation on real Canon/Nikon/Sony native RAW files; decode smoke fixtures alone are insufficient.
- [ ] Build validated proprietary-RAW camera characterization from Rawler matrix/profile metadata without assuming DNG tags exist.
- [ ] Apply active area, recommended crop, masked-area policy and EXIF orientation at explicit stages.
- [ ] Add highlight reconstruction/sensor corrections where supported, then tagged raster output and output ICC embedding.

The current vertical slice is DNG-only and stops at unclipped scene-linear working RGB. It does not complete the native Canon/Nikon/Sony RAW pipeline or the usable editor milestone.

## Native RAW color validation gate (2027-01-02)

- Added `docs/NATIVE_RAW_COLOR_VALIDATION.md` to distinguish decoder metadata agreement from validated colorimetric rendering.
- The current five-file Rawler/LibRaw comparison is metadata-only: no LibRaw demosaic, color conversion or image rendering is run. The ~4e-8 D65 matrix agreement is not evidence that the DNG ColorMatrix interpretation is correct for native camera-database entries.
- The native adapter currently reuses DNG ColorMatrix normalization and ColorMatrix-only inverse/CAT processing for Rawler camera-database matrices. This remains an explicit validation risk pending independently sourced neutral/chart RAWs and per-stage golden tests.
- Do not claim accurate or universal Canon/Nikon/Sony color rendering. Current 128x128 crop smoke fixtures prove finite pipeline wiring only.
- Next gate: document matrix field semantics and direction; source licensed neutral/chart RAWs; compare Rawler/LibRaw `cam_xyz`, `rgb_cam`, `ccm`, WB and sensor metadata; add full-resolution per-stage and patch Delta E regressions; revisit use of DNG normalization if provenance does not support it.

## Native RAW geometry implementation gate (2027-01-02)

- Metadata capture is already present for ActiveArea, RecommendedCrop, MaskedAreas and orientation, but current DNG/native develop functions do not apply these fields. This is a real gap between decode metadata and a display-ready image.
- Next implement a separate checked geometry stage after sensor-domain black/white normalization and Bayer demosaic, before display/export. Keep CFA phase and demosaic halos in original sensor coordinates.
- ActiveArea, DNG DefaultCrop, decoder crop and masked optical-black regions must remain distinct typed concepts with source provenance and explicit coordinate spaces.
- Apply all eight EXIF orientation permutations losslessly and retain an output-to-sensor coordinate mapping for ROI/cache/export metadata.
- See `docs/RAW_PIPELINE.md` for exact ordering, rectangle validation and geometry golden tests. Do not claim full-size correct render/export until these tests pass.

### DNG crop precision gate — 2027-01-02

- Identified a precision limitation in pinned Rawler 0.8.0: TIFF RATIONAL crop values are converted through `f32` and truncated to `usize` (3/2 becomes 1). NewDay now rejects fractional, malformed, zero-denominator and unresolved/out-of-bounds DNG crop values instead of presenting the resulting integer rectangle as exact. RawSpeed independently enforces integer-valued rational crop coordinates.
- Integral SHORT/LONG/RATIONAL crop pairs remain supported; 0/0 is accepted as zero for compatibility with Rawler's DNG handling. Full fractional crop support remains open until pixel-edge rounding and resampling semantics are specified and tested.


### RAW geometry API hardening — 2027-01-02

- Completed: overflow-safe `RawGeometryTransform::is_output_pixel_valid` rectangle checks and a malformed-public-transform regression.
- Still open: production graph-builder wiring, auditing preview/statistics/export consumers, GPU validity transport, real-camera pixel goldens, and independent native RAW color validation.


## Current continuation state — 2027-01-02 (PR #92 merged)

- PR #92 was squash-merged into `main` as `133f81d8c86f492504e6882db1084a87c1ae8938` after exact-head Rust/GPU CI run `53340550823` passed (formatting, DNG-only check, workspace tests, Clippy, GPU feature check and GPU feature tests) and five-camera fixture run `53340550785` passed.
- The merged CPU validity path is a safe foundation: `DevelopedRawTileSource` carries the output validity plane into CPU graph tiles and CPU cache entries; neighborhood sampling can exclude invalid pixels.
- Remaining implementation work is not a desktop-app wiring task yet: the repository tree currently contains the core and RCD crates, documentation and scripts, but no desktop application crate or graph builder. Do not claim production UI integration.
- Current work branch: `work/gpu-validity-plane-v1`, created from the merged `main`.
- Next engine task: extend GPU resident input/output and resident-cache payload semantics to transport validity independently from RGBA, then enable masked GPU inputs only after CPU/GPU behavior and cache round-trips agree. Until then, GPU masked inputs remain fail-closed.
- Keep native RAW colorimetric validation separate; no universal camera color-accuracy claim is justified without neutral/chart references.

### GPU validity-plane transport — initial code slice (2027-01-02)

- Added `GpuValidityPlane` with canonical binary R32Float encoding, bounds-safe pixel queries, and explicit backend upload/readback validation.
- This does not yet enable masked GPU graph execution. The descriptor is a separate backend allocation and is not yet paired with `GpuResidentTile` / `GpuResidentOutput`, cache entries, submission leases or graph dispatch. Keep masked GPU inputs fail-closed until that end-to-end resource lifecycle is implemented.
- Next: integrate the plane into resident tile/output ownership and allocation-budget accounting, then include it in cache payload identity and readback snapshots. Keep the existing RGBA exposure kernel unchanged until a validity-aware operation contract is added.
