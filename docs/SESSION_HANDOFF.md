## Authoritative continuation state — 2027-01-02 (RAW tile source adapter)

- Repository: `stmastering/NewDay`; branch: `work/native-raw-geometry-v1`; PR #92 remains open and unmerged.
- RAW-to-CPU source adapter code head: `c3c48885b31e987a20d17627f2916e46a5ea3078`. `main` has not been changed by this work.
- Partial `MaskedAreas` geometry is clipped in sensor coordinates and transformed to output coordinates for all eight EXIF orientations. `RawGeometryTransform` exposes masked regions, bidirectional mapping and per-pixel validity queries.
- `DevelopedRawImage::output_validity_plane()` exports a row-major validity plane matching the developed image dimensions.
- `DevelopedRawTileSource` implements `TileSource` for developed RAW images. It validates full-resolution ROI bounds, checks cancellation between rows, emits scene-linear RGB and copies the corresponding validity bytes into each tile. A regression covers a partial masked area crossing a requested ROI.
- CPU `TileRgba32f` stores validity separately from alpha; ROI crops and CPU cache serialization preserve it. CPU graph outputs inherit invalidity from inputs. Neighborhood filters must use validity-aware sampling; the 3×3 mean test excludes a deliberately extreme masked sample.
- GPU remains fail-closed for masked inputs because the current GPU buffer/cache ABI carries RGBA only. Do not claim GPU mask support.
- Latest exact-head workflow for `c3c48885`: formatting and isolated cancellation regression passed; DNG-only check and Canon/Nikon/Sony fixture validation were still running at the last check. Full workspace tests, Clippy and GPU checks were not yet confirmed.
- Remaining: verify exact-head CI; wire the adapter into production graph construction; ensure source/cache fingerprints change with RAW pixels, geometry and mask; audit statistics, preview and export; add end-to-end contamination tests; design GPU validity transport.
- Five camera fixtures validate metadata geometry and endpoint mappings, not full-resolution pixel goldens. All five report Normal orientation; other orientations are synthetic-test covered.
- Independent neutral/chart colorimetric validation remains open. Fractional/sub-pixel DNG crop remains rejected until pixel-edge/resampling semantics and independent references are established.
- Keep PR #92 open; do not merge until downstream consumers, GPU mask semantics, stronger real-camera geometry goldens and separate color validation are addressed.

---



## Authoritative continuation state — 2027-01-02 (partial-mask geometry update)

- Repository: `stmastering/NewDay`; branch: `work/native-raw-geometry-v1`.
- PR #92 remains open and unmerged. Latest head: `f1f451eda45d1fd4c4242400bb23dc1d5c5b4b67`; `main` remains `6738ab48b90402f830b4e2d8845f217f3d979aec`.
- Partial `MaskedAreas` handling is now represented explicitly: sensor-space intersections are clipped to the selected visible region, transformed to output-space `RawGeometryTransform.masked_regions`, and queryable via `is_output_pixel_valid`. Bidirectional sensor/output mapping is available.
- Tests cover partial overlap and exact masked-pixel membership across all eight EXIF orientations. Masked RGB values are preserved; they are not inpainted or overwritten.
- Important remaining integration gate: downstream statistics, neighborhood filters, preview and export must honor the validity mask. The geometry API exposes validity metadata; end-to-end consumer enforcement is not yet complete.
- Code commit: `db1e51498da170660aea38000e48ff0c74399599`. Rust/GPU CI for latest docs-inclusive head `f1f451e` is running as push run `53327550410`; the PR run for an earlier docs head was superseded/cancelled. Five-camera fixture workflow for code head `db1e514` is running as `53327513366`.
- Previous exact-head CI remains green for the previous implementation head `2f6c9fa15095da59edc6014ba65ea24362615b6f` (Rust/GPU `53326002490`, push `53326000598`); it does not validate the new mask implementation.
- Independent native RAW neutral/chart colorimetric validation and real-camera pixel-level geometry goldens remain open. Keep PR #92 open until correctness gates are addressed.

---

## Authoritative continuation state — 2027-01-02

- Repository: `stmastering/NewDay`.
- Current branch: `work/native-raw-geometry-v1`.
- PR #92: open and unmerged. Latest head: `2f6c9fa15095da59edc6014ba65ea24362615b6f`.
- `main` remains unchanged at `6738ab48b90402f830b4e2d8845f217f3d979aec`.
- Exact current-head Rust/GPU CI passed: run `53326002490` (formatting, cancellation regression, DNG-only check, workspace tests, Clippy, GPU check and GPU tests). Exact-head push run `53326000598` also passed.
- Five-camera Canon/Nikon/Sony fixture workflow passed on source/test head `ba70546e40b55b23b46bfd3895fa3d6bf3d79e98`; subsequent commits through current head are documentation-only.
- Geometry is post-demosaic and applies ActiveArea, validated crop and all eight EXIF orientations. Output-to-sensor mapping is retained. Synthetic asymmetric tests verify every pixel across all orientations with non-zero crop origins. Five real-camera fixtures validate metadata geometry and endpoint mappings, not full-resolution pixel output.
- Rawler 0.8.0 DNG crop rational behavior is guarded: integral pairs accepted; fractional, malformed, incomplete, zero-denominator and unresolved crop metadata fail closed. Fractional/sub-pixel crop is not implemented.
- Masked-area overlap remains fail-closed; partial-mask output is not implemented.
- Independent native RAW colorimetric validation remains open. Do not claim accurate/universal Canon/Nikon/Sony color until matrix semantics and neutral/chart per-stage goldens are established.
- Next technical work: design and test a safe explicit partial-mask representation and expand real-camera pixel-level geometry goldens without clearing metadata or fabricating expected pixels. Keep PR #92 open until remaining correctness gates are addressed.

---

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
- The regression was added after the successful Rust/GPU and five-camera workflows; CI for the new test commit is pending.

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

## Current authoritative status — 2027-01-02

- PR #91 merged into `main`: `2ee10c05b99bee95e254072b13c1c7a5225b80af`; PR #90 closed as superseded.
- Current geometry branch: `work/native-raw-geometry-v1`; PR #92 remains open at `ba70546e40b55b23b46bfd3895fa3d6bf3d79e98`. Exact-head Rust/GPU CI `53322695487` and five-camera fixture workflow `53322688946` passed. The added pixel regression verifies non-zero crop origins across all eight EXIF orientations. DNG DefaultCropOrigin/Size are preserved as typed tags; Rawler supplies the absolute crop rectangle after interpreting the origin relative to ActiveArea.
- Exact-head Rust/GPU CI `53305363495` passed: formatting, cancellation regression, DNG-only feature check, workspace tests, Clippy, GPU check and GPU tests.
- Exact-head Windows five-camera fixture CI `53305363513` passed and uploaded `target-camera-fixture-manifest`.
- Geometry applies ActiveArea, checked Rawler RecommendedCrop and all eight EXIF orientations after demosaic. `DevelopedRawImage.geometry` maps output coordinates back to sensor coordinates. Mask overlap and ambiguous geometry fail closed.
- Remaining: explicit partial-mask output, wider real-camera geometry goldens and independent neutral/chart color validation. Fractional/sub-pixel crop support remains deferred until its pixel-edge/resampling semantics are specified.

## DNG isolation guard and post-sync exact-head CI (2027-01-02)

- The native camera profile builder rejects DNGVersion tag 50706. Files carrying embedded DNG profile data must use `develop_dng_*`; they are not silently re-profiled from the decoder camera database.
- Rust core/GPU CI run `53246027758` passed on branch head `516e90b0109a6c4ed92d6d68958aa00488416704`, including the explicit `cargo check -p newday-core --features raw-develop` check without `native-raw-develop`, workspace tests, Clippy and GPU checks/tests.
- Windows native RAW fixture workflow run `53245787603` passed on code head `77877cd3fbb69dc26407a77dce0e4d44aba27572`; this code was included unchanged in the later branch head `516e90b0109a6c4ed92d6d68958aa00488416704`.
# NewDay — session handoff

Updated: 2027-01-02
Repository: https://github.com/stmastering/NewDay
Default branch: `main`
Latest code merge: PR #91, `2ee10c05b99bee95e254072b13c1c7a5225b80af` (guarded native RAW A/D65 profile/develop v1).
Current work: checked post-demosaic RAW geometry on `work/native-raw-geometry-v1` at `b27e4ea26127d974139759c761d93368c4362182`; crop-tag preservation is implemented and exact-head CI is running.

## Current verified state — 2026-12-31

- PR #84 merged: `54e5b1775a379612264d825bb327184b72013100`.
- PR #85 merged by squash: `6df86723441b259c715d086bf4d49554cb925150`.
- PR #85 exact-head Windows Rust/GPU CI run `53020355660` succeeded on `bddf95f4bcb86df8af5793e280814f5f457b306d`; its only job completed successfully, including GPU feature tests.
- `main` currently points to the PR #87 merge commit `75d2feefbbb3c7e213073ca0447b12f3d22879e0`. Post-merge Windows Rust/GPU workflow run `53047774723` passed on merge commit `75d2feefbbb3c7e213073ca0447b12f3d22879e0`; formatting, isolated cancellation regression, workspace tests, Clippy, GPU feature check and GPU feature tests all succeeded. The subsequent main docs commit `9005f48095c8940c6323ead36016b5b617676059` also passed Rust core CI run `53048094051`.
- The opt-in `raw-develop` feature currently handles three-plane Bayer DNG inputs only. It stops at unclipped scene-linear working RGB.
- Native Canon/Nikon/Sony RAW decode fixtures are smoke/contract coverage only. They are not validated full camera-characterized image output or universal model/format support.
- Do not use DNG-only profile logic as a generic proprietary RAW path. Build a separate validated native camera-characterization adapter using actual decoder metadata and fail closed when matrix semantics or illuminant provenance are insufficient.
- Existing code already includes Rawler metadata/matrix extraction, typed DNG metadata, guarded DNG ColorMatrix adapter, pre-demosaic WB, Bayer demosaic, CPU graph tile execution and the narrow unary GPU executor. Extend these; do not duplicate them.

## Immediate next engineering increment

1. Build independent fractional-rational crop fixtures and verify Rawler's rounding, origin-relative-to-ActiveArea handling, bounds behavior and precedence against decoder-provided crops.
2. Validate ActiveArea/RecommendedCrop coordinate semantics across more Canon, Nikon and Sony bodies and RAW modes, not only the current five pinned fixtures.
3. Add a consumer-facing mask representation or a safe policy for partial masked-area overlaps; preserve sensor-coordinate provenance.
4. Add asymmetric real-camera geometry fixtures for all eight orientations and non-zero crop origins, plus ROI-to-sensor mapping tests.
5. Continue independent neutral/chart RAW reference acquisition and per-stage full-resolution color tests. Do not infer colorimetric accuracy from finite smoke output.
6. After geometry coverage expands, implement tagged TIFF/PNG/JPEG output and ICC embedding.

## Native RAW profile/develop v1 — merged by PR #91 (historical branch validation)

- Feature branch: `work/native-camera-profile-v1`.
- Code head: `516e90b0109a6c4ed92d6d68958aa00488416704`.
- Merged into `main` by PR #91 as `2ee10c05b99bee95e254072b13c1c7a5225b80af`; the branch SHA below is the pre-merge implementation head.
- Rust/GPU exact-head workflow `53246027758` passed: format, isolated cancellation regression, full workspace tests, Clippy, GPU check and GPU tests.
- Windows five-camera fixture workflow `53245787603` passed; artifact `Windows fixture artifact from run `53245787603`` shows native scene-linear smoke output for Canon EOS R CR3, EOS 5D Mark IV CR2, EOS D60 CRW, Nikon Z6III NEF and Sony a7 III ARW.
- Feature `native-raw-develop` is opt-in and separate from the DNG `raw-develop` path. It reads Rawler's explicitly keyed camera-database A/D65 matrix pair, checks per-matrix provenance and RGB Bayer geometry, then builds a dual-illuminant profile using existing DNG matrix normalization and `rawcolor` color transforms.
- Native functions: `develop_native_raw_frame` and `develop_native_raw_path`. As Shot WB requires the validated first three RGB gains; manual Kelvin/Duv is independent of As Shot gains. WB is applied before demosaic and output stops at unclipped scene-linear working RGB.
- The fixture job decodes the complete RAW file and smoke-develops a row-preserving 128×128 top-left sensor crop. Do not represent this as full-resolution or colorimetric validation. No neutral/chart golden images exist yet.
- The D65 matrix values match LibRaw 0.22.3 `cam_xyz` to ~`4e-8` maximum absolute delta for these five exact samples; D60 normalized green gain retains a ~`0.001319` G1/G2 discrepancy.
- LibRaw is used only in the diagnostic CI workflow, not linked to NewDay or added to runtime dependencies.

## Immediate next engineering increment

1. Build independent fractional-rational crop fixtures and verify Rawler's rounding, origin-relative-to-ActiveArea handling, bounds behavior and precedence against decoder-provided crops.
2. Validate ActiveArea/RecommendedCrop coordinate semantics across more Canon, Nikon and Sony bodies and RAW modes, not only the current five pinned fixtures.
3. Add a consumer-facing mask representation or a safe policy for partial masked-area overlaps; preserve sensor-coordinate provenance.
4. Add asymmetric real-camera geometry fixtures for all eight orientations and non-zero crop origins, plus ROI-to-sensor mapping tests.
5. Continue independent neutral/chart RAW reference acquisition and per-stage full-resolution color tests. Do not infer colorimetric accuracy from finite smoke output.
6. After geometry coverage expands, implement tagged TIFF/PNG/JPEG output and ICC embedding.
## Merge and release discipline

- Never edit `main` directly. Work in a task-specific branch and PR.
- Before every merge, refresh PR head, base SHA, mergeability, reviews and all applicable checks; use expected-head SHA on merge.
- Keep source fixtures externally pinned where licensing permits; do not commit proprietary camera samples or Adobe SDK assets.
- Verify per-file licenses and redistribution conditions for every reused library, algorithm or model. The non-commercial research purpose does not waive upstream license conditions.
- Communicate in Russian. Do real implementation and validation rather than progress narration; do not claim unrun tests, post-merge CI or unsupported camera coverage.



## Native RAW metadata audit — verified merged state

- PR #87: https://github.com/stmastering/NewDay/pull/87 — merged by squash.
- Merge commit: `75d2feefbbb3c7e213073ca0447b12f3d22879e0`. Final PR head before merge: `a0026137c7f25eeea05fb7605f1d1eabf69cadd2`.
- Exact-head push Rust/GPU run `53046990006` and PR Rust/GPU run `53046996752` passed: formatting, isolated cached cancellation regression, full workspace tests, Clippy, GPU feature check and GPU feature tests.
- Exact-head five-camera fixture run `53046990007` passed and uploaded artifact `18362009740` (`RAW-CAMERA-METADATA-AUDIT.txt`, `SHA256SUMS.csv`).
- Canon EOS R CR3, Canon EOS 5D Mark IV CR2, Canon EOS D60 CRW, Nikon Z6III NEF and Sony a7 III ARW all decode to a single-plane 2×2 RGGB mosaic.
- For all five, Rawler provides finite positive RGB WB multipliers in RGBE layout. The E slot is `NaN` because no fourth color plane is present; NewDay correctly preserves RGB gains and marks WB applicable only for matching one-plane `[R,G,B]` RGB Bayer mapping. The final report records `WB_STATUS=present` and `WB_NEW_DAY_WB_RGB_APPLICABLE=true` for all five.
- DNG `AsShotNeutral` is still preferred when present; Rawler decoder WB is fallback. White balance is applied before demosaic.
- All five have zero-filled `xyz_to_camera`. Their nonzero 3×3 per-illuminant `color_matrix` entries are loaded from Rawler camera database; source/direction/normalization and camera/mode semantics are not yet sufficiently validated to construct native profiles.
- Decode and WB metadata correctness is validated; native proprietary camera color rendering, chart/golden image quality, full sensor precision and universal camera coverage are not yet claimed.

## Immediate next engineering increment

1. Trace the pinned Rawler 0.8.0 matrix source and per-format metadata path for CR3, CR2/CRW, NEF and ARW, distinguishing file-embedded data from camera-database data.
2. Compare the same five external fixtures with a second backend such as LibRaw in a diagnostic-only harness; record versions, licenses, warnings, hashes, RGB WB, sensor geometry and matrix source/domain.
3. Do not construct native camera-to-working transforms from Rawler ColorMatrix entries until matrix direction, interpolation, normalization, channel order, illuminant mapping and camera/mode identity are validated.
4. Add chart/neutral references and per-stage golden tests before claiming image quality or full native camera development.
5. Continue from `main` at `75d2feefbbb3c7e213073ca0447b12f3d22879e0`; keep the next bounded increment in a new branch and PR.
## Rawler 0.8.0 matrix provenance audit — current findings (2027-01-02)

Pinned source: `dnglab/dnglab` commit `ae01bcb2d0f8a74f9dfbb9f7b5c7e315c8e668b7`, Rawler 0.8.0.

- Rawler `Camera::update_from_toml` loads camera `color_matrix` arrays from its bundled TOML camera database into a `HashMap<Illuminant, FlatColorMatrix>`. The five target TOMLs contain A and D65 entries. The metadata audit's matrices are database values, not embedded per-file DNG profile tags.
- Those TOMLs do not identify original source/basis/reference/normalization provenance. We cannot yet assert they are DNG-compatible ColorMatrix data or directly use them as a native camera characterization.
- `RawImage::develop_params()` selects `.color_matrix.values().next()` and hardcodes illuminant D65 while commenting `TODO: need CAT`; never reuse this path in NewDay. Preserve the illuminant key and explicitly validate matrix direction and adaptation.
- `xyz_to_cam` has source documentation as XYZ→camera RGBE but is all zeros for the five fixtures; do not invert or use it as a fallback.
- The native path remains decoder/metadata plus validated RGB Bayer WB extraction. It is not yet a full proprietary camera develop path.

**Next bounded increment:** build a diagnostic-only LibRaw 0.22.3 comparator for the same SHA-pinned fixtures. Compare decoder model/mode, CFA, WB, camera matrices, black/white levels, active/crop areas and orientation; record any decode failures and differences. Do not make LibRaw a NewDay runtime dependency yet. Do not implement native camera-to-working transforms until matrix provenance and neutral/chart goldens establish a sound contract.
## Product direction

NewDay is a professional, local-first Windows photo editor. Preserve the user's 24-section product plan and its priorities while maintaining a stable, testable image-engine core. Product priorities remain image I/O, RAW and color correctness; reliable render engine; RAW develop; Windows desktop application; professional editing/retouching tools; neural features; batch/export; and measured optimization/release packaging.

GPU is an implementation tool, not a goal in itself. Image quality, color accuracy, reliability and predictable rendering take priority over the number of GPU modules. Keep Nikon D850 NEF and other real-camera fixtures as general correctness coverage; do not special-case one camera at the expense of the engine.

Work in bounded, verified steps:
1. Core correctness and stable contracts.
2. Strict GPU graph execution and persistent GPU-resident intermediates.
3. CPU/GPU numerical parity and explicit fallback.
4. VRAM lifetime/budget, cancellation and device-loss recovery.
5. Measured end-to-end performance.
6. RAW/DCP, camera profiles and color-management completion.
7. Non-destructive document/history and Windows desktop UX.

## Working rules

- Communicate in Russian; keep APIs and code identifiers in English.
- Deliver small, verified engineering increments; avoid speculative large changes.
- Search for mature upstream solutions before implementing infrastructure. Audit exact module/file licenses and dependency compatibility before reuse.
- Never claim an implementation, test, benchmark or CI result that has not happened.
- Merge only after the complete applicable CI passes and the final diff, reviews and branch state have been checked. The user authorized merging correctly validated PRs on 2026-12-28.
- Refresh the live PR head SHA, run statuses, reviews and branch state before every merge.

## Current implementation

- Rust workspace with `newday-core` and isolated optional GPL-3.0-only `newday-rcd`.
- RAW metadata/decoder contracts, optional Rawler adapter, bilinear and MHC Bayer demosaic, isolated RCD adapter.
- Explicit linear/encoded sRGB handling, optional Little CMS ICC adapter and raster decoding.
- Deterministic processing DAG, invalidation/cache identity, ROI propagation and halo-aware tile planning.
- Bounded CPU tile cache, priority-aware CPU scheduler with cancellation and CPU graph-tile execution.
- Optional wgpu 31.0.1 backend; backend-neutral buffer contracts and low-level RGBA32F resident buffers.
- CPU-side `GpuGraphPlan`, typed GPU operation registry and parameter fingerprint preflight.
- Explicit `GpuDeviceOwner` retirement queue with tickets, non-blocking wgpu completion watermarks, retryable poll errors, terminal native-release failure handling and synchronous final-owner fallback. The application must poll the owner from its device/event loop; there is no hidden worker.
- Strict `GpuLinearChainExecutor` for one source and unary, zero-halo RGBA32F operations; one source upload, resident out-of-place passes and terminal-only readback.
- Cooperative `execute_cancellable` support using the scheduler's `CancellationToken`; cancellation checks surround GPU work, but cannot interrupt a native command already submitted.

## Critical GPU boundary

The general `GraphTileExecutor` remains CPU-backed. `GpuGraphPlan` is a CPU-side schedule compiler; it does not itself submit GPU work. `GpuLinearChainExecutor` is intentionally narrower than a graph renderer: one source, unary operations, zero halos, supported RGBA32F kernels and validated per-node parameters. Do not market the general graph renderer as GPU accelerated.

## PR #7 — merged

- https://github.com/stmastering/NewDay/pull/7
- Merge commit: `96f2d654f3f0ffb48b344b43abd34e099ff12583`.
- Hardened ROI tile execution, checked cropping, caller-owned cancellation and halo correctness.
- Windows CI run #338 passed its complete validation job.

## PR #8 — merged

- https://github.com/stmastering/NewDay/pull/8
- Final head: `3fea4d5ac0a96045f122478074fffecb6b0defd3`.
- Merge commit: `2cfbc8a208e0eecbcfd727101ec6bfcf3f8ef0dc`.
- Added graph GPU planning, operation registry/parameter fingerprint validation, resident RGBA32F outputs and out-of-place low-level dispatch. This did not implement a general graph executor.
- Fixed five RCD CFA-parity expressions: apply the CFA parity mask before adding the 2/4-pixel interior offset.
- Final PR run #509 and push run #508 passed formatting, workspace tests, Clippy, GPU feature check and GPU feature tests.

## PR #9 — merged

- https://github.com/stmastering/NewDay/pull/9
- Final head: `9e238fcdedb107e6941e4d6a047fe2e05e3cb75f`.
- Merge commit: `e464762a2e95ed9c131dcae6a85e41ee4e54765b`.
- Implemented strict preflight and execution of supported unary RGBA32F chains; unsupported graph shapes are rejected before GPU work.
- One source upload, distinct resident output per operation, no intermediate readback and one terminal readback.
- Windows PR run #52308423927 and push run #52308416469 passed formatting, workspace tests, Clippy, GPU feature check and GPU feature tests on the final head.
- Scope exclusions remain: general DAG/fan-out runtime, mixed CPU/GPU passes, cache pins, last-consumer release across DAG branches, global VRAM budget/eviction and device-loss recovery.

## PR #10 — merged

- https://github.com/stmastering/NewDay/pull/10
- Final head: `d22fc29da074b90e51456151d2253c138b6bfd7d`.
- Merge commit: `b07956ea723663e3a81333d9899f27408344c908`.
- Added thread-safe `GpuResidency` state with counted read leases, independent cache pins and per-submission use tracking.
- Added shared `GpuResidentAllocation` ownership for `GpuResidentTile` / `GpuResidentOutput`; all owners share one native-buffer retirement lifecycle.
- Dispatch records accepted submissions against both input and output allocations. Readback seals allocation before waiting; final-owner cleanup synchronizes every outstanding sequence and releases native IDs at most once.
- Explicit release rejects shared ownership; retryable synchronization errors retain the native buffer; ambiguous native release failures are never retried.
- Windows PR run #653 (ID `52331380781`) and push run #652 (ID `52331371627`) passed formatting, workspace tests, Clippy, GPU feature check and GPU feature tests on the final head.
- Scope remains deliberately narrow: fan-out/multi-branch execution is not enabled. There is no device-owned asynchronous retirement queue, actual device-generation token, global VRAM budget/eviction or device-loss recovery yet.

## PR #11 — merged

- https://github.com/stmastering/NewDay/pull/11
- Final head: `5060f19e0730fe032369a895575d1a39836c8c64`.
- Merge commit: `8cd1f6cf64bf891e7b3e849232b25d18b467b055`.
- Removed infallible `Clone` from `GpuResidentAllocation`; internal handle duplication is now a fallible lifecycle-gated operation.
- Explicit release takes the same lifecycle lock as handle duplication, checks shared-owner count and transitions to `Releasing` before dropping the lock, preventing a concurrent handle from appearing after the final-owner check.
- Added a concurrent clone-vs-release regression test. Windows PR run #668 (ID `52333894041`) and push run #667 (ID `52333884118`) passed formatting, workspace tests, Clippy, GPU feature check and GPU feature tests.
- Scope remains unchanged: strict linear-chain execution only; no GPU fan-out.

## PR #13 — merged

- https://github.com/stmastering/NewDay/pull/13
- Added a quarantine ledger for accepted GPU submissions that could not be registered on every referenced allocation.
- Retirement now waits for both normally tracked and quarantined sequences; duplicate sequence registration is rejected.
- Windows push CI #721 and PR CI #722 passed formatting, workspace tests, Clippy, GPU feature check and GPU feature tests on final head `47e25cff53bef56359e056fc50c81d155f9eba1c`.
- Merge commit: `bd57c48bc1247172b9777fd24b2a7ad4702306df`.

## Next engineering increment

PR #20 already added process-unique owner-generation identity and active-operation invalidation; PR #22 added cooperative cancellation for the strict unary GPU chain. Next, close the remaining safety gates: cancellation-safe alias/output retention, multi-branch CPU/GPU parity and a safe last-consumer model. Only then enable GPU-resident intermediate caching and fan-out. Follow with bounded VRAM budgeting/eviction and native device-loss detection/recreation with deterministic CPU fallback. After the GPU safety gates, resume image-quality work (DCP/ICC, transform caching, high-quality demosaic), then non-destructive document/history, preview/export and the native Windows UI. Keep the CPU reference path authoritative and benchmark CPU/GPU parity. Do not add dependencies without file-level license, MSRV, wgpu compatibility and maintenance audits.

## Documentation map

- `docs/ARCHITECTURE.md`: module boundaries and upstream reuse strategy.
- `docs/GPU_ENGINE.md` and `docs/GPU_GRAPH_DESIGN.md`: GPU model and validation gates.
- `docs/RAW_PIPELINE.md`: RAW stages and limitations.
- `docs/COLOR_MANAGEMENT.md`: color pipeline decisions.
- `docs/ROADMAP.md`: milestone checklist.
- `docs/CHANGELOG.md`: logical delivery history.
- `docs/THIRD_PARTY.md`: dependency and license provenance.

Always refresh live branch, PR and CI state before merging.


## PR #12 — merged

- https://github.com/stmastering/NewDay/pull/12
- Final head: `1935672f499a29c23547381d0118eaca9903b184`.
- Merge commit: `48c2ce9a6671c3b50de238d2d644b2a4d2623644`.
- `dispatch_resident_kernel` acquires read leases for both input and output before the GPU queue accepts an out-of-place operation, then records the accepted submission against both allocations before releasing either lease. This prevents allocation retirement from racing the dispatch-to-accounting window.
- Added regression tests that retirement rejects a new read lease and a GPU dispatch before queue submission.
- Windows push run #688 and PR run #689 passed formatting, workspace tests, Clippy, GPU feature check and GPU feature tests on the exact final head.
- Scope remains strict unary, zero-halo RGBA32F linear-chain execution. There is still no general accepted-submission recovery receipt, device-owned asynchronous retirement queue, real device-generation invalidation, GPU fan-out, global VRAM budget or device-loss fallback.

## Recent continuation — color pipeline adapter port

- Started from current `main` at `2ac37d0c6127170566bec3c08a3cf3cd49484bf6` on isolated branch `work/color-pipeline-port-v1`.
- Ported only the compact `color_pipeline.rs` adapter from the stale `work/color-pipeline-integration` branch; did not merge or rebase that branch (it had diverged substantially from main).
- Exposed it behind the existing `icc-lcms2` feature in `lib.rs`.
- Updated `docs/COLOR_MANAGEMENT.md` and `docs/THIRD_PARTY.md` to describe its exact scope.
- The adapter covers explicit sRGB transfer conversion and wrapper calls to the existing Little CMS RGB-float transform. It does NOT implement DCP camera characterization, DNG dual-illuminant interpolation, tone mapping, display-output profile handling, or end-to-end RAW development.
- New branch/PR validation is still required; no test or CI success is claimed yet. Run existing Windows CI before merging. Do not copy stale Cargo manifests or graph/GPU sources from the divergent legacy branches.

## Current PR #16 status (as observed in this session)

- PR: https://github.com/stmastering/NewDay/pull/16
- Head: `007e3b5fcfb52806f9a4d7564a41e8eaef9df2dc`.
- Windows run #831 / workflow ID `52379176031`: formatting passed; workspace tests were still in progress at the last observation; Clippy and GPU feature gates had not started. Do not merge until the exact head has a complete successful run.
- Device-generation identity is present, but stale-handle submission rejection and active device-loss recovery are not implemented. Fan-out remains disabled.

## PR #17 follow-up

- Ported the minimal `color_pipeline.rs` helper to current-main-based branch `work/color-pipeline-port-v1`; exposed under `icc-lcms2` and documented scope/provenance.
- PR #17: https://github.com/stmastering/NewDay/pull/17, head `db86c681daf99a7245bd6e0fd3fc4840e2de7064`.
- CI run #838 / ID `52379783997` passed formatting and was still running workspace tests at the last observation; Clippy and GPU gates had not started. Do not merge until the complete CI passes on exact head.
- The port contains no new dependency and no DCP camera-characterization implementation.


## Verified continuation snapshot — 2026-12-28 (supersedes stale PR status above)

- Current `main` after PR #17: `5c1d24d0890518d49d33910d8d9e3a8e31995775`.
- PR #17 is merged: https://github.com/stmastering/NewDay/pull/17. Merge commit is `5c1d24d0890518d49d33910d8d9e3a8e31995775`. The merged scope is explicit sRGB transfer helpers and a thin Little CMS RGB-float adapter behind `icc-lcms2`; it does not implement DCP or end-to-end RAW color management.
- PR #16 remains open: https://github.com/stmastering/NewDay/pull/16.
- PR #16 current observed head: `8c36d8d6ccf97f6d64f8177e302bd7601a03704c`. A test helper was moved into the correct test-module scope to fix the compile/test issue observed on the previous head.
- Latest observed Windows CI run #52382342927: formatting passed; workspace tests were in progress. Clippy, GPU feature check and GPU feature tests had not yet completed. This is not a passing CI result.
- PR #16 is one commit behind/diverged from current `main` and needs a careful synchronization/audit before merge. Do not merge while CI is incomplete.
- GPU fan-out remains disabled. No claim of full device-loss recovery or general GPU-accelerated graph execution is permitted.
- Immediate next steps: finish PR #16 CI; inspect/fix any further failures; synchronize its branch with current `main` without losing scoped changes; verify complete CI on final head; only then consider merge.


## PR #16 — GPU owner-generation identity (verified 2026-12-29)

- PR #16: https://github.com/stmastering/NewDay/pull/16; branch `work/gpu-device-generation-v1`.
- Verified head: `a6db7b100c45e343c7f71174afc8d7d37a7563ea`.
- Windows CI run #858 / ID `52385988405` passed the complete job on this exact head: formatting, 145 workspace tests, Clippy, GPU feature check and GPU feature tests.
- Added process-unique `GpuDeviceGeneration`; allocations are stamped when created through `GpuDeviceOwner`; retirement rejects allocations from another owner generation even when its backend `Arc` is reused. Resident dispatch validates generation equality.
- This is generation identity and cross-generation rejection, not active device-loss recovery. It does not by itself invalidate every stale handle for every possible operation. Fan-out remains disabled.
- Current `main` is `9c631509e5162cd59c99922d401ac26cf898b148`; PR #16 base is `2ac37d0c6127170566bec3c08a3cf3cd49484bf6`. The only commits after the PR base on `main` are PR #17 and docs PR #18. Sync branch and rerun full CI before merge.


## PR #16 — GPU owner-generation identity (verified 2026-12-29)

- PR: https://github.com/stmastering/NewDay/pull/16; branch `work/gpu-device-generation-v1`; tested head `a6db7b100c45e343c7f71174afc8d7d37a7563ea`.
- Windows CI run #858 (`52385988405`) passed formatting, workspace tests, Clippy, GPU feature check and GPU feature tests on that exact head.
- The PR adds process-unique owner-generation identity, stamps resident allocations, and rejects cross-generation retirement/dispatch even when a backend `Arc` is reused.
- This is not full stale-handle invalidation or active device-loss recovery. GPU fan-out remains disabled.
- PR #16 was subsequently superseded by PR #20 and closed without merging. Do not reopen or merge its stale divergent branch.


## Verified continuation snapshot — 2026-12-29 (PR #20 merged)

- Current `main` merge commit: `7c9591eea1cc6eb269a895389cea0fb4f6114abf`.
- PR #20: https://github.com/stmastering/NewDay/pull/20; merged from clean branch `work/gpu-generation-v2-clean`.
- Final PR head: `02594fcc520218641b5176abdcfab684b5fd3254`; PR CI #907 passed formatting, workspace tests, Clippy, GPU feature check and GPU feature tests on that exact head.
- PR #16 was superseded and closed without merging. Do not reopen or merge its stale divergent branch.
- PR #20 stamps resident allocations with the exact owner generation and shared activity gate; retirement rejects cross-generation resources even when a backend `Arc` is reused. Upload, dispatch, output allocation and readback are gated. Invalidation waits for admitted operations and blocks new work. Dropping the owner invalidates surviving handles; retirement remains possible to drain resources.
- Post-merge Windows CI #908 passed on exact main SHA `7c9591eea1cc6eb269a895389cea0fb4f6114abf`.
- Native device-loss detection/recreation, deterministic CPU fallback, cancellation-safe alias/output-retention, multi-branch parity, VRAM budget/eviction and fan-out remain unimplemented. Fan-out must stay disabled.
- Next engineering priority: complete cancellation-safe alias/output-retention and multi-branch CPU/GPU parity design/tests; then implement a bounded GPU resident cache and VRAM eviction. Do not claim general graph GPU acceleration: `GraphTileExecutor` remains CPU-backed and `GpuLinearChainExecutor` remains a narrow unary zero-halo path.


## PR #22 — cooperative GPU-chain cancellation (merged 2026-12-29)

- PR: https://github.com/stmastering/NewDay/pull/22; final head `ab450596dcee8d896670c874ce7a00ad0ae355a0`; merge commit `bb2592371275313ee8f99d57646534f0e7eeaf7d`.
- Added `GpuLinearChainExecutor::execute_cancellable` with the scheduler's `CancellationToken`; existing `execute` remains a compatibility wrapper.
- Checks cancellation before GPU work, around each allocation/dispatch, after accepted dispatches and before readback. Already-submitted native commands are not interrupted; resident resource ownership remains alive through the existing RAII/synchronization path.
- Windows CI #924 and #925 passed all checks on the exact PR head: formatting, workspace tests, Clippy, GPU feature check and GPU feature tests.
- This does not enable fan-out or change the CPU-backed `GraphTileExecutor`.


## Verified continuation snapshot — 2026-12-29 (PR #25 / #27 merged)

- PR #25, https://github.com/stmastering/NewDay/pull/25, merged as `348121fa2bbcf9e332bbbbe706c2f7913ebd6e3f`. It adds planner coverage for a disabled alias retaining a shared GPU resource through its final physical consumer and the CPU-boundary readback.
- PR #27, https://github.com/stmastering/NewDay/pull/27, merged as `6659f0df8a0a921f99c7fc8f21546c6526072c9d`. It adds a runtime guardrail: aliased fan-out is rejected before any GPU upload/allocation/dispatch/readback.
- Both exact PR heads passed the complete Windows CI job: formatting, workspace tests, Clippy, GPU feature check and GPU feature tests.
- GPU fan-out remains disabled. The general graph executor remains CPU-backed; the narrow GPU executor is still unary and zero-halo.
- Next priority: define and test a bounded resident GPU cache / VRAM budget with checked accounting, cache pins, in-flight submission protection, deterministic eviction and cancellation-safe retirement. Do not evict pinned, leased, or incomplete resources. Follow with device-loss recovery and deterministic CPU fallback. Only then proceed to executable multi-branch parity and fan-out.


## Current continuation snapshot — 2026-12-29 (PR #33 open; GPU allocation-budget integration)

Working branch: `work/gpu-budget-resource-integration-v1`.
PR: https://github.com/stmastering/NewDay/pull/33
Latest code head before this documentation update: `80b6293f09b8d3ee0e1d0377fcc90c8966e82ffb`.
Base: `main`. Do not merge until the exact final PR head passes the full Windows CI matrix and the failure/retirement paths are reviewed.

### What has been done

- PR #29 introduced checked GPU memory-budget reservations and accounting primitives. It was intentionally not merged as a complete solution because the accounting was not yet attached to real resource lifetimes.
- PR #32 added a generation-scoped allocation-budget contract. Its initial test-value mismatch was corrected in commit `a9ed7f0a1eeea14f54ce73101932594979f57b8a`; Windows CI run #985 passed on that PR head.
- PR #33 carries the integration work on an isolated branch:
  - `GpuDeviceOwner` owns a shared allocation budget for its device generation and exposes an explicit budget-configured construction path.
  - The default owner budget is non-restrictive (`u64::MAX`): this enables accounting without inventing a universal VRAM cap. Callers may provide a finite budget explicitly.
  - Graph tile uploads reserve capacity before backend upload, then reconcile the reservation against the returned physical buffer descriptor.
  - Resident output allocations reserve capacity before backend allocation and transfer the resulting charge into the output allocation's lifetime owner.
  - Resident allocation charge is released only after the backend confirms native buffer release. An ambiguous native release failure retains the charge conservatively rather than falsely reporting the memory as free.
  - The temporary `ImageExecutor` GPU upload path has matching reservation, descriptor reconciliation and RAII release accounting.
  - The integration preserves the narrow GPU execution boundary: it does not turn the general `GraphTileExecutor` into a GPU executor and does not enable fan-out.

### What is not yet verified / remaining limitations

- PR #33 is still a draft. At the last status check, Windows Actions run #1025 (ID `52426224055`) was pending; there was no completed test result for the exact PR head `80b6293f...`.
- Do not claim formatting, workspace tests, Clippy, GPU feature check or GPU feature tests passed for PR #33 until the exact final head has a completed successful run.
- Budget integration currently covers the resident graph upload/output paths and temporary `ImageExecutor` uploads. It is not yet a complete global accounting/eviction system for every possible backend allocation.
- Conservative retention on ambiguous native release protects accounting correctness but can leave a charge permanently occupied. A later recovery/reconciliation design must not free it without proof that the native allocation is gone.
- There is no GPU cache eviction policy, no cache-wide pin/budget integration, no device-loss recovery, and no executable general DAG/fan-out runtime.
- The PR #29 and #32 work remains unmerged; PR #33 is the integration candidate. Re-evaluate overlap and supersession only after PR #33 is validated.

### Where work stopped

The implementation changes are committed to the isolated PR #33 branch. Windows CI run #1036 on `a2ce802...` failed at `cargo fmt --all -- --check`; tests, Clippy and GPU checks were skipped. The log identified remaining rustfmt differences in `executor.rs`, `gpu_residency.rs` and `graph_executor.rs`. These were corrected in commits `4b39dea`, `17c0998` and `c33125c`; the latest PR head is `c33125c94c40a527808d7fb10b059ac56d3680e4`. A fresh full Windows CI run for this exact head is still required. Do not merge or alter `main` while validation is incomplete.

### Next plan, in order

1. Complete Windows CI for the exact PR #33 head: format, workspace tests, Clippy, GPU feature check and GPU feature tests. Inspect full logs rather than relying only on the overall status.
2. Audit all allocation and cleanup branches: reservation failure before native work; backend allocation/upload failure; descriptor mismatch; duplicate/aliased IDs; successful release; synchronization retry; terminal native release failure; owner drop and retirement-queue drain. Add regression tests for accounting and native-resource lifetime correspondence.
3. Review the budget API and document its accounting scope, finite-limit configuration and conservative quarantine behavior. Merge PR #33 only after exact-head CI and final diff review.
4. Consolidate or close the overlapping PR #29/#32 only after confirming PR #33 fully supersedes the intended behavior; do not merge overlapping primitives independently.
5. Integrate budget reservations with GPU-resident cache ownership and cache pins. Design deterministic eviction that never evicts leased, pinned, in-flight or incompletely retired resources.
6. Add device-loss detection/recreation and deterministic CPU fallback with stale-generation rejection.
7. Only after those safety gates, implement executable multi-branch/fan-out GPU graph execution and CPU/GPU numerical parity. Keep the current strict unary executor as a safe fallback.
8. Resume measured image-quality and application work: RAW/DCP and color management, transform caching, non-destructive document/history, preview/export and the Windows UI. Measure real end-to-end performance rather than optimizing isolated synthetic tests.

### Continuation rules

- Keep working in `work/gpu-budget-resource-integration-v1` or a new clearly named work branch; never push these unfinished changes directly to `main`.
- Treat CI results as valid only for the exact commit SHA tested.
- Preserve the CPU reference path and current strict GPU preflight boundary.
- Never describe budget accounting as complete VRAM management, or planner support as executable fan-out.
- Keep this handoff, roadmap, changelog and GPU engine documentation synchronized after each material milestone.


## Follow-up validation — 2026-12-29

- PR merge-check run #1044 used synthetic merge SHA `e990eb8780ef1304ccee15e24cd6e0fb651787a2` and failed at `cargo fmt --all -- --check`. The remaining differences were all in `gpu_residency.rs`: the charge-slot lock expression and several test constructor calls. No tests, Clippy or GPU checks ran.
- Corrected the reported formatting in commit `acaa063326b5b51fbe6bf86675d7c3de072eff88`.
- Added two regression tests in `65fa68b00379fa24d5c416743998843d5bb8888c`: confirmed resident native release returns the budget charge; ambiguous native release failure retains the charge and is not retried.
- Follow-up commit `f6f624c` corrected the remaining rustfmt differences reported by runs #1050/#1051; commit `2d372ef` removed the final extra blank line. A test helper then required the same reservation/reconciliation contract as production allocations and was corrected in commit `8a3dfe4bb8e195d9eb34554747d9769df9af95ab`.
- Windows CI run #1056 (ID `52429723839`) passed on that exact head. All steps succeeded: formatting, workspace tests, Clippy, GPU feature check and GPU feature tests.
- PR #33 remains draft pending final patch review and merge preparation. The PR description and older status paragraphs above are historical snapshots; current status is the exact head and run #1056 recorded here.


## Current continuation snapshot — 2026-12-29 (PR #34 GPU resident cache ownership)

- Current `main` includes PR #33 merge commit `a7aecacc2f086a84280bea1b2340f784a05f6de1`; post-merge CI #1063 passed the complete Windows matrix.
- PR #34: https://github.com/stmastering/NewDay/pull/34; branch `work/gpu-resident-cache-v1`; current code head `d01e637fc4ad0d34a758c5f6dccceb2ab469cd8b`.
- PR #34 adds `GpuResidentCache`: bounded deterministic LRU ownership scoped to one device generation, explicit cache pins, fresh pins on hits, and eviction/removal that returns allocations to the caller.
- The cache never calls backend release directly. Returned allocations must be passed to the matching `GpuDeviceOwner` retirement queue. External pins, read leases and in-flight submissions still prevent premature release; eviction alone does not reduce physical allocation accounting.
- Tests cover deterministic LRU/capacity behavior, retirement blocked by a live cache-hit pin, and rejection of an allocation from another device generation.
- Windows CI #1074 (ID `52483003330`) and #1075 (ID `52483013113`) both passed formatting, workspace tests, Clippy, GPU feature check and GPU feature tests on the exact code head above.
- PR #34 is still Draft pending documentation synchronization and a final docs-inclusive full CI. Do not merge until the exact final head passes.
- Scope boundary: this cache is not yet integrated into all graph tile/cache paths and does not include automatic safe-retirement retry. `GraphTileExecutor` remains CPU-backed; `GpuLinearChainExecutor` remains unary/zero-halo; GPU fan-out and device-loss recovery remain unimplemented.

### Next steps

1. Review the final docs-inclusive PR diff and confirm only the four documentation files plus the cache module/export are changed.
2. Run full Windows CI on the exact final PR head; inspect formatting, workspace tests, Clippy and both GPU checks.
3. If all checks pass, mark PR #34 ready, squash-merge with an exact expected head SHA, then verify post-merge CI on `main`.
4. Next implement caller-side cache integration with graph tile cache, leases/pins and in-flight submissions, including safe retirement retry after blockers are released. Preserve physical allocation accounting until native release is confirmed.
5. Keep fan-out disabled until executable multi-branch behavior and CPU/GPU parity are independently implemented and tested.


## Current continuation snapshot — 2026-12-29 (GPU cache lease and retirement retry)

- Working branch: `work/gpu-cache-retirement-v1`, based on `main` after PR #34 and post-merge CI #1082 passed the full Windows matrix.
- Added `GpuResidentCache::get_with_read_lease`: a cache hit now has an explicit API to acquire a fresh pin plus a read lease. Callers must hold both across the full consumer lifetime.
- Added `GpuCacheRetirementQueue`: evicted allocations rejected by `GpuDeviceOwner::retire` remain strongly owned in a generation-scoped backlog. Explicit retries submit them when blockers are gone; errors and deferred counts remain observable.
- Added a regression test: retirement is deferred while a cache-hit pin and read lease are held, then succeeds after both are dropped; the device owner confirms native retirement.
- Not yet implemented: graph executor integration, cache-key derivation at the GPU execution boundary, miss/upload/insert flow, in-flight submission binding, end-to-end output parity, device-loss recovery or fan-out.
- Preserve the CPU reference path. `GraphTileExecutor` remains CPU-backed; `GpuLinearChainExecutor` remains strict unary/zero-halo. Do not infer executable fan-out from planner capabilities.

### Next steps

1. Run the full Windows CI matrix on the exact branch head and inspect every job.
2. If green, review the complete diff and open a PR; do not merge until the exact final head passes CI.
3. Design executor integration separately: cache key must include the same source, upstream, parameter, algorithm, ROI, quality and color-context identity as the CPU cache; cache-hit pin/read lease and submission records must remain alive through completion.
4. Add miss/upload/insert and hit/read/dispatch parity tests without altering CPU fallback behavior.
5. Keep fan-out disabled until the multi-branch runtime and CPU/GPU parity are implemented and independently validated.

## Latest verified continuation — PR #36

- PR #36: https://github.com/stmastering/NewDay/pull/36 (`work/gpu-linear-cache-integration-v1`).
- Added non-destructive snapshot readback on `GpuResidentTile` and `GpuResidentOutput`. It holds device-work and read-lease guards while synchronizing and reading back; the allocation remains resident and reusable. The consuming `readback` API remains destructive.
- Regression test covers snapshot, subsequent GPU exposure dispatch, another snapshot, and final destructive readback/release.
- Windows CI run #1101 passed all checks: formatting, workspace tests, Clippy, GPU feature check and GPU feature tests.
- This PR is a prerequisite only. Cache hit/miss, upload/insert, retaining leases across submissions, and eviction retirement integration are not yet implemented. `GraphTileExecutor` remains CPU-backed; GPU fan-out remains disabled.
- Next: merge PR #36 after exact-head review and post-merge CI, then implement the bounded cache path in `GpuLinearChainExecutor` without changing CPU reference execution.


## Latest continuation snapshot — 2026-12-29 (GPU linear-chain resident cache integration)

- Working branch: `work/gpu-linear-cache-integration-v2`.
- Exact docs-inclusive branch head at final review: `b578010f8c3a23a02f851739d3345c0aa3a8eeb1` (`docs: finalize GPU cache handoff status`). `main` has not been modified by this branch.
- Earlier Windows CI run #1124 / ID `52511714286` passed on code head `38bf4ff8f67df435c667533082f7a6358cfe0fdf`; final docs-inclusive Windows CI #1134 / ID `52516433120` passed on exact head `b578010f8c3a23a02f851739d3345c0aa3a8eeb1`. Formatting, workspace tests, Clippy, GPU feature check and GPU feature tests all succeeded.
- `GpuLinearChainExecutor` now uses `GpuResidentCache` for the supported unary zero-halo chain. Cache keys preserve the canonical CPU cache identity fields: source fingerprint, node ID, upstream fingerprint, parameter fingerprint, algorithm version, ROI, quality and color-context fingerprint.
- Cache-hit pins/read leases are held through the chain use interval. New resident outputs are protected before insertion. Evictions/rejected inserts go through the deferred device-owned retirement queue; resources are not treated as freed while pins, leases or submissions remain active.
- Terminal output is obtained with non-destructive `readback_snapshot`, preserving resident resources for cache reuse.
- Regression `cached_linear_chain_reuses_intermediates_without_reupload_or_dispatch` confirms that repeating the same chain avoids another upload/dispatch.
- Important limits: `GraphTileExecutor` remains CPU-backed; GPU fan-out and arbitrary DAG execution remain disabled; no native device-loss recovery or comprehensive backend-wide VRAM manager is claimed.

### Immediate next steps

- [x] Review the complete branch diff against `main`; only `gpu_residency.rs`, `graph_executor.rs` and the three GPU/roadmap/handoff documentation files are changed.
- [x] Synchronize documentation with the implementation and exact docs-inclusive CI head.
- [x] Pass full Windows Rust core CI #1127 on `bf4f6560fb9ed00a3a96ae735aff4bc632c88c62`.
- [x] Pass final Windows Rust core CI #1134 on exact head `b578010f8c3a23a02f851739d3345c0aa3a8eeb1`.
- [x] Open draft PR #37: https://github.com/stmastering/NewDay/pull/37.
- [x] Final diff reviewed: five scoped files only; exact-head CI #1134 is green.
- [x] PR #37 merged as `4a29dd93f6d4e134674c4ef26c4a933eb0393168`; post-merge Windows Rust core CI #1135 passed.

Next engineering gate after merge: add explicit deterministic CPU-reference parity coverage before widening GPU execution. Keep GPU fan-out disabled and preserve the CPU reference path.

## Latest continuation — deterministic CPU-reference parity (2026-12-29)

- PR #37 merged as 4a29dd93f6d4e134674c4ef26c4a933eb0393168; post-merge Windows Rust core CI #1135 passed.
- New working branch: work/gpu-linear-cpu-parity-v1; draft PR #38.
- Added cached_linear_chain_matches_deterministic_cpu_reference: executes the same two-pass exposure graph through the CPU GraphTileExecutor and cached GPU linear-chain executor, compares all RGB channels within 1e-6, and requires exact alpha equality.
- The fixture uses multiple distinct pixels and node-specific exposure values. It checks numerical output as well as the expected GPU upload/dispatch/readback counts.
- The fixture is scoped to the mock GPU backend and strict unary zero-halo path. It does not establish general operator/hardware parity or enable fan-out.
- Exact code head 19db1c8962493b9e328d91e1284a9e4c9d8fcf13 passed Windows Rust core CI #1154 (run ID `52522281752`): formatting, all workspace tests, Clippy, GPU feature check and GPU feature tests.
- Documentation follow-up records PR #37 merge and its successful post-merge CI. The docs-only commits after #1154 did not alter code; obtain a fresh exact-head CI before merge.
- PR #38 remains open pending final docs-inclusive CI and independent review of the parity fixture. `main` is unchanged by this work branch.
- Keep GPU fan-out disabled. Current fixture validates the mock backend and a narrow two-pass exposure chain only; it is not proof of general operator or hardware parity.


## Current continuation — PR #38 CPU-reference parity (2026-12-29)

- `main` is `4a29dd93f6d4e134674c4ef26c4a933eb0393168`; PR #37 is merged and post-merge CI #1135 passed.
- PR #38: `work/gpu-linear-cpu-parity-v1`, current head before this documentation update `eeb16b2a90f3456d24b3d2d9800ebf330b60f070`.
- The parity test runs a two-pass exposure graph through CPU `GraphTileExecutor` and cached GPU linear-chain executor; RGB tolerance 1e-6, alpha exact. It also checks source immutability and expected transfer/dispatch counts.
- Full Windows CI #1154 passed on code head `19db1c8962493b9e328d91e1284a9e4c9d8fcf13`; it is not the current docs-inclusive head. Run and inspect the complete matrix on the final head before merging.
- Scope is mock-backend unary zero-halo parity only. Keep GPU fan-out disabled.
- Next roadmap task after PR #38: complete budget/cache/submission lifetime integration and deterministic safe eviction; then device-loss detection/recreation and deterministic CPU fallback. Only after these safety gates expand operator coverage and multi-branch execution.
- RAW/DCP and color management remain the next image-quality track after GPU safety gates; do not treat raster ICC support as DCP support.

## Current continuation — budget-aware GPU cache eviction (2026-12-29)

- PR #38 merged at `59bf6b4a76ceb12985da9422789f7948cea5d9bd`; post-merge Windows CI #1188 passed.
- PR #39 branch `work/gpu-budget-aware-cache-eviction-v1` was rebased onto `main` commit `59bf6b4a76ceb12985da9422789f7948cea5d9bd`. Windows CI #1191 found remaining rustfmt-only differences; corrected at exact code head `9958064629c1baf3b81b6254a1907875ebe2d757`. A fresh full docs-inclusive CI is required.
- Added deterministic LRU eviction access and budget-aware admission in `GpuLinearChainExecutor` before source upload and each output allocation.
- Evicted resources enter the device-owned retirement path; budget charges remain held until native release is confirmed. Pinned, leased or in-flight resources cannot be force-freed; if they block admission, execution returns a safe budget error.
- Added constrained-budget regressions that force LRU eviction, prove pinned cache entries remain charged and block overcommit, and verify deferred retirement releases charges after pins are dropped.
- CI #1195/#1196 on head `181d2db58bdaca769f9de32dc51b2821f0ca6846` exposed two incorrect budget-test assumptions; these fixtures were rewritten to directly test live-source admission and cache-pin/read-lease retirement. CI #1206 on `dc62fa6e...` passed format + workspace tests (174/174), then Clippy failed on one unused import. CI #1208 uses code head `a3057439...` with that import removed; it remains in progress and does not include the following handoff-only commit.
- The latest PR code includes two targeted constrained-budget regressions: one rejects a source/output plan that cannot fit a one-tile budget without leaving entries or charges; the other removes cache entries while external pins/read leases are held, verifies deferred retirement and preserved allocation charges, and verifies both native allocations release after all blockers are dropped.
- This is a bounded executor integration step, not a global VRAM manager. Remaining roadmap work includes broader allocation-path accounting, device-loss recovery/CPU fallback, then multi-branch runtime and parity. Keep GPU fan-out disabled.


## Validation update — 2026-12-29 (PR #39)

- Windows CI #1206 on code head `dc62fa6e82970dd46001bd42647455a8f8f1ad68` passed formatting and all 174 tests, then Clippy failed because the new pin/lease regression retained an unused local import. The import was removed in `a3057439b44ff90f45770d20efb02221f109ffb9`.
- CI #1210 on `eafa12565d2d16aa08e65f2593d738e10d7086eb` passed formatting but was cancelled during test execution when a newer commit was pushed; do not treat it as a pass.
- Current PR head: `57ffa78a59f0e2516ce852da55a41341f39495bf`. Exact-head CI is #1212 (run ID `52542787552`), currently in progress; the older code-only run #1208 is superseded and not a final docs-inclusive validation.
- PR #39 remains Draft and unmerged; `main` remains at `59bf6b4a76ceb12985da9422789f7948cea5d9bd`.


## CI retry note — 2026-12-29 (PR #39)

- Exact docs-inclusive head `e6c7bf7a77a61634a2863acb8a53805cd6d6d4cd` triggered CI #1213 and #1214; #1214 was cancelled during rustup/toolchain provisioning. These are infrastructure cancellations, not code failures.
- Rerun of CI #1212 attempt 2 is now running on code head `57ffa78a59f0e2516ce852da55a41341f39495bf`, which predates the latest docs-only handoff update. Formatting is green; workspace tests are running. The result cannot satisfy the final docs-inclusive PR gate.
- No new source changes are needed after removal of the unused test import; no Clippy or GPU result is claimed yet.

 
## Validation and retry status — 2026-12-29 (PR #39)

- Source/tests: the final budget admission and pin/read-lease retirement regression code contains no unused RetirementQueueError import. The code-only CI #1206 passed all 174 tests before Clippy exposed that unused import; the import was removed in a3057439...
- CI #1210 on eafa125... and exact-docs CI #1214 on e6c7bf7... were cancelled while provisioning Rust/toolchain dependencies. Exact-docs CI #1212 on 57ffa78... was manually rerun as attempt 2; formatting passed, but the test step was cancelled while downloading dependencies. CI #1213 is still queued/pending for e6c7bf7...
- Latest docs-inclusive PR HEAD: 6aebc4bfc824bceaa37bb14655f6e7b6b13a23ed. No completed full Windows run exists for this SHA yet. Do not mark the PR green, ready or merged on the basis of prior commits or cancelled runs.
- PR #39 is Draft, main remains 59bf6b4a76ceb12985da9422789f7948cea5d9bd, and no review threads/reviews are outstanding.


## Latest validation status — 2026-12-29 (PR #39)

- The full Windows run #1212 on previous head `57ffa78a59f0e2516ce852da55a41341f39495bf` was cancelled during cargo dependency downloads after formatting passed; no test, Clippy or GPU result is established by that run.
- Full docs-inclusive run #1216 (ID `52543243418`) was queued on previous docs head `6aebc4bfc824bceaa37bb14655f6e7b6b13a23ed`. The current PR head is `884ae9099e76baec48eedfaf2623be15857be22b`; a separate exact-head CI is required for this docs-inclusive commit.
- Repeated cancellations occurred during Rust toolchain/dependency provisioning. No code failure is evidenced on the current source head after the Clippy unused-import fix.
- PR #39 remains Draft and unmerged. `main` remains `59bf6b4a76ceb12985da9422789f7948cea5d9bd`. GPU fan-out remains disabled.


## Latest continuation status — 2026-12-29 (PR #39)

- The exact docs-inclusive PR head is `7ec14ea8c2966b18d11504899eba51ac575fdc62`.
- Windows Rust core CI #1219 (run ID `52543397299`) completed successfully on that exact SHA. Formatting, workspace tests, Clippy, GPU feature check and GPU feature tests all passed.
- This supersedes earlier entries describing #1212/#1216 as pending or requiring a later exact-head run. Those entries are historical only.
- PR #39 remains open and Draft; no review submissions or review comments were returned by GitHub at the time of this check. `main` remains `59bf6b4a76ceb12985da9422789f7948cea5d9bd`.
- Scope remains strict unary zero-halo budget-aware cache eviction. It is not a backend-wide VRAM manager; device-loss recovery and GPU fan-out are still future work.


## Current continuation — device-loss detection foundation

- PR #39 (budget-aware cache eviction) was merged as `132293b7b25abe728cc770c300c1d4a7305745aa`; post-merge Windows Rust core CI #1223 passed on that exact main commit.
- PR #40 is the separate CI workflow change to skip Rust/GPU tests for Markdown-only changes while preserving the existing required `test` job. Its workflow-change commit must still pass the full suite before merge.
- Working branch `work/gpu-device-loss-state-v1` adds wgpu device-lost callback registration, terminal state tracking, typed `GpuError::DeviceLost`, and the backend-neutral `GpuBackend::device_lost_error()` query. Work after loss is rejected; release remains available for retirement.
- The unit test covers the terminal state object. Exact-head Windows CI is still required; no passing result is claimed yet.
- This is not yet generation invalidation, device recreation, stale-cache migration or automatic CPU fallback. Those remain the next implementation steps. Keep GPU fan-out disabled.


## Current continuation — synchronized device-loss branch (2026-12-29)

- PR #40 (documentation-only CI optimization) was squash-merged into `main` as `f5baaa52e951eed80d76014798cb768744b10c96`. Post-merge main CI run #1242 (ID `52586475785`) was running at the time of this update; do not mark it green until completed.
- PR #41 original exact head `3d1e5d5a294532f7143c3da9622caf2af6c11827` passed both push run #1240 (ID `52547459977`) and pull_request run #1241 (ID `52547473710`). Its base became stale after PR #40 merged, so its work is being carried onto a fresh branch from current main: `work/gpu-device-loss-state-main-sync-v1`.
- The synchronized branch contains the two GPU source changes and the three corresponding documentation updates. Its exact-head CI and PR mergeability are still pending; no merge is claimed.
- Implemented scope remains device-loss detection and operation rejection only. Generation invalidation, stale-cache handling, deterministic CPU fallback and device recreation are follow-up gates. GPU fan-out remains disabled.


## Current continuation — device-owner loss integration (2026-12-29)

- PR #42 was merged as `9198786ef11d1f3ff690b950e5bb224dbb0bde9b`; exact-head PR runs #1248 and #1249 passed, and post-merge main run #1250 passed on that commit.
- Working branch: `work/gpu-owner-device-loss-invalidation-v1`.
- `GpuDeviceOwner::refresh_device_state` observes `GpuBackend::device_lost_error`, invalidates the generation, and is called by validity checks, work-guard admission and retirement polling.
- Retirement queue now handles terminal device loss separately: it skips further device polling, abandons completion receipts only for already-sealed allocations with no readers/cache pins, then runs the existing one-attempt release/bookkeeping path. Healthy-device completion semantics are unchanged.
- Added mock tests for owner invalidation/work rejection and retirement cleanup with a pending submission at device loss. This branch's exact-head full CI is still pending; no pass is claimed yet.
- Remaining: stale GPU cache invalidation, deterministic CPU fallback, then device recreation. GPU fan-out remains disabled.


## Current continuation — stale GPU cache invalidation (2026-12-29)

- PR #43 merged as `a4cafa35b1fc2c82412ad170d65d818149331088`. The full exact-head PR CI #1258 passed; post-merge main CI #1250 passed. The post-merge run for #43 is #52593443042 and was still running when this handoff was updated; re-check before claiming it passed.
- Working branch: `work/gpu-stale-cache-invalidation-v1`.
- GPU cache lookup now checks the allocation's shared device-activity gate before acquiring a new cache pin. After terminal device loss it returns a miss and leaves ownership in the cache.
- `invalidate_stale(&GpuDeviceOwner)` checks that the owner matches the cache generation and is invalid, then returns all entries in deterministic LRU order. The caller must pass each returned allocation into the device retirement queue; no silent drop occurs.
- Added a mock-backend regression for cache hit before loss, miss after loss, explicit extraction, and successful loss-safe retirement.
- Exact-head CI for this working branch is not yet available; validate formatting, workspace tests, Clippy, GPU feature check and GPU feature tests before merge.
- Next: deterministic, one-shot CPU fallback for typed device-loss failures in graph tile requests, ensuring cached GPU output is never reused. Device recreation remains a separate later gate. GPU fan-out remains disabled.

## CI correction note — PR #44 (2026-12-29)

- Exact PR CI run #52594100555 failed in the workspace Tests step before Clippy/GPU jobs. Root causes: an accidental duplicate regression test and an obsolete call to a non-existent `MockBackend::lose_device()` helper.
- Removed the duplicate definition. The remaining regression uses the mock backend's explicit `device_lost` atomic flag. Corrected source commit: `beea1c04e3ea32a437bc6ee9f12272459a53235`.
- A fresh exact-head pull_request run for this correction had not yet appeared at handoff update time. PR #44 remains Draft and must not be merged until exact-head formatting, workspace tests, Clippy, GPU feature check and GPU feature tests all pass.

- Follow-up CI #1271 exposed a second test issue: toggling the mock backend loss flag alone did not invalidate the shared `GpuDeviceActivity` gate consulted by cache lookup. The regression now calls `device.refresh_device_state()` after injecting backend loss before asserting the cache miss. Fix commit: `b6bdcedd002f909751053fdfb8dc860116f20b0a`. Await exact-head PR CI; do not merge yet.


## Current continuation — one-shot CPU fallback after GPU device loss (2026-12-29)

- PR #44 merged as `b51a9b83c9b4228d11ed2ac5d7d0bcb50cb7ded5`. Post-merge main CI run #52600843804 completed successfully: formatting, workspace tests, Clippy, GPU feature check and GPU feature tests all passed.
- Working branch: `work/gpu-device-loss-cpu-fallback-v1`, based on that main commit.
- Added typed terminal loss reporting at resident work admission boundaries and `GpuLinearChainError::is_device_lost`, which recognises only `TileExecutionError::Gpu(GpuError::DeviceLost(_))`.
- Added `execute_with_cpu_fallback`: exactly one GPU attempt, and exactly one CPU `GraphTileExecutor` execution only when the GPU result is typed device loss. It validates output, ROI, source fingerprint, upstream fingerprints, quality and color-context identity, then runs the CPU request as one tile over the same ROI.
- CPU algorithms and source remain caller-provided through the CPU executor. GPU kernel parameters are not automatically converted to CPU operations; equivalent CPU `TileOperation` registrations must be supplied for the same graph.
- Regression tests cover typed device-loss fallback, one CPU source invocation, no fallback on generic backend errors, and no fallback when the request is cancelled.
- PR #45 is open in Draft. Its current exact-head run is #1283 (ID `52603458631`) on SHA `d19a9ead5e8dcc98fb2b8f3ad8922b7c8899f457`; formatting passed and workspace tests are running. Do not merge until tests, Clippy, GPU feature check and GPU feature tests pass on this exact SHA.
- Remaining after this stage: device recreation and old-generation lifecycle tests. GPU fan-out remains disabled.

## PR #45 CI note (2026-12-29)

- Historical exact-head pull_request run #1278 (ID `52602673219`) stopped at `cargo fmt --check` because of rustfmt differences in `graph_executor.rs`; downstream checks were skipped.
- Formatting corrections are committed on the working branch. A fresh exact-head pull_request run is required; no passing result is claimed until it completes.

- Historical exact-head PR run #1279 (ID `52602925138`) stopped at formatting with helper signature, tile-count/extraction and test source formatting differences. This was corrected in subsequent commits.

- Historical exact-head PR run #1281 (ID `52603183545`) stopped at formatting with one remaining parity-test source assignment difference. The final correction was pushed before run #1283, whose formatting step has passed.

- Exact-head PR run #1284 (ID `52603872218`) passed formatting but failed the workspace Tests build because the new `MockGpu` test fixture used `AtomicBool` without importing it in `gpu_resident_tests`. No Clippy/GPU stages ran. Added the missing test-module import in the latest code commit; a fresh exact-head PR run is required.

- Exact-head PR run #1286 (ID `52604635778`) passed compilation setup but failed `cargo fmt --check` only because the new `AtomicBool` import must be ordered before `Mutex`. No test/Clippy/GPU stages ran. Corrected import order is on the latest branch commit; require a fresh exact-head PR run.

## Device recreation — core lifecycle controller (2026-12-29)

- Working branch `work/gpu-device-recreation-lifecycle-v1`, based on PR #45 merge commit `08d45e37e0d356392c9e8aa3c25874dbb960697b`.
- Added backend-neutral `GpuDeviceLifecycle`: caller supplies a backend factory; replacement is created before the active state is swapped, so factory failure preserves the current owner. Successful replacement creates a fresh `GpuDeviceOwner` with a new generation, independent budget and retirement queue; previous owner is invalidated and retained for deferred cleanup.
- Controller polls retirement queues for old generations and retains an owner while pending retirements or external Arc owners remain. Old allocation handles are never migrated or reused in the new generation.
- This is lifecycle orchestration only, not a concrete wgpu adapter/device factory. Backend-specific creation, device re-request and real-hardware recovery validation remain separate.
- Exact-head CI for this branch has not been run yet. PR #45 post-merge main CI run #52605999324 was running at this handoff update; re-check before claiming it passed. GPU fan-out remains disabled.


## Current continuation — device recreation lifecycle controller (2026-12-29)

- PR #45 merged as `08d45e37e0d356392c9e8aa3c25874dbb960697b`. Exact-head PR CI #1288 (ID `52604918971`) passed formatting, workspace tests, Clippy, GPU feature check and GPU feature tests.
- Post-merge main CI run #52605999324: formatting, workspace tests and Clippy passed; GPU feature check was running when this handoff was started. Re-check the final status before claiming complete.
- Working branch: `work/gpu-device-recreation-lifecycle-v1`, based on the PR #45 merge commit.
- Added backend-neutral `GpuDeviceLifecycle` with caller-provided backend factory. It only swaps the active owner after factory success; a failure preserves the current owner and generation.
- Successful recreation creates a fresh owner with new generation, independent allocation budget and retirement queue. Previous owner is invalidated and retained until old allocations/external references are released and its retirement queue drains.
- Added tests for factory failure preservation, successful generation replacement, rejection of stale allocations by the new owner, retirement through the old owner, and retention until external allocation handles are dropped.
- Exact-head CI for this branch has not yet been run. No merge is claimed. Concrete wgpu device re-request/factory and real-hardware recovery validation remain future work; GPU fan-out remains disabled.

- Initial exact-head PR #46 run #1299 (ID `52607101747`) stopped at `cargo fmt --check` with two formatting-only differences in `gpu_retirement.rs`: the `poll_retired_generations` signature and one long lifecycle assertion. No tests/Clippy/GPU stages ran on that SHA. Both rustfmt changes are applied in the latest source commit; next exact-head run is required.

- Exact-head PR #46 run #1302 (ID `52607439046`) passed formatting but failed workspace test compilation: `unwrap_err()` required the success type `Arc<GpuDeviceOwner>` to implement `Debug`. The test now uses an explicit `match` to assert the factory error without adding a spurious Debug implementation to the owner API. Clippy/GPU stages did not run on the failed SHA; a new exact-head PR run is required.

- Exact-head PR #46 run #1305 (ID `52608045040`) passed formatting but failed one lifecycle test: the assertion expected the old owner to remain queued after dropping the external owner handle, but the controller can then collect it immediately once allocations are released. The test now deliberately retains an external owner reference while asserting old-generation retention, drops the old allocation and verifies native release, then drops the owner handle and verifies eventual collection. Remaining 183 tests passed. Re-run the full exact-head PR suite.


## Current continuation — async wgpu device recreation factory (2026-12-29)

- PR #46 merged as `6dc82c3622683412e41137cc14f0d7e1730e077c`. Exact-head PR CI #1310 (ID `52608884166`) passed all checks; post-merge main CI #52609742189 also passed formatting, tests, Clippy and both GPU feature stages.
- Working branch: `work/wgpu-device-recreation-factory-v1`, based on PR #46 merge.
- Added `WgpuBackend::request_into_lifecycle_async`: obtains a fresh wgpu backend asynchronously, then calls `GpuDeviceLifecycle::create_or_recreate`; active owner is only replaced after backend creation succeeds.
- Added fallback-adapter integration test: new generation is distinct, old generation is invalidated, new owner refuses an old native allocation, and old owner retires/releases it before controller collection.
- Exact-head CI for this branch has not yet been run. No merge is claimed. Real hardware device-loss/re-request testing and application runtime/UI wiring remain outstanding; GPU fan-out remains disabled.

- Initial exact-head PR #48 run #1321 (ID `52610983030`) reached `cargo fmt --check` and failed only on three rustfmt differences in the new wgpu recreation integration test in `gpu_wgpu.rs`. Workspace tests, Clippy and GPU feature stages were skipped. Applied the exact rustfmt layout in the latest source commit; a fresh exact-head PR run is required.

## Current continuation — async wgpu recreation factory merged (2026-12-29)

- PR #48 merged into `main` as `624987612051db2c5128fce500d07b72b399ea8c`.
- Exact-head pull_request CI #1347 (run ID `52611311521`) passed all steps on `e250b7ef6d8841bf0eb7fe4644fae49cb76a9f16`: formatting, workspace tests, Clippy, GPU feature check and GPU feature tests.
- Post-merge main CI #52612413048 was still running when this handoff was updated; re-check the final result before considering the main validation gate closed.
- `WgpuBackend::request_into_lifecycle_async` now requests a fresh wgpu Instance/adapter/device and only then installs it through `GpuDeviceLifecycle::create_or_recreate`. The current generation remains active if the backend request fails. Old allocations stay bound to the old backend and must be retired there.
- PR #47 was closed without merge because its simplified `GpuDeviceManager` duplicated the more complete `GpuDeviceLifecycle` from PR #46. PR #41 was also closed as superseded by PR #42 and its subsequent integrations.
- Current repo remains an engine workspace (`newday-core` plus the RCD adapter); it does not yet contain a desktop application shell. README still defers the Windows desktop shell until the image-engine contracts are established.
- Next: add an application/runtime coordinator around `GpuDeviceLifecycle` and the async wgpu factory; prevent out-of-order concurrent recreation requests from installing stale devices; rebuild graph executor/cache state for each new generation; expose recovering/unavailable UI state and resume GPU rendering only after successful installation.
- Remaining validation: test a genuine device-loss/re-request cycle on integrated and discrete hardware. The current CI uses a fallback-adapter path; it is not real-hardware loss/recovery validation. GPU fan-out remains disabled.


## Current continuation — GPU recreation request ordering (2026-12-30)

- Clean working branch: `work/gpu-recreation-coordinator-v2`, created directly from current `main`.
- PR #50 was closed without merge because its branch had been built from an incorrect Git tree and its diff contained unrelated file deletions. None of its changes were merged.
- Added `crates/newday-core/src/gpu_runtime.rs` and exported `gpu_runtime` from `lib.rs`.
- `GpuRuntimeCoordinator` issues monotonically increasing tickets before asynchronous device creation. A candidate is installable only when its ticket is still the newest issued request; late older completions are rejected.
- Backend creation remains outside the coordinator lock. A backend-creation failure preserves the active owner and prevents an older pending request from installing later.
- Added deterministic tests for stale completion ordering, factory failure preservation, and exactly-once factory invocation.
- Exact-head Windows CI has not yet been run on this clean branch. Do not merge until formatting, workspace tests, Clippy, GPU feature check and GPU feature tests all pass on the exact head.
- Next: wire the coordinator into an application runtime/event loop; rebuild graph/cache state per generation; define recovering/unavailable state; add concurrent async wgpu factory tests and real-hardware recovery validation. Keep GPU fan-out disabled and never migrate native allocations.


## Current continuation — async wgpu recreation through runtime coordinator (2026-12-30)

- Clean working branch: `work/wgpu-runtime-coordinator-clean-v1`, created directly from main after coordinator PR #51 merged as `9983ecf517b85abd6d9bfa67fe93baa4ac6b96f5`.
- PR #51 exact-head Windows CI #1396 passed formatting, workspace tests, Clippy, GPU feature check and GPU feature tests before merge.
- Added `WgpuBackend::request_into_runtime_async`: it issues a monotonic coordinator ticket before awaiting wgpu adapter/device creation, then installs the completed backend only if that ticket is still newest.
- A later-issued request supersedes older pending requests even if the newer request itself fails; active owner remains unchanged on backend creation failure. Adapter/device creation remains outside locks.
- The existing `request_into_lifecycle_async` remains for externally serialized callers. Concurrent recreation paths should use the new coordinator-aware entry point.
- Added a fallback-adapter integration test that performs two coordinated async wgpu creations and checks ticket sequencing, generation replacement and old-owner invalidation.
- Exact-head Windows CI #1420 passed formatting, workspace tests, Clippy, GPU feature check and GPU feature tests; PR #53 was squash-merged as `407b06ca7d02bbe2c0e7825962ccef11541dc30f`.
- Remaining after PR #54: connect the coordinator and executor manager in the future desktop runtime/event loop; expose recovering/unavailable state; add in-flight CPU-fallback tests and real-hardware loss/recreate validation. The repository currently has no desktop app shell/event loop to wire to.
- Keep GPU fan-out disabled and never migrate native allocations between generations. Do not merge until exact-head CI and diff review pass.


## Current continuation — generation-bound executor replacement (2026-12-30)

- PR #54 merged into `main` as `5a2d6df10b3152328ff65d7ecdebf9143a75cfeb`; exact-head Windows CI #1443 passed formatting, workspace tests, Clippy, GPU feature check and GPU feature tests.

- PR #53 is merged into `main` as `407b06ca7d02bbe2c0e7825962ccef11541dc30f`; exact-head CI #1420 passed all five checks.
- Added shared-owner constructors to `GpuLinearChainExecutor` and `GpuExecutorGenerationManager`. The manager installs a new executor/cache for a valid owner, detaches the old executor and explicitly clears its cache through its own retirement queue.
- Added a regression test for invalidated old generation, new executor activation and manager clearing.
- Next: integrate the coordinator and executor manager in the future desktop runtime, add end-to-end in-flight recovery/CPU fallback tests, and validate on real integrated/discrete GPUs.
- Never reuse an executor/cache across generations; never migrate native allocations. GPU fan-out remains disabled.

## Current continuation — generation-bound cache retirement regression (2026-12-30)

- Working branch: `work/gpu-generation-cache-retirement-test-v1`, based on `main` after PR #55.
- Extended the generation-manager regression to populate the old executor cache before invalidating its owner and installing a replacement generation.
- The test retains an external cache pin and read lease across replacement. The manager clears the old cache through the old executor; the leased allocation is deferred by the original retirement queue and released only after the external lease/pin are dropped and retirement is polled.
- The replacement executor is verified to start with an empty cache. Native allocations are never migrated between generations.
- Exact-head CI is pending. Do not merge until formatting, workspace tests, Clippy, GPU feature check and GPU feature tests pass on the exact head.
- Next: if the regression passes, retain it as coverage for cache retirement across generation changes. Then move to end-to-end recovery tests for in-flight graph work and CPU fallback; desktop event-loop integration remains deferred until a shell exists.


## Current continuation — loss after cached intermediate (2026-12-30)

- Working branch: `work/gpu-loss-after-cached-pass-v1`, based on current `main` after merged PR #56.
- Extended the GPU mock to trigger device loss on a selected dispatch number.
- Added a regression for first-pass success/cache insertion followed by second-pass terminal device loss, one-shot CPU fallback, and explicit stale-cache retirement through the original generation owner.
- This branch currently contains test-only changes. The first Rust run passed formatting and 190 tests but caught the new scenario using the aggregate dispatch counter; the mock now tracks `dispatch_into` calls independently. Exact-head CI must pass formatting, workspace tests, Clippy, GPU feature check/tests and docs validation before merge.
- No production behavior has been changed. GPU fan-out remains disabled, and native allocations are never migrated between device generations.


CI note (2026-12-30): the scheduled mock device-loss trigger was corrected to remain armed until its target `dispatch_into` call. The test still requires a clean exact-head CI run before merge.


## Latest verified continuation — PR #59 merged (2026-12-30)

- PR #59: https://github.com/stmastering/NewDay/pull/59 — squash-merged as `e609c52c1e6a21009f67a7dc3008121d3e68bb57`.
- Final PR head: `cf0eeab883cde702329a066b89749dd99bd4730d`.
- Exact-head Windows CI #1485, run ID `52726774165`, passed: formatting, workspace tests, Clippy, GPU feature check and GPU feature tests.
- Regression: GPU dispatch #1 completes and is cached; dispatch #2 reports terminal device loss; CPU fallback renders the original ROI exactly once; stale cache is explicitly invalidated and retired through the original generation owner; no stale readback occurs.
- PR #59 also hardens CI scope detection: when a push base SHA is absent or unavailable locally, full Rust validation runs instead of failing before tests.
- This is deterministic mock coverage, not automatic desktop recovery or real-hardware loss/recreation validation. No desktop shell/event loop exists yet. GPU fan-out remains disabled; native allocations never migrate across generations.
- Next: inspect the remaining in-flight graph cancellation/recovery boundary for a distinct uncovered case; do not add UI recovery state before a desktop runtime exists. Keep the main architecture and existing safety gates intact.


## Completed continuation — cancellation with cached GPU read lease (PR #61, 2026-12-30)

- Working branch `work/gpu-cancel-with-cached-read-lease-v1` was squash-merged into `main` as `cdc96e96de04682333675de156524f6255d780e7`.
- Added `cancellation_during_downstream_dispatch_releases_cached_read_lease` in `crates/newday-core/src/graph_executor.rs`.
- Test first populates the cache for the first node, then executes the two-node chain so the cached upstream allocation is pinned/read-leased while the downstream dispatch is submitted.
- The mock cancels after accepting the downstream dispatch. Assertions cover synchronization, no additional readback, preserved cache entry, and successful retirement after `execute_cancellable_cached` returns and the cache is cleared.
- This is test-only coverage. Formatting passed, but two full workspace test attempts terminated with Windows `STATUS_STACK_BUFFER_OVERRUN` while the test harness was running; no Rust assertion failure was reported. The initial isolated command used `--exact` with an unqualified test name and therefore ran zero tests; this was confirmed from its output (`0 passed; 160 filtered out`). The command is corrected to use a substring filter, ensuring the regression actually runs. The full-suite crash remains `STATUS_STACK_BUFFER_OVERRUN`; the next run serializes the workspace test harness to check whether parallel execution is involved.
- Exact-head Windows CI #1528 passed all required checks after the synchronization-count assertions were corrected. The workspace suite is serialized in CI (`--test-threads=1`); production code is unchanged.
- If CI fails, inspect the exact failing step/log and fix the test or fixture. Do not change production behavior unless a demonstrated defect requires it. Keep GPU fan-out disabled and preserve generation-bound resource ownership.


## PR #61 CI diagnosis history (resolved)

The isolated regression now runs and exposed a test expectation error: the backend records three synchronizations, not two. Dispatch and readback counts were as expected; the assertion panic poisoned the mock synchronization mutex during unwinding, which caused the secondary Windows stack-overrun termination. A follow-up review caught that the first correction had changed a neighboring test instead of the new cancellation regression. The neighboring test's original count is restored, and the cancellation regression now expects the observed three synchronization events; production code is unchanged.

## Latest merged work — PR #61 (2026-12-30)

- PR #61 (`test(gpu): cover cancellation with cached read lease`) squash-merged to `main` as `cdc96e96de04682333675de156524f6255d780e7`.
- Exact-head Windows CI #1528 / run `52756782216` passed formatting, isolated cached-cancellation regression, workspace tests, Clippy, GPU feature check and GPU feature tests on `df52400bd2dda264b63b3d551e76d7b42bb73558`.
- Regression confirms cancellation after accepted downstream dispatch synchronizes, performs no extra readback, preserves the cached entry, and releases its pin/read lease so cache retirement completes after the call returns.
- No production behavior changed. GPU fan-out remains disabled; do not introduce desktop UI recovery state before a desktop shell/event loop exists.
- Next: inspect the next distinct GPU graph/cache lifecycle boundary for a concrete missing regression; avoid duplicating existing cancellation and device-loss coverage.

## Latest merged work — PR #64 final-readback device-loss regression (2026-12-30)

- PR #64 squash-merged as `61c29ac6e0fbb08cefb73b0ffbc0356301a8a7c2`.
- Exact-head Windows CI run `52759936499` passed on `a566f75e0ccbb820841cf79e9dece8ff32237eaf`: formatting, isolated regression, workspace tests, Clippy, GPU feature check and GPU feature tests.
- Added `device_loss_during_final_readback_falls_back_and_retires_stale_cache`: both GPU passes complete and populate cache, then the mock reports typed device loss during final output readback.
- Verified one CPU fallback render, one attempted readback, both stale cache entries invalidated and retired through the original owner, and no remaining native buffers.
- Test-only change; production behavior is unchanged. GPU fan-out remains disabled. Do not introduce desktop UI recovery state before a desktop shell/event loop exists.
- Next: inspect the remaining GPU execution/cache lifecycle for a distinct, demonstrable correctness gap; prioritize production behavior only when backed by a reproducible defect and regression test.

## Latest merged work — PR #66 automatic stale-cache retirement after GPU loss (2026-12-30)

- PR #66 squash-merged as `f04833195bdb614e9e8f93c6cdf940f6b0e115a4`.
- Exact-head Windows CI run `52767923657` passed on `3087385590e652f27bd6dc32c209c9bd3444af22`: formatting, isolated cached-cancellation regression, workspace tests, Clippy, GPU feature check and GPU feature tests.
- Fixed a production lifecycle gap: typed terminal device loss during GPU execution/readback now invalidates the failed generation-bound owner and clears stale executor cache entries before CPU fallback returns.
- Cleanup uses the original owner's retirement queue, polls it and retries deferred cache retirement once. Outstanding external pins, leases and submissions remain protected by the existing deferred-retirement mechanism.
- Dispatch-loss and final-readback-loss regressions now verify automatic cleanup by production code.
- GPU fan-out remains disabled. Do not introduce desktop UI recovery state before a desktop shell/event loop exists.
- PR #69 (`feat(raw): add typed DNG camera profile metadata extraction`) squash-merged as `9a5edccbd80e41b6cc71e84726a6a5f20dffb511`.
- Exact-head Windows CI #1578 / run `52783386404` passed on `631a28f72a1ecf8d06dee6d61e19d164f3a3aae4`: formatting, isolated cached cancellation regression, workspace tests, Clippy, GPU feature check and GPU feature tests.
- `newday_core::dng_profile::DngProfileMetadata` extracts DNG ColorMatrix1/2, CameraCalibration1/2, ForwardMatrix1/2, AnalogBalance, AsShotNeutral, BaselineExposure and CalibrationIlluminant1/2 from preserved typed tags. CameraCalibration uses square 3×3/4×4 shapes; ColorMatrix/ForwardMatrix accept 9/12 coefficients. This is metadata-only: no matrix composition, interpolation, tone mapping or camera-to-working-space transform is applied.
- Post-merge `main` CI run `52784630604` completed successfully on merge commit `9a5edccbd80e41b6cc71e84726a6a5f20dffb511`: formatting, isolated cached-cancellation regression, workspace tests, Clippy, GPU feature check and GPU feature tests all passed.
- PR #70 documentation synchronization squash-merged as `4e914743dc8cb5f2e56d1a96acf7b0dab027c46d`; documentation-only main CI run `52787838999` completed successfully with the documentation diff validator passing.
- Next: wire an authoritative ColorPlanes count from real RAW/DNG metadata and add real-camera reference-fixture assertions, then implement DNG-defined dual-illuminant interpolation and matrix composition against independently verified numeric fixtures. Keep GPU fan-out disabled.


## DNG profile dimension validation — PR #72 (merged)

- PR #72 merged as `840534b8b45a627c3ab7c2362a96edd3aa6f420d`; exact-head CI run `52788548004` passed the complete Rust/GPU matrix.
- Added `DngProfileMetadata::validate_color_planes(n)` as a separate validation gate because `ColorPlanes` belongs to the enclosing RAW/DNG metadata, not to an individual matrix payload.
- Checks all present ColorMatrix/ForwardMatrix arrays as 3×n, CameraCalibration as n×n, and AnalogBalance/AsShotNeutral as n-element vectors for n=3 or n=4.
- Unit tests cover consistent three-/four-plane profiles, cross-field dimension mismatch and invalid plane counts.
- The API does not infer ColorPlanes, parse ReductionMatrix, compose matrices, interpolate illuminants or change RAW/GPU execution.
- Next: wire an authoritative ColorPlanes count from real RAW/DNG metadata, validate on reference fixtures, then implement DNG transform math only with independently verified numeric fixtures. Post-merge `main` CI run `52799914807` remains in progress.


## Latest merged work — PR #75 DNG CFA plane-count source (2026-12-30)

- PR #75 (`feat(raw): derive DNG color planes from CFAPlaneColor`) squash-merged into `main` as `e6bc70b925623115a029c8efd742d055110e5155`.
- Exact-head Windows CI run `52800466471` passed formatting, isolated cached-cancellation regression, workspace tests, Clippy, GPU feature check and GPU feature tests on `8a8a66d342f7ca4748d27a1d3f5b5f19b55f875f`.
- Added `cfa_plane_color_count(dng_tags)`, which reads the BYTE element count of DNG `CFAPlaneColor` tag 50710 (the count is `ColorPlanes`). It returns `None` when absent and rejects wrong types, unsupported lengths and duplicates.
- No default is guessed: callers must establish DNG context before applying a DNG-defined default. Missing DNG tags must not be used to infer proprietary NEF color planes.
- This is metadata-only; no matrix composition, interpolation, demosaic, RAW sensor boundary or GPU behavior changed.
- Next: wire the helper into the DNG profile validation boundary and validate against real DNG fixtures. Keep NEF handling separate pending authoritative decoder metadata.

The Actions query returned no `push` workflow run for the merge commit, so only the exact-head PR CI is confirmed.


## Latest DNG profile work — PR #77 and #78 merged; PR #79 fixture retry open

### PR #77 — DNG-aware ColorPlanes integration (merged)

- PR #77 squash-merged as `3650ce92f630de57844cdd56ac678bbcbe34dca2`.
- Exact-head Windows CI run `52826086838` passed the full formatting, regression, workspace, Clippy and GPU feature matrix.

### PR #78 — Rawler DNG tag extraction correction (merged)

- PR #78 squash-merged into `main` as `ef50baa45acc348925d306c691fd50c05aa2b46c`.
- Exact-head Windows Rust/GPU run `52832439262` passed formatting, isolated cached-cancellation regression, 182 workspace tests, Clippy, GPU feature check and GPU feature tests.
- Real CC0 Ricoh GR III DNG fixture run `52832439324` passed: 6112×4064, CFA present, optional CFAPlaneColor absent, default ColorPlanes=3, eight extracted tags, ColorMatrix1/2 each nine coefficients, illuminants 17/21.
- The adapter reads the DNG TIFF IFD tree through Rawler's public `GenericTiffReader`, requires root DNGVersion, extracts the bounded profile/plane tag set, and retains any additional decoder-provided tags not in that set. TIFF values preserve their typed representation. No matrix composition/interpolation, demosaic, RAW sensor boundary or GPU execution behavior changed.

### PR #79 — RAW fixture download retry (open)

- PR: https://github.com/stmastering/NewDay/pull/79
- Branch: `fix/raw-fixture-download-retries-v1`.
- Current PR head before final docs sync: `9d0cf60c8f2f0202ce5d7ad698d99873d6ec905f`.
- The post-merge main-push Rust CI is still running. The combined fixture workflow failed before decode because raw.pixls.us timed out while downloading the first D850 NEF (`Invoke-WebRequest` connection timeout). No RAW decoder test ran in that job.
- PR #79 adds five bounded download attempts with exponential backoff, a 120-second request timeout, a User-Agent and partial-file cleanup to both the combined D850+DNG validator and focused DNG validator.
- The combined D850 NEF + Ricoh DNG workflow remains available through scheduled/manual dispatch. It no longer gates every code PR or main push because raw.pixls.us remained unreachable across all five retry attempts. The focused DNG workflow remains manual.
- Exact-head Rust CI is green. The combined fixture workflow is blocked only by raw.pixls.us host unavailability and is not a PR merge gate; retain scheduled/manual validation and retry when the host recovers.

### Next steps

1. Poll PR #79 exact-head Rust CI and combined D850 NEF + Ricoh DNG fixture workflow.
2. If download retries still fail, distinguish source-host availability from decoder errors; do not report a network timeout as a RAW decoding regression.
3. After PR #79 merge, verify main-push Rust CI and the combined fixture workflow; record their exact results in documentation.
4. Next technical phase: implement DNG matrix composition/interpolation from the DNG specification with independent numeric fixtures, including inverse-CCT illuminant interpolation, CameraCalibration signature matching, ForwardMatrix/ReductionMatrix handling and 4-plane cases. Keep GPU fan-out disabled until CPU correctness and parity are established.


## Verified continuation snapshot — 2026-12-31 (PR #79 merged)

- PR #79 (RAW fixture download reliability) was squash-merged as `29b75cb72f4b850566781119c44f9141a3c8f4d9`.
- Post-merge Windows CI run `52932622154` completed successfully on `main`: formatting, isolated cached-cancellation regression, workspace tests, Clippy, GPU feature check and GPU feature tests all passed.
- The D850 + Ricoh DNG combined external-fixture workflow is scheduled/manual because `raw.pixls.us` timed out during download; this is not a decoder failure and does not establish a successful D850 fixture rerun.
- Upstream-first DNG color evaluation: `rawcolor 0.1.1` is MIT OR Apache-2.0, Rust 1.75, dependency-free and provides 3×3 ColorMatrix/CameraCalibration/ForwardMatrix dual-illuminant handling and white-balance solving. It does not cover 4-plane matrices or DNG ReductionMatrix, and its optional ForwardMatrix interpolation currently requires both illuminant slots. It is a candidate for a guarded 3-plane adapter, not a complete DNG implementation.
- Rawler/DNGLab remains the preferred upstream for DNG parsing and broader RAW integration (LGPL-2.1). Reuse exact public APIs where possible; avoid copying internal implementation without a specific need.
- Superseded by the current continuation below: the guarded three-plane ColorMatrix/AnalogBalance adapter is now implemented; ForwardMatrix, CameraCalibration and four-plane handling remain explicitly gated.


## Current continuation — guarded DNG color adapter (2026-12-31)

- Working branch: `work/rawcolor-three-plane-adapter-v1`, based on main after PR #80.
- Added optional `dng-color` feature and upstream `rawcolor = 0.1.1` dependency; default builds remain unchanged.
- Added `dng_color_adapter::build_rawcolor_profile` for three-plane DNG ColorMatrix1/2, CalibrationIlluminant1/2 and AnalogBalance.
- Profiles containing ForwardMatrix are rejected until the complete DNG white-balance transform is independently validated. Unsupported illuminants and four-plane profiles fail explicitly.
- CameraCalibration is deliberately rejected until CameraCalibrationSignature matching is implemented. ReductionMatrix is not yet supported.
- Unit tests and a real-fixture adapter assertion are authored. Windows CI run #1759 (`52936656506`) passed on code head `df64b454ccfde112c2c6523b0b216bcb49e369ee`; current exact head `28dea984295f873811735ee10a735b437b768c47` also has successful PR/push checks. Manual DNG fixture run #17 (`52942039831`) passed on this exact head: Ricoh GR III decoded as 6112×4064 with three color planes, and the adapter returned finite coefficients. Independent Adobe DNG SDK numerical parity remains outstanding; do not claim that the fixture smoke test establishes it.
- Next: verify CI compile/test results; add DNG SDK parity tests and a real fixture reference. Then implement the complete ForwardMatrix path, signature-aware CameraCalibration and a general 3×N/N×N matrix path for 4-plane profiles and ReductionMatrix. Keep GPU fan-out disabled.


## Target camera policy — 2026-12-31

- Product target is **Canon, Nikon and Sony only**. Prioritize native formats: Canon CR2/CR3 (legacy CRW only if feasible), Nikon NEF/NRW, Sony ARW/SR2/SRF.
- Compatibility must be stated per camera model and RAW encoding/compression mode, backed by pinned real-file fixtures. Do not infer support for every model in a brand from one fixture.
- Ricoh GR III DNG is a generic DNG container/profile-parser smoke test only. It is not a target device and must not be treated as proof of Canon/Nikon/Sony support or color accuracy.
- Separate three test layers: (1) native RAW container/sensor decode per target camera; (2) DNG metadata/profile parser tests; (3) independent camera-color numerical parity against a trusted reference. DNG smoke success is not a substitute for layers 1 or 3.
- Next: add CC0 native fixtures for Canon CR2/CR3, Nikon NEF/NRW and Sony ARW, preserving fixture manifests and SHA-256 outside Git history. Keep external downloads in scheduled/manual fixture workflows, not the mandatory PR CI gate; network-host outages must not fail ordinary code CI.


## Native Canon/Nikon/Sony RAW fixture progress — 2026-12-31

- Added ignored integration test decodes_public_canon_nikon_sony_native_raw_fixtures in crates/newday-core/tests/rawler_fixtures.rs.
- Added scripts/validate-target-camera-fixtures.ps1: downloads five pinned CC0 release assets and verifies SHA-256 before invoking the test: Canon EOS R CR3, Canon 5D Mark IV CR2, Canon EOS D60 CRW, Nikon Z6III NEF and Sony a7 III ARW.
- Split the Nikon D850 corpus from the generic Ricoh GR III DNG test. validate-d850-fixtures.ps1 now tests Nikon native NEF samples only; validate-dng-fixture.ps1 remains a generic DNG parser/profile smoke test and is not target-camera coverage.
- External fixture downloads remain manual/opt-in, not mandatory PR CI. Next action is to run the five-file Windows fixture suite and fix any Rawler decoder failures individually before claiming compatibility.


## Current continuation — DNG scalar parity failure (2026-12-31)

- Working branch: `work/rawcolor-three-plane-adapter-v1`; PR #81 remains open against `main`. Do not merge yet.
- Exact-head Rust CI for commit `3034a5a9cd600729c91d62e5f125f59696da20cb` passed both push run #1806 (`52968532124`) and PR run #1807 (`52968540859`). Formatting, workspace tests, Clippy and GPU checks passed.
- Manual DNG workflow #17 (`52942039831`) passed on earlier commit `28dea984`, but only asserted successful decode/profile extraction and finite matrix coefficients. It was not a numerical parity test.
- Manual DNG workflow #19 (`52949928603`) on commit `80899576` decoded the CC0 Ricoh GR III DNG and parsed both ColorMatrices and illuminants 17/21, but the independent scalar assertion at 5000 K failed at [0][0]: actual 0.6258625671863056 vs expected 0.6259451518811678 (Δ ≈ 8.26e-5). The fixture test is therefore currently red at the numerical acceptance layer despite green ordinary CI.
- Next: instrument the fixture test to print both matrices, AnalogBalance, illuminant CCT values, rawcolor's sorted primary/secondary illuminants and interpolation weights; independently verify the DNG reference formula and matrix ordering. Fix the actual cause, not the tolerance. Then rerun the manual DNG fixture workflow on the exact current head.
- Native Canon/Nikon/Sony fixture test remains opt-in/ignored and has not yet been executed. Keep target-camera claims gated on per-file Windows fixture results.
- GPU pipeline is unaffected; no DNG color kernel, GPU dispatch or fan-out has been enabled.


## Current continuation — DNG scalar fixture gate passed (2026-12-31)

- Working branch: `work/rawcolor-three-plane-adapter-v1`; PR #81 remains open against `main`. Do not merge until the remaining independent-reference and target-camera gates are assessed.
- Added a branch-push trigger to the isolated `.github/workflows/dng-fixtures.yml` workflow. It still supports manual dispatch; external DNG downloads do not enter required PR CI.
- Exact DNG fixture workflow #52974381526 passed on commit `d9677b317d76fc4de734bfbf7957665766128964`. The real CC0 Ricoh GR III DNG decoded as 6112×4064 CFA, three color planes, both 3×3 ColorMatrices, illuminants 17/21. The corrected scalar reciprocal-CCT interpolation and AnalogBalance assertion passed at absolute tolerance `1e-10`.
- This supersedes the earlier failing fixture assertion in run #52949928603. The earlier expected value used nominal illuminant Kelvin labels; the corrected reference uses CCT derived from each illuminant's chromaticity.
- This is fixture-level scalar parity against the independently written formula, not a comparison to Adobe DNG SDK output. Do not describe the adapter as fully DNG-spec validated yet.
- Ordinary Rust CI run #52974381479 was still in progress at the time of this handoff; poll it to completion.
- Native Canon EOS R CR3, Canon 5D Mark IV CR2, Canon D60 CRW, Nikon Z6III NEF and Sony a7 III ARW fixture test remains opt-in and not yet executed.
- ForwardMatrix, CameraCalibrationSignature matching, ReductionMatrix and four-plane profiles remain explicitly gated/unsupported.
- GPU pipeline is unaffected; no DNG color GPU kernel or fan-out is enabled.
- Next: confirm ordinary CI; enable the isolated target-camera fixture workflow on branch pushes and execute all five pinned fixtures; then obtain independent Adobe DNG SDK reference output before any merge decision.


## Current continuation — target RAW fixture suite passed (2026-12-31)

- Current working branch: `work/rawcolor-three-plane-adapter-v1`; PR #81 remains open and unmerged.
- Corrected the Nikon Z6III expected model token to match Rawler's actual metadata identifier `NIKON Z6_3` (normalized `z63`). This was a fixture assertion mismatch; the decoder successfully decoded the NEF.
- Windows workflow #52975105406 passed all five pinned CC0 samples on test code commit `d4de812c2629b6b4b5d2bb9175ca6f02d2db56de`:
  - Canon EOS R CR3 — 6888×4546
  - Canon 5D Mark IV CR2 — 6880×4544
  - Canon EOS D60 CRW — 3152×2068
  - Nikon Z6III NEF (Rawler reports `NIKON Z6_3`) — 6064×4040
  - Sony a7 III ARW (`ILCE-7M3`) — 6048×4024
- All five pinned asset SHA-256 checks passed; the integration test verified decoded dimensions, single-channel CFA, sample count/variation and finite normalized samples. This proves these five exact fixture files decode; it does not prove every model or compression mode for the brands.
- The corrected DNG scalar fixture workflow also passed on the updated code commit: run #52975105413. Ricoh GR III DNG profile extraction and scalar reciprocal-CCT/AnalogBalance assertion passed.
- Full required Rust CI run #52975105410 was still in progress at the time of this update; poll it to completion before treating the branch as fully green.
- The DNG adapter remains deliberately limited to three-plane ColorMatrix/AnalogBalance profiles. Adobe DNG SDK numerical parity, ForwardMatrix, CameraCalibrationSignature matching, ReductionMatrix and four-plane profiles remain open validation/implementation gates.
- No GPU color kernel or fan-out is enabled; this work remains CPU-side.
- Next: confirm exact-head required Rust/GPU CI, then continue with an independent Adobe DNG SDK reference fixture. Do not merge PR #81 until the remaining color-transform acceptance criteria are satisfied.


## Exact-head CI confirmation — 2026-12-31

- Full required Windows Rust/GPU CI passed on the exact code/test commit `d4de812c2629b6b4b5d2bb9175ca6f02d2db56de`: push run #1829 / `52975105410`, including formatting, isolated regression, workspace tests, Clippy, GPU feature check and GPU feature tests.
- The documentation-only follow-up head `e6d50cbec3b7c9463e318ccbf0997db75ef84dbc` passed both push CI #1834 / `52975547777` and PR CI #1835 / `52975558733`; documentation diff validation passed.
- PR #81 is still open, unmerged and mergeable. Base is `main`; branch compare reports no commits behind main. Do not merge yet: independent Adobe DNG SDK numerical reference comparison remains outstanding.


## Current continuation — Adobe DNG SDK source-derived scalar parity (2026-12-31)

- Current branch: `work/rawcolor-three-plane-adapter-v1`; PR #81 remains open and unmerged.
- Root cause of the earlier color-matrix discrepancy: rawcolor's built-in illuminant CCTs are derived from chromaticity, whereas Adobe DNG SDK maps CalibrationIlluminant tags to nominal calibration temperatures. Adobe also normalizes ColorMatrix values against PCS D50 and rounds them to four decimals.
- Adapter fix: map supported DNG illuminant codes to Adobe SDK nominal temperatures, represent those temperatures as Planckian chromaticities for rawcolor interpolation, and apply the DNG SDK D50 scale guard plus four-decimal ColorMatrix rounding before profile construction.
- Independent fixture reference: test code independently applies the same source-derived temperature mapping, D50 matrix normalization and reciprocal-CCT interpolation. It does not call the production normalizer for its expected values.
- Real Ricoh GR III DNG workflow #34 / `52979353656` passed on code/test commit `2996004f67418f1bad07048ecc46a1bddc13dff1`. At 5000 K all nine coefficients matched the source-derived Adobe SDK scalar reference; maximum observed absolute delta was approximately `3.85e-14`.
- All five pinned native Canon/Nikon/Sony fixtures passed on the same code/test commit: workflow #15 / `52979353599`.
- Full Windows Rust/GPU CI passed on the same code/test commit: workflow #1864 / `52979353648` (formatting, isolated regression, workspace tests, Clippy, GPU feature check and GPU feature tests).
- The documentation updates following this code commit are on newer docs-only commits and must receive their own push/PR CI confirmation.
- Scope remains limited: three-plane ColorMatrix/AnalogBalance profiles without ForwardMatrix or CameraCalibration. ReductionMatrix and four-plane profiles are not implemented. An actual Adobe DNG SDK binary end-to-end output comparison remains outstanding.
- GPU pipeline remains unaffected; no camera-color GPU kernel or fan-out is enabled.
- Do not merge PR #81 until the actual SDK output check and remaining profile gates are reviewed.


## Final documentation/PR CI confirmation — 2026-12-31

- Latest documentation head before this handoff update: `044e3d0f3fec8115733f26e7c30a97087e298a07`.
- Push CI #1876 / `52980144139` passed documentation-diff validation on that head.
- PR CI #1880 / `52980156479` passed formatting, isolated regression, workspace tests, Clippy, GPU feature check and GPU feature tests on that same head.
- Documentation now also records Adobe DNG SDK reference-only provenance in `docs/THIRD_PARTY.md` and the implementation/results in `docs/CHANGELOG.md`.
- PR #81 remains open, unmerged, base `main`; no changes were made to `main`. The branch is mergeable at the GitHub API level, but do not merge until the actual Adobe DNG SDK binary end-to-end comparison is completed.


## Final handoff-head CI — 2026-12-31

- This handoff update is on branch head `a7a7c64d5a4fe69d0387cfd8f048328144a82c73`.
- Push documentation validation passed: run #1882 / `52980807407`.
- PR Windows Rust/GPU CI passed on the same head: run #1883 / `52980814724`; formatting, isolated regression, workspace tests, Clippy, GPU feature check and GPU feature tests all succeeded.
- Code/test acceptance remains anchored to commit `2996004f67418f1bad07048ecc46a1bddc13dff1`, where the DNG source-derived scalar comparison, all five native RAW fixtures and full required Rust/GPU CI passed.


## Current continuation — official Adobe DNG SDK binary reference (2026-12-31)

- Working branch: `work/rawcolor-three-plane-adapter-v1`; PR #81 remains open, unmerged, and based on `main`. Do not merge yet.
- Added `.github/workflows/adobe-dng-sdk-audit.yml` to acquire the official Adobe DNG SDK, verify the archive and DNG fixture hashes, inspect the shipped license/build instructions, and build/run the SDK validator in a Windows runner. The workflow never uploads the SDK archive, SDK source/binaries, or rendered TIFF; only a short-lived text audit and validator log are eligible for artifact upload.
- Official SDK archive: `https://download.adobe.com/pub/adobe/dng/dng_sdk_1_7_1_2835_20261208.zip`; version 1.7.1 build 2835 (2026-12-08), 80,563,058 bytes, SHA-256 `4bd01a0346ab1cd41f971e644b94a94e4119311a7a7dea5568e3a258526294f3`.
- The same pinned CC0 Ricoh GR III DNG fixture passed SHA-256 verification: `05513ee72f7cac4165534c9f64995412084f414a033c80c473c79fd94154292e`.
- Adobe's shipped `LICENSE.txt` grants a non-exclusive, worldwide, royalty-free license to use and prepare derivative works subject to retaining notices; commercial product distribution carries an indemnification clause. `DNG_ReadMe.txt` specifies the Windows `Validate Release` configuration and Visual Studio 2022 + optional Clang tools.
- Acquisition/license audit passed: run `52987655817`. An earlier attempt failed because the Adobe short URL returned Access Denied; using the official versioned download.adobe.com archive URL succeeded.
- First build attempt failed because MSBuild was not on PATH. The workflow now configures MSBuild using `microsoft/setup-msbuild@v2` and selects Adobe's documented `Validate Release` configuration. Current build-and-render run: `52987973697`, still in progress at the time of this handoff.
- No Adobe SDK source/binary has been added to the NewDay repository. No SDK binary execution or end-to-end numeric parity is yet claimed.
- Existing code/test result remains: source-derived scalar parity on the Ricoh fixture with max coefficient delta approximately `3.85e-14`, five pinned native Canon/Nikon/Sony fixtures passed, and full Rust/GPU CI passed on code/test commit `2996004f67418f1bad07048ecc46a1bddc13dff1`.
- Next: finish official SDK validator build and run; create a temporary SDK-backed matrix probe using the parsed DNG profile, nominal calibration temperatures and AnalogBalance; compare all nine matrix coefficients at 5000 K; update this handoff and all relevant docs with exact results. Keep ForwardMatrix, CameraCalibration, ReductionMatrix and four-plane profiles gated. GPU behavior remains unchanged.


### Latest Adobe SDK validator build correction (2026-12-31)

- Windows SDK acquisition, fixture hash verification and license audit continue to pass.
- The separate JXL dependency build passed in run `52988804293`. The validator then failed with MSB8013 because its three explicit JXL references inherited the validator's `Validate Release|x64` configuration; those JXL projects only provide `Release|x64`. This was a build-configuration mismatch, not a NewDay adapter failure.
- Corrected workflow commit: `d6880b424ee1a7c99b97045eafee8237e2c17340`. It modifies only the temporary extracted copy of `dng_validate.vcxproj`, adding `SetConfiguration=Release` and `SetPlatform=x64` metadata to its JXL project references before building. The official SDK archive is not modified in the repository.
- Corrected audit run `52991644341` and Rust CI run `52991644320` were queued at the time of this update.
- Next: verify validator build and fixture render; then implement a temporary matrix probe or SDK-backed helper to emit the SDK's effective three-plane matrix at 5000 K. Keep PR #81 unmerged until actual SDK binary coefficient parity is established.


## Continuation update — Adobe SDK matrix probe harness (2026-12-31)

- Working branch remains `work/rawcolor-three-plane-adapter-v1`; PR #81 remains open/unmerged. Do not merge; `main` is unchanged.
- Added `scripts/patch-adobe-dng-sdk-probe.ps1`. It modifies only the temporary SDK extraction on the Windows runner and emits Adobe-parsed ColorMatrix1/2 coefficients, CalibrationIlluminant codes, Adobe calibration temperatures, and AnalogBalance values after `negative->PostParse`.
- Current validator build retains official Adobe JXL support. JXL dependencies are built from the archive's own solution using Release and mapped to Release on the validator's ProjectReference items. The SDK-bundled zlib C sources are compiled into the temporary validator target to resolve DNG compressed-tile support.
- XMP is disabled only for this color-profile fixture: the temporary project excludes `dng_xmp.cpp` and `dng_xmp_sdk.cpp`, defines `qDNGUseXMP=0`, and removes XMP static-library link inputs. This avoids treating XMP as a dependency of ColorMatrix parsing.
- Prior build attempts identified and recorded: MSB8013 when JXL references inherited `Validate Release`; missing XMP static libraries; Visual Studio 17 generator absent on the runner (VS18 is installed); bundled XMP CMake shared-config layout mismatch; and unresolved JXL/zlib symbols when both optional features were disabled. The current workflow addresses those findings rather than claiming success.
- Current audit run: `52993631358`, head `a8649a1a6c234bb57e29ab546b75fbaeb99d896f`. At handoff time, the official JXL dependency build was still running.
- Next: complete JXL build, build the instrumented official validator, run it against the pinned Ricoh DNG, inspect emitted matrix/temperature/AnalogBalance records, calculate the SDK reciprocal-CCT interpolation at 5000 K and compare all nine coefficients against NewDay. Keep the actual Adobe SDK binary parity gate open until exact output is obtained.
- Existing already-passed independent checks remain: source-derived scalar parity (~`3.85e-14` max delta), five pinned native RAW fixtures, and Rust/GPU CI on the previously recorded code/test commit. Current Rust CI for this branch is running separately.


## Adobe DNG SDK build harness — latest continuation (2026-12-31)

- Current branch head: `3ec86b0d6bbf3671af34b388b319b463c87dae2f`; PR #81 open/unmerged. Base `main` remains `db1de6485340783db3d490a7c815e54fac289c52`; do not merge.
- Official Adobe DNG SDK archive and pinned CC0 DNG fixture acquisition/hash checks continue to pass.
- The previous validator build failed because `qDNGUseXMP=0` removed metadata APIs still referenced by Adobe's `dng_jxl.cpp`. Reverted that temporary XMP-disabled approach.
- New harness builds the bundled Adobe XMPCore and XMPFiles static libraries first, with `/p:PlatformToolset=v143` to retarget legacy project metadata to the installed VS2022 toolchain. This XMP build has passed in run `53000672195`.
- The same workflow then builds the bundled JPEG XL dependencies in `Release|x64`, maps their references from the validator configuration, builds `dng_validate`, and runs the validator with a temporary matrix probe inserted into the ephemeral SDK source tree.
- Latest audit run `53000672195`: currently compiling JPEG XL dependencies; validator build and execution are pending. No Adobe SDK binary parity claim yet.
- Rust CI for head `3ec86b0d6bbf3671af34b388b319b463c87dae2f` is running as `53000679369`; formatting and the isolated cancellation regression have passed, workspace tests are running.
- Previous SDK harness attempts failed on configuration/build-only issues: VS2010 v100 legacy project toolset, JXL project configuration mapping, and XMP disabled while JXL remained enabled. These are isolated harness failures, not NewDay application test failures.
- Once the SDK validator emits profile records, compare ColorMatrix1/2, nominal calibration temperatures and AnalogBalance against the independent NewDay scalar reference at 5000 K. Keep PR #81 unmerged until the comparison and exact-head Rust/GPU CI pass.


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


## Post-merge handoff — PR #81 DNG adapter (2026-12-31)

- PR #81 merged into `main` by squash: `16235974221bf86e192e591177b31226ff082faa`.
- The merged change adds optional `dng-color` using `rawcolor 0.1.1`, limited to validated three-plane ColorMatrix1/2, dual-illuminant interpolation and AnalogBalance.
- Adobe DNG SDK 1.7.1 build 2835 binary parity passed in isolated Windows run `53007354789`: NewDay's independent reference and Adobe's internal `FindXYZtoCamera` output match across all nine coefficients at 5000 K; max absolute delta `2.22e-16`.
- Five pinned native CC0 fixtures passed: Canon EOS R CR3, Canon EOS 5D Mark IV CR2, Canon EOS D60 CRW, Nikon Z6III NEF and Sony a7 III ARW. These exact samples do not establish universal camera/format coverage.
- Exact-head Rust core CI passed on PR head `7ce854a02dec44bbeff92963f60b75a9c88390c2` (run `53007667642`). Post-merge main CI run `53010839046` was still running when this entry was written; recheck before claiming post-merge success.
- Adobe SDK source/binaries were not committed, linked or redistributed. The adapter is CPU-only; GPU shaders, dispatch, cache and residency are unchanged.
- Remaining DNG work: full ForwardMatrix/CameraCalibrationSignature semantics, ReductionMatrix, four-plane profiles, additional DNG profile tables and end-to-end camera characterization. Keep unsupported profiles rejected rather than approximated.
- Next engineering priority remains GPU runtime safety: executable multi-branch CPU/GPU parity and last-consumer resource retention, then complete VRAM accounting/eviction and native device-loss recovery. Do not enable fan-out before those gates pass.


## GPU multi-branch planning follow-up — 2026-12-31

- Working branch: `work/gpu-multibranch-lifetime-plan-v1`.
- Added `gpu_fan_out_plan_retains_shared_intermediate_through_both_gpu_consumers` in `crates/newday-core/src/gpu_graph.rs`.
- It models source → shared exposure → two GPU exposure branches → CPU two-input join and checks the shared resource remains live through the later branch, one upload is planned, and both branch outputs cross the CPU boundary explicitly.
- This is planner/lifetime regression coverage only. `GpuLinearChainExecutor` remains strict single-source unary execution; no runtime fan-out or multi-input GPU dispatch was added.
- Next: build a branch-aware executor with explicit ownership per branch, preserve cache pins and submission leases through the last consumer, and validate CPU/GPU parity before enabling fan-out.


## Core readiness audit handoff — 2026-12-31

- Audit branch: `work/core-readiness-audit-v1`.
- Added `docs/CORE_READINESS_AUDIT.md` from current `main` (`7f5d38a`). It inventories the actual core, compares Lightroom Classic, RawTherapee and RapidRAW, and defines measurable gates for first usable alpha.
- Current verdict: early engine alpha / research-grade foundations. Do not call it a usable RAW-development core yet: there is no proven end-to-end native RAW → correctly color-managed rendered output path, and no complete raster writer/document/catalog/UI.
- Highest priority: implement and test the CPU end-to-end RAW develop path on pinned Canon/Nikon/Sony fixtures, with intermediate golden tests. Then add tagged raster output and preview tiers; harden and measure the already-integrated CPU graph-tile executor (rather than reimplementing it); validate camera color; only then expand GPU execution where measured useful.
- Keep current GPU unary path; do not make GPU fan-out a product milestone. Planner test PR #83 is not runtime fan-out.
- No code/runtime changes in this audit branch. `main` remains untouched pending review/CI.


## Documentation audit correction — 2026-12-31 (PR #84 follow-up)

- Re-audited the complete `docs/` tree and README against the current Rust source tree and the existing PR #84 branch.
- Corrected stale statements that described CPU graph-tile scheduling as missing. `CpuScheduler`, cooperative task cancellation, ROI-aware `GraphTileExecutor`, bounded CPU tile cache and tile-vs-full-frame regression coverage are already implemented. Do not recreate or re-port this subsystem.
- `ImageExecutor` remains a separate operation-level CPU/GPU bridge; `GraphTileExecutor` currently evaluates graph nodes on CPU. The strict unary GPU path is implemented, but general graph-wide GPU execution/fan-out is not.
- Current product gaps remain: end-to-end RAW decode → demosaic → white balance/camera characterization → scene-linear working image → tone/output transform → tagged raster export; complete DCP profile semantics; preview/export orchestration; non-destructive document/history; catalog; Windows UI and packaging.
- Next work should map and connect existing modules into the end-to-end CPU RAW develop path with intermediate golden fixtures, not reimplement existing parser/decoder/demosaic/scheduler/graph/GPU-lifetime foundations.
- This audit changes documentation only. `main` remains untouched; PR #84 must receive fresh exact-head CI after these documentation commits.


## Current continuation snapshot — PR #85 (2026-12-31; supersedes earlier snapshots)

- PR #84 (core readiness audit and documentation reconciliation) has been merged into `main`; its docs now correctly mark the CPU scheduler, ROI-aware `GraphTileExecutor`, bounded CPU tile cache and cooperative cancellation as implemented.
- Current development branch: `work/raw-develop-pipeline-foundation-v1`; PR #85: https://github.com/stmastering/NewDay/pull/85.
- Added feature-gated `raw_develop` module and `raw-develop` Cargo feature. It composes Rawler DNG decode, typed DNG metadata, the guarded three-plane DNG profile adapter, As Shot or CCT/Duv white balance, pre-demosaic CFA gains, Bilinear/MHC/optional RCD demosaic, camera-to-working-space matrix and scene-linear exposure.
- The output is unclipped scene-linear RGB in linear sRGB, Rec.2020 or ProPhoto primaries. It intentionally does not apply display tone mapping, orientation/crop, raster output or ICC embedding.
- This is a DNG-only first vertical slice. Native proprietary Canon/Nikon/Sony RAW characterization and end-to-end golden image-quality fixtures remain the next major RAW task; do not claim the full RAW engine is complete.
- Exact-head push CI run `53019429092` passed formatting, isolated cancellation regression, workspace/all-target/all-feature tests, Clippy, GPU feature check and GPU feature tests on head `a26d3ab431ef7a3f73f9384052e12169d432701a` before the documentation-only follow-up commits.
- Next: finish the docs sync in this PR, rerun exact-head CI, then merge only if the final PR head remains green. After merge, continue with native Canon/Nikon/Sony camera characterization and golden-stage RAW tests.

## Native RAW color validation gate (2027-01-02)

- Added `docs/NATIVE_RAW_COLOR_VALIDATION.md` to distinguish decoder metadata agreement from validated colorimetric rendering.
- The current five-file Rawler/LibRaw comparison is metadata-only: no LibRaw demosaic, color conversion or image rendering is run. The ~4e-8 D65 matrix agreement is not evidence that the DNG ColorMatrix interpretation is correct for native camera-database entries.
- The native adapter currently reuses DNG ColorMatrix normalization and ColorMatrix-only inverse/CAT processing for Rawler camera-database matrices. This remains an explicit validation risk pending independently sourced neutral/chart RAWs and per-stage golden tests.
- Do not claim accurate or universal Canon/Nikon/Sony color rendering. Current 128x128 crop smoke fixtures prove finite pipeline wiring only.
- Next gate: document matrix field semantics and direction; source licensed neutral/chart RAWs; compare Rawler/LibRaw `cam_xyz`, `rgb_cam`, `ccm`, WB and sensor metadata; add full-resolution per-stage and patch Delta E regressions; revisit use of DNG normalization if provenance does not support it.

## Next step — native RAW geometry (2027-01-02)

The five-camera profile adapter remains opt-in and experimental. The next code increment is a separate geometry module consuming existing RawMetadata fields after demosaic: ActiveArea, DNG/decoder crop, masked optical-black areas and all eight EXIF orientation states. Preserve source sensor coordinates and return an output-to-sensor mapping for ROI/cache/export. Do not crop before demosaic because CFA phase and the kernel halo depend on full sensor coordinates. Tests and exact stage order are in `docs/RAW_PIPELINE.md`. Current native RAW output is still a scene-linear smoke path, not a fully framed/display-rendered image. Raster encode/write and output ICC embedding remain absent.

## Next step — native RAW geometry (2027-01-02)

The five-camera profile adapter remains opt-in and experimental. The next code increment is a separate geometry module consuming existing RawMetadata fields after demosaic: ActiveArea, DNG/decoder crop, masked optical-black areas and all eight EXIF orientation states. Preserve source sensor coordinates and return an output-to-sensor mapping for ROI/cache/export. Do not crop before demosaic because CFA phase and the kernel halo depend on full sensor coordinates. Tests and exact stage order are in `docs/RAW_PIPELINE.md`. Current native RAW output is still a scene-linear smoke path, not a fully framed/display-rendered image. Raster encode/write and output ICC embedding remain absent.

## Next engineering step — native RAW geometry (2027-01-02)

The profile branch remains an experimental scene-linear RAW pipeline. The next runtime increment is a separate geometry module consuming existing RawMetadata fields after demosaic: ActiveArea, DNG DefaultCrop/decoder RecommendedCrop, masked optical-black areas and all eight EXIF orientation states. Preserve source sensor coordinates and return an output-to-sensor mapping for ROI/cache/export. Do not crop before demosaic because CFA phase and kernel halos depend on sensor coordinates. Tests and exact ordering are documented at the end of `docs/RAW_PIPELINE.md`. Raster encode/write and output ICC embedding remain absent.

## Latest progress — DNG crop precision guard (2027-01-02)

- Full Rust core CI and the Windows target-camera fixture workflow both passed on the preceding branch head; see runs `53308538049` and `53308538070`.
- Audited pinned Rawler 0.8.0 source at `ae01bcb2d0f8a74f9dfbb9f7b5c7e315c8e668b7`. Its DNG crop path uses `Rational -> usize` via `f32` then integer cast; fractional values truncate (3/2 → 1). Zero denominator values can yield misleading integer casts.
- NewDay now rejects fractional, malformed, incomplete, zero-denominator and unresolved/out-of-bounds DNG crop metadata before applying integer-pixel geometry. Integral SHORT/LONG/RATIONAL pairs remain accepted. RawSpeed independently rejects fractional and zero-denominator crop rationals, supporting this fail-closed policy. Tests pin both dependency behavior and NewDay's fail-closed guard.
- This does not implement fractional/sub-pixel crop. That requires an explicit pixel-edge and resampling contract, plus independent fixtures. Keep PR #92 open until CI for the new guard passes.
- Current branch: `work/native-raw-geometry-v1`. Do not merge based on the earlier green runs; they predate this change. Re-run Rust/GPU CI and target-camera fixtures on the new head.


## Latest code increment — overflow-safe RAW mask query (2027-01-02)

- Branch: `work/native-raw-geometry-v1`.
- Added `fix(raw): make public mask validity queries overflow-safe` (`9c400e1c6ea114da524f615cf22a94ed934c10c1`).
- `RawGeometryTransform::is_output_pixel_valid` now widens rectangle edge arithmetic to `u64`; the public transform can be constructed outside the metadata resolver, so malformed `u32::MAX` edges must not overflow.
- Added regression coverage for malformed mask rectangles and output bounds.
- Documentation synchronized in `RAW_PIPELINE.md`, `CORE_READINESS_AUDIT.md`, `ROADMAP.md`, `CHANGELOG.md` and this handoff.
- Next: verify exact-head Rust/GPU CI, then continue production graph-builder integration and downstream validity-consumer audit. PR #92 remains open; do not merge while the remaining correctness gates are open.


## Authoritative continuation state — 2027-01-02 (PR #92 merged)

- Repository: `stmastering/NewDay`; `main` now points to squash merge `133f81d8c86f492504e6882db1084a87c1ae8938` (PR #92).
- PR #92 merged after exact-head Rust/GPU workflow `53340550823` passed all steps, including workspace tests, Clippy and GPU feature checks/tests; Canon/Nikon/Sony fixture workflow `53340550785` passed.
- CPU RAW validity propagation is merged: developed RAW images expose an output validity plane; `DevelopedRawTileSource` transfers it to CPU tiles; CPU ROI crops/cache serialization preserve it; graph outputs intersect upstream validity; neighborhood consumers have a validity-aware sampling API.
- GPU masked input remains intentionally fail-closed. Current GPU resident allocations and resident cache carry RGBA only; do not enable masked input on GPU until a separate validity resource is transported through upload, dispatch, cache, readback and lifetime management.
- The repository currently has no desktop application crate or production graph builder. Therefore do not describe the RAW source adapter as wired into a desktop UI. The next product milestone remains the application shell after core validity and color contracts are sufficiently stable.
- Active branch: `work/gpu-validity-plane-v1`, created from the merged `main`. Next task: implement GPU validity-plane transport while retaining the current safe fail-closed behavior until complete.
- Native RAW neutral/chart color validation remains open; five camera fixtures currently validate decode/metadata geometry, not independent colorimetric accuracy.

## GPU validity-plane transport — first implementation slice (2027-01-02)

- Active branch: `work/gpu-validity-plane-v1`.
- Added `crates/newday-core/src/gpu_validity.rs` and exported `gpu_validity` from the crate root.
- `GpuValidityPlane` encodes one boolean per pixel as a separate tightly packed R32Float plane with canonical 0.0/1.0 values. It supports bounds-safe queries, backend upload, and strict readback validation. It does not reuse alpha.
- The current wgpu backend's generic buffer allocation/upload/readback path accepts this R32Float layout. The existing exposure kernel remains restricted to RGBA32F.
- Important limitation: this is only the low-level transport contract. Resident tile/output ownership, allocation-budget accounting for paired resources, cache identity and snapshot serialization, dispatch propagation, and retirement/submission lifetime integration are not complete. Do not remove GPU masked-input fail-closed checks.
- Next implementation: add an owned paired resident-resource abstraction for RGBA + validity, with combined leases/retirement and aggregate byte accounting; then thread it through resident outputs, cache and readback. Avoid expanding the scope into multi-branch GPU graph execution.
