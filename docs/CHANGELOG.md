## 2027-01-02 — Connect developed RAW to CPU tile source

- Added `DevelopedRawTileSource`, implementing the graph `TileSource` contract for a developed RAW image.
- The source validates full-resolution ROI bounds, checks cooperative cancellation per row and transfers scene-linear RGB and the matching precomputed output validity plane into `TileRgba32f`.
- Added a source-adapter regression verifying that a partial MaskedAreas region remains invalid in a cropped tile while RGB sample data is preserved.
- Exact-head CI for `c3c48885`: formatting and isolated cancellation regression passed; DNG-only check and five-camera fixture validation were running at the last check. Full workspace tests, Clippy and GPU checks remain unconfirmed.

## 2027-01-02 — Carry RAW mask validity into CPU graph tiles

- Added `DevelopedRawImage::output_validity_plane()`, a row-major output-space mask plane derived from `RawGeometryTransform`.
- Added an independent 0/1 validity plane to `TileRgba32f`; alpha remains image data. ROI cropping and CPU cache serialization preserve validity.
- CPU graph outputs inherit invalidity from all upstream inputs. Added validity-aware `valid_pixel_at` sampling and documented the requirement for neighborhood operators to exclude invalid samples.
- Added regressions for validity-plane shape/value validation, ROI crop/cache round-trip, CPU output propagation and a 3×3 mean filter excluding a deliberately extreme masked center pixel.
- GPU strict linear-chain execution rejects masked inputs before cache lookup because the current RGBA-only GPU ABI does not transport validity. GPU mask support is not claimed.
- Remaining: wire the developed validity plane into production tile sources, audit statistics/preview/export, add end-to-end consumer tests and design GPU validity transport.
- Rust/GPU workflow `53331323210` and five-camera workflow `53331323354` are running on code head `ee17ebed0876040046d6d88f795dee4d43bf9337`; only formatting and the isolated cancellation regression are confirmed passed so far.

## 2027-01-02 — Partial RAW mask geometry: exact-head CI and disjoint-mask fix

- Partial `MaskedAreas` intersections are clipped to the selected visible sensor region and transformed to output-image coordinates for all eight EXIF orientations.
- `RawGeometryTransform` exposes masked output rectangles, bidirectional sensor/output mapping and per-pixel validity queries. Masked RGB samples are not rewritten or inpainted.
- The five-camera Canon/Nikon/Sony fixture workflow exposed eager evaluation in `bool::then_some`: a disjoint rectangle could underflow while calculating an unused width/height. Replaced it with an early no-intersection return and added a touching/disjoint-edge regression.
- Exact-head Rust/GPU workflow `53328095618` passed formatting, regression, DNG-only develop check, workspace tests, Clippy and GPU feature checks/tests.
- Exact-head five-camera fixture workflow `53328090428` passed and uploaded the fixture manifest.
- Remaining: validity is not yet propagated into generic image/graph tiles; downstream statistics, neighborhood filters, preview and export must not consume masked samples. Real-camera pixel goldens and independent neutral/chart color validation also remain open. PR #92 remains open.

## 2027-01-02 — Preserve partial RAW masked areas through geometry

- Replaced blanket rejection of any `MaskedAreas` overlap with clipped sensor-space intersections transformed into output-image coordinates.
- Added `RawGeometryTransform.masked_regions`, bidirectional sensor/output pixel mapping, and `is_output_pixel_valid`.
- Added asymmetric tests verifying exact mask membership and coordinate round trips for all eight EXIF orientations.
- Masked RGB values are preserved, not repaired. Downstream statistics, filtering and export consumers still need to enforce the validity metadata; this is not yet end-to-end mask handling.

## Latest geometry regression — 2027-01-02

- Added an asymmetric pixel-level regression that combines non-zero ActiveArea/crop origins with every EXIF orientation.
- The test verifies output dimensions, every output pixel's exact value, and the absolute output-to-sensor mapping for all eight orientations.
- This closes the synthetic-test gap where non-zero crop origins had only been exercised with Normal orientation. It does not replace real-camera pixel goldens or the independent colorimetric gate.
- Exact-head follow-up Rust/GPU CI `53322695487` and five-camera fixture CI `53322688946` passed on `ba70546e40b55b23b46bfd3895fa3d6bf3d79e98`.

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

## 2027-01-02 — Preserve DNG default crop tags

- Extended Rawler TIFF metadata extraction to retain DNG DefaultCropOrigin (50719) and DefaultCropSize (50720) as typed tag values.
- Kept crop interpretation delegated to Rawler's DNG decoder, which resolves the crop relative to ActiveArea and exposes the absolute decoded-sensor crop rectangle.
- Added a synthetic TIFF regression test for SHORT-form crop origin/size tag preservation and ordering.
- Added a fail-closed DNG rational guard: integral SHORT/LONG/RATIONAL crop pairs are accepted; fractional, malformed, incomplete and zero-denominator pairs, plus unresolved DNG crops, are rejected. Rawler 0.8.0's fractional truncation behavior is pinned by a regression test. Fractional/sub-pixel crop remains unsupported until pixel-edge/resampling semantics and independent reference fixtures are defined.

## 2027-01-02 — Checked post-demosaic RAW geometry (branch v1)

- Added `raw_geometry::apply_raw_geometry` and integrated it into embedded-DNG and native RAW develop outputs after demosaic.
- Added bounds-checked ActiveArea and absolute sensor-coordinate RecommendedCrop handling, with crop provenance retained.
- Implemented all eight EXIF orientation pixel permutations and output-to-sensor coordinate mapping.
- Rejects unknown orientation, invalid geometry and masked-area overlap instead of silently shifting or exposing sensor margins.
- Added asymmetric geometry tests. Exact-head Rust/GPU CI `53305363495` and five-camera Windows fixture CI `53305363513` passed.
- Rawler 0.8.0 rational conversion behavior is pinned and unsafe fractional/zero-denominator values fail closed. Partial-mask representation and broader real-camera pixel geometry goldens remain future work.

## 2027-01-02 — DNG isolation guard

- Added a fail-closed native profile guard for DNGVersion tag 50706; embedded DNG files continue through `develop_dng_*` instead of the native camera-database profile route.
- Added an explicit Rust CI compile check for `raw-develop` without `native-raw-develop` to protect the existing DNG-only path.

## 2027-01-02 — Native RAW A/D65 profile adapter v1 (branch validation)

- Added the opt-in `native-raw-develop` feature on `work/native-camera-profile-v1`, separate from the embedded-DNG `raw-develop` path.
- Added per-matrix provenance tracking and a fail-closed Rawler-native profile adapter requiring exactly one camera-database A(17) and one D65(21) matrix plus a single-plane 2×2 RGB Bayer CFA.
- Added `develop_native_raw_frame` and `develop_native_raw_path`; white balance is applied to normalized CFA samples before demosaic. As Shot requires validated RGB gains; manual Kelvin/Duv does not require As Shot gains.
- Exact-head Windows Rust/GPU CI `53246027758` passed on `516e90b0109a6c4ed92d6d68958aa00488416704`; exact-head five-camera Windows fixture workflow `53245787603` passed and uploaded artifact `Windows fixture artifact from run `53245787603``.
- All five pinned fixtures report finite native scene-linear smoke output on a row-preserving 128×128 top-left sensor crop. This does not establish full-resolution image quality, chart neutrality, or universal support for the named camera families.
- Rawler/LibRaw D65 matrix comparison agrees to ~`4e-8` maximum absolute delta for these five files. A D60 green-plane WB discrepancy (~`0.001319`) remains documented.
- LibRaw remains a CI diagnostic only; no LibRaw runtime dependency or bundled third-party camera sample was added.
## 2027-01-02 — Rawler camera-matrix provenance audit

- Traced Rawler 0.8.0 `color_matrix` ingestion to its illuminant-keyed bundled camera TOML database. The five audited camera definitions include A/D65 entries but do not record enough matrix source/basis/normalization provenance to construct validated NewDay camera profiles.
- Identified a legacy helper behavior that NewDay must not copy: `RawImage::develop_params()` chooses the first `HashMap` matrix and labels it D65 with a `TODO: need CAT`.
- Confirmed the separate Rawler `xyz_to_cam` field is documented XYZ→camera RGBE but zero-filled for all five target files.
- No native camera transform was added. Next step: diagnostic LibRaw 0.22.3 comparison on the same pinned files, followed by neutral/chart golden-stage coverage before any transform promotion.
## 2027-01-01 — Native RAW RGB white-balance contract and fixture validation

- Corrected Rawler RGBE interpretation: the RGB gains are valid when finite and positive; the fourth `E` slot is an unused extra-plane marker for ordinary RGB Bayer and may be `NaN`.
- NewDay now accepts/applies Rawler WB only when the decoded frame is a single-plane RGB Bayer CFA with matching `[R,G,B]` plane mapping. Additional/non-RGB CFA layouts remain fail-closed.
- DNG `AsShotNeutral` retains priority over decoder WB; tests explicitly remove tag 50728 when testing the Rawler fallback path.
- Exact-head push Rust/GPU CI `53046990006` and PR Rust/GPU CI `53046996752` passed on `a0026137c7f25eeea05fb7605f1d1eabf69cadd2`: formatting, cancellation regression, workspace tests, Clippy, GPU feature check and GPU feature tests.
- Exact-head five-camera fixture workflow `53046990007` passed and uploaded artifact `18362009740`. All five cameras report valid RGB gains and `WB_NEW_DAY_WB_RGB_APPLICABLE=true`; the E slot remains non-finite by design.
- The 4×3 `xyz_to_cam` matrix is zero-filled for all five. Camera-database `color_matrix` entries remain observations only, not validated native color transforms. No native proprietary camera profile or image-quality claim is introduced.
- PR #87 merged by squash into `main` as `75d2feefbbb3c7e213073ca0447b12f3d22879e0`.
- Post-merge Windows Rust/GPU CI `53047774723` passed on the merge commit, including workspace tests, Clippy and GPU tests.
## 2026-12-31 — PR #85 merged: first integrated CPU DNG develop path

- PR #85 merged into `main` by squash as `6df86723441b259c715d086bf4d49554cb925150`.
- Exact-head PR Windows Rust/GPU CI run `53020355660` succeeded on `bddf95f4bcb86df8af5793e280814f5f457b306d`, including GPU feature tests.
- Added the feature-gated three-plane DNG path: Rawler decode, typed DNG metadata, guarded camera profile, pre-demosaic CFA white balance, Bayer demosaic, working-space conversion and scene-linear exposure.
- Native Canon/Nikon/Sony camera-characterized image development, golden-stage image-quality validation, active-area/crop/orientation integration and raster output remain outstanding.
- The post-merge combined status endpoint currently reports pending with no individual status records; no post-merge CI success is claimed.

## 2026-12-31 — DNG ColorMatrix adapter parity update

- Align DNG dual-illuminant interpolation with Adobe DNG SDK nominal CalibrationIlluminant temperatures rather than rawcolor's native chromaticity-derived CCT values.
- Apply Adobe DNG SDK ColorMatrix normalization: D50 PCS scale guard and four-decimal coefficient rounding.
- The real CC0 Ricoh GR III DNG scalar reference passed all nine coefficients at 5000 K with maximum absolute delta approximately 3.85e-14 (workflow #52979353656).
- Five pinned CC0 Canon/Nikon/Sony native RAW fixtures passed (workflow #52979353599).
- Full Windows Rust/GPU CI passed on code/test commit `2996004f67418f1bad07048ecc46a1bddc13dff1` (workflow #52979353648).
- Adobe DNG SDK is recorded as reference-only provenance; no SDK code or binaries are linked or redistributed. The later isolated official-binary comparison completed for the supported three-plane interpolation case at 5000 K, with maximum coefficient delta `2.22e-16` (run `53007354789`); this does not establish full DNG/DCP conformance.

## 2026-12-28 — PR #17 merged: explicit color pipeline adapter

- Merged `work/color-pipeline-port-v1` into `main`.
- Merge commit: `5c1d24d0890518d49d33910d8d9e3a8e31995775`.
- Added explicit sRGB transfer helpers and a thin Little CMS RGB-float transform adapter behind the existing `icc-lcms2` feature.
- No new dependency was introduced. This does not add DCP interpretation, camera characterization, dual-illuminant interpolation or full RAW output color management.

## 2026-12-28 — PR #14 merged: GPU device-owned retirement queue

- Added `GpuDeviceOwner` with an explicit retirement queue, tickets and application-driven `poll_retirements`.
- Added safe ownership transfer from `GpuResidentTile` and `GpuResidentOutput`; transfer fails without consuming the original handle while aliases, leases or cache pins remain.
- Added backend completion polling. The wgpu 31 backend uses ordered `on_submitted_work_done` watermarks and non-blocking `Device::poll(Poll)`; generic backends retain a conservative synchronous fallback.
- The queue handles out-of-order receipt completion, retains allocations across poll failures, supports consuming terminal ticket results, and never retries ambiguous native release failures.
- Dropping the device owner performs a final synchronous drain. A real device-generation token and device-loss invalidation remain future work; fan-out remains disabled.

## 2026-12-28 — PR #13 merged

- Added quarantine tracking for accepted GPU submissions if receipt registration fails on one of the referenced allocations.
- Retirement includes quarantined receipts; duplicate sequence registration is rejected and receipts are cleared only after completion is confirmed.
- Windows push CI #721 and PR CI #722 passed formatting, workspace tests, Clippy, GPU feature check and GPU feature tests on final PR head `47e25cff53bef56359e056fc50c81d155f9eba1c`.
- Merge commit: `bd57c48bc1247172b9777fd24b2a7ad4702306df`.

## 2026-12-28 — PR #12

- Acquired read leases for both input and output allocations before accepting an out-of-place GPU dispatch.
- Kept both leases alive until submission usage was recorded against both resources, preventing retirement from racing the dispatch-to-accounting window.
- Added regression coverage for refusing a new GPU read/dispatch after retirement begins.
- Windows push run #688 and PR run #689 passed formatting, workspace tests, Clippy, GPU feature check and GPU feature tests on final head `1935672f499a29c23547381d0118eaca9903b184`.
- Merge commit: `48c2ce9a6671c3b50de238d2d644b2a4d2623644`.
- This does not enable fan-out, a general submission receipt, or asynchronous retirement.

## 2026-12-28 — PR #11

- Removed infallible Clone from GPU resident allocation handles.
- Serialized lifecycle-gated handle duplication and explicit retirement to eliminate the concurrent final-owner check race.
- Added a threaded clone-vs-release regression test. Windows CI passed formatting, workspace tests, Clippy, GPU feature check and GPU feature tests on final PR head `5060f19e0730fe032369a895575d1a39836c8c64`.

## 2026-12-28 — PR #10

- Added shared GPU allocation ownership, typed read leases and independent cache pins.
- Added submission-aware retirement accounting and exactly-once native release policy with retryable synchronization failures.
- Integrated the shared owner with the resident linear-chain input/output wrappers. General DAG execution and fan-out remain disabled.
- Windows CI passed formatting, workspace tests, Clippy, GPU feature check and GPU feature tests on final PR head `d22fc29da074b90e51456151d2253c138b6bfd7d`.

# Changelog

## Unreleased — 2026-12-28 (PR #9 merged)

- Added a strict `GpuLinearChainExecutor` for one-source, unary, zero-halo RGBA32F paths.
- Preflight validates graph shape, registered operations and per-node parameter fingerprints before GPU work; validated kernel parameter snapshots are used during dispatch.
- The executor uploads the source once, writes each operation to a distinct resident output, performs no intermediate host readback and reads back only the terminal result.
- Added mock-backend coverage for transfer counts, source immutability, unsupported preflight, allocation/dispatch/readback cleanup, plus fallback-adapter numerical parity.
- Windows PR run #52308423927 and push run #52308416469 passed formatting, workspace tests, Clippy, GPU feature check and GPU feature tests on final head `9e238fcdedb107e6941e4d6a047fe2e05e3cb75f`.
- Merge commit: `e464762a2e95ed9c131dcae6a85e41ee4e54765b`.

## Unreleased — 2026-12-28 (PR #8 merged)

- Added typed GPU operation registry and fingerprint-validated per-node parameter snapshots.
- Added CPU-side GPU graph planning for topological passes, upload/readback boundaries, disabled-node aliases, ROI propagation and logical resource lifetimes.
- Added out-of-place GPU dispatch into distinct resident RGBA32F outputs and sequential low-level GPU pass tests.
- Added tests for fan-out input preservation, dispatch failure cleanup and synchronization before releasing in-flight resources.
- Fixed RCD native Bayer interior-loop precedence; Windows PR CI #509 and push CI #508 both passed formatting, workspace tests, Clippy, GPU feature check and GPU feature tests.

## Unreleased — 2026-12-28 (PR #7 merged)

- Hardened graph tile execution, checked ROI cropping, caller-owned cancellation, GPU allocation validation and neighborhood tile-vs-full-frame regression coverage.
- Windows CI passed formatting, workspace tests, Clippy, GPU feature check and GPU feature tests.
- Clarified that the graph tile executor remains CPU-backed while the GPU-resident RGBA32F tile is a low-level primitive.

## Unreleased — 2026-12-27

- Bootstrapped the Rust workspace and Windows CI workflow.
- Added explicit linear-sRGB / encoded-sRGB types and unclipped scene-linear RGB buffers.
- Added RAW sensor metadata validation, spatial/component black and white level maps, repeating CFA patterns, and unclipped sensor normalization.
- Integrated optional rawler 0.8.0 integer-sample decoding behind the LGPL-2.1 `rawler-decoder` feature; float DNG remains unsupported.
- Added CFA-aware expansion of Rawler's RGBE plane black/white levels into repeating mosaic level maps.
- Added conservative bilinear CPU demosaicing for the four standard Bayer phase arrangements.
- Added deterministic processing-graph ordering, descendant invalidation, 256-bit cache fingerprints and backward ROI propagation.
- Added a byte-budgeted LRU tile cache and a priority-aware CPU scheduler with cooperative cancellation.
- Documented architecture, third-party licensing, RAW pipeline, color management, performance and GPU direction.


## 2026-12-29 — Unreleased: GPU allocation-budget integration (PR #33, validation pending)

- Added generation-scoped GPU allocation budget ownership to `GpuDeviceOwner`, including an explicit finite-budget construction path and a non-restrictive tracking default.
- Added pre-allocation reservations and physical descriptor reconciliation for graph resident uploads and output buffers.
- Attached allocation charges to resident resource lifetimes; charges are released only after confirmed native release. Ambiguous release failures retain accounting conservatively.
- Added matching accounting to temporary `ImageExecutor` GPU upload buffers.
- Windows CI run #1056 (ID `52429723839`) passed on exact head `8a3dfe4bb8e195d9eb34554747d9769df9af95ab`: formatting, workspace tests, Clippy, GPU feature check and GPU feature tests all succeeded.
- Final patch review remains required before merge. This is not yet a complete global VRAM cache/eviction system and does not enable GPU fan-out or device-loss recovery.


## 2026-12-29 — Unreleased: bounded GPU resident cache ownership (PR #34)

- Added `GpuResidentCache`: a deterministic, device-generation-scoped LRU cache with a byte capacity and explicit cache pins.
- Cache hits return a fresh pin; replacement, removal and eviction release only the cache's own pin and return allocation ownership to the caller.
- Evicted allocations must be transferred to the matching `GpuDeviceOwner` retirement queue. Existing leases, pins and in-flight submissions continue to govern safe retirement; eviction is not proof of physical release.
- Added tests for deterministic LRU/capacity behavior, pin-protected retirement and cross-generation rejection.
- Windows CI runs #1074 (ID `52483003330`) and #1075 (ID `52483013113`) passed formatting, workspace tests, Clippy, GPU feature check and GPU feature tests on exact head `d01e637fc4ad0d34a758c5f6dccceb2ab469cd8b`.
- This is cache-ownership groundwork only: it is not yet integrated into all graph tile/cache paths, does not implement automatic retirement retry, and does not enable GPU fan-out.


## 2026-12-29 — Unreleased: GPU cache leases and deferred retirement

- Added `GpuResidentCache::get_with_read_lease`, returning an explicit cache pin and read lease together for consumers that need to survive concurrent eviction.
- Added `GpuCacheRetirementQueue`, which retains evicted allocations when retirement is blocked by outstanding handles and retries them on explicit polls. Deferred allocations remain owned and budget-charged until accepted by the device retirement queue and native release is confirmed.
- Added a regression test covering deferral while a cache-hit pin/read lease is live and successful retirement after both are dropped.
- This does not yet integrate the cache with either graph executor, does not add GPU fan-out, and does not change CPU reference execution.

## 2026-12-30 — GPU recreation request ordering (working branch)

- Added a backend-neutral coordinator that issues monotonic tickets before asynchronous GPU backend creation.
- Rejected stale backend candidates when a newer recreation request has already been issued, preventing out-of-order completion from replacing a newer device generation.
- Preserved the active owner on backend-creation failure.
- Added deterministic regression tests for request ordering, factory failure, and exactly-once factory invocation.
- Clean branch: `work/gpu-recreation-coordinator-v2`. Full exact-head Windows CI is pending; this work is not merged.


## 2026-12-30 — Async wgpu recreation ordering integration (working branch)

- Added `WgpuBackend::request_into_runtime_async`, issuing a recreation ticket before asynchronous adapter/device creation and installing only through `GpuRuntimeCoordinator`.
- Concurrent out-of-order completions can no longer allow an older wgpu candidate to replace a newer requested generation.
- Added a fallback-adapter integration regression for coordinated asynchronous recreation and installed ticket sequencing.
- Existing lifecycle-only factory remains available for externally serialized callers. Application runtime/UI wiring, generation-bound executor/cache reconstruction and real-hardware loss/recovery validation remain outstanding.
- GPU fan-out remains disabled; native allocations are never migrated across device generations.
- Exact-head Windows CI #1420 passed formatting, workspace tests, Clippy, GPU feature check and GPU feature tests; merged in PR #53 as `407b06ca7d02bbe2c0e7825962ccef11541dc30f`.


## 2026-12-30 — Generation-bound GPU executor manager (merged PR #54)

- Exact-head Windows CI #1443 passed formatting, workspace tests, Clippy, GPU feature check and GPU feature tests on `5947a266605f955e074318e6e7815c352ab27a4e`.
- Squash-merged into `main` as `5a2d6df10b3152328ff65d7ecdebf9143a75cfeb`.

- Added shared-owner constructors for `GpuLinearChainExecutor` so executor lifetime can follow the lifecycle-managed `Arc<GpuDeviceOwner>`.
- Added `GpuExecutorGenerationManager` to replace the active executor/cache on device-generation changes and retire cached allocations through the old generation's retirement queue.
- Added a regression test for invalidation, replacement, generation separation and explicit manager clearing.
- Desktop runtime/event-loop wiring and end-to-end recovery under in-flight work remain outstanding. GPU fan-out remains disabled; no native allocations migrate across generations.

## 2026-12-30 — Generation-bound cache retirement regression

- Extended the GPU executor-generation test to populate the old generation's cache and retain an external read lease across replacement.
- Verified that replacement clears the old cache without migrating allocations, the old retirement queue defers the leased allocation, and native budget usage returns to zero after the lease is released and retirement is polled.
- Exact-head CI for this follow-up is pending.


## 2026-12-30 — Device loss after cached intermediate (working branch)

- Added deterministic mock support for triggering terminal device loss on a selected GPU dispatch.
- Added a regression for an intermediate GPU pass completing and entering cache before a later dispatch loses the device; CPU fallback is expected to render the original ROI exactly once.
- The test checks stale cache extraction and retirement through the original device owner. The first full run exposed a mock counter mismatch (190 tests passed, the new test failed); the mock counter is corrected and the exact-head CI rerun is pending.


## 2026-12-30 — PR #59 merged: cached-pass device-loss regression

- Added deterministic selected-dispatch device-loss injection to the GPU mock backend.
- Added regression coverage for a cached first pass followed by terminal device loss on the next dispatch: CPU fallback renders the original ROI exactly once and no stale GPU readback occurs.
- Verified explicit stale-cache invalidation and retirement through the original generation owner; native allocations are not migrated.
- Hardened CI base detection so missing/unavailable push base commits trigger full Rust validation.
- Exact-head Windows CI #1485 (run `52726774165`) passed formatting, workspace tests, Clippy, GPU feature check and GPU feature tests on `cf0eeab883cde702329a066b89749dd99bd4730d`.
- PR #59 squash-merged as `e609c52c1e6a21009f67a7dc3008121d3e68bb57`.

## 2026-12-30 — cached GPU read-lease cancellation regression

- Added test coverage for cancellation after a downstream GPU dispatch is accepted while an upstream cached allocation remains pinned and read-leased.
- Verified submission synchronization, no additional readback, preserved cache contents, and successful retirement after the cancelled execution releases its lease and pin.
- Formatting passed, but Windows workspace tests terminated with `STATUS_STACK_BUFFER_OVERRUN` without a reported assertion failure. The first isolated command was incorrectly combined with `--exact` and ran zero tests; this was corrected to a substring filter. The workspace suite is temporarily run with one test thread to determine whether parallel execution triggers the Windows crash. No production behavior changed.


## 2026-12-30 — PR #61 test correction

The isolated regression now runs and exposed a test expectation error: the backend records three synchronizations, not two. Dispatch and readback counts were as expected; the assertion panic poisoned the mock synchronization mutex during unwinding, which caused the secondary Windows stack-overrun termination. A follow-up review caught that the first correction had changed a neighboring test instead of the new cancellation regression. The neighboring test's original count is restored, and the cancellation regression now expects the observed three synchronization events; production code is unchanged.

## 2026-12-30 — PR #61 merged

- Added regression coverage for cancellation during downstream GPU dispatch while an upstream cached allocation is pinned and read-leased.
- Verified synchronization, no extra readback, cache-entry preservation, and successful retirement after cancellation returns.
- Exact-head Windows CI #1528 (run `52756782216`) passed formatting, isolated regression, workspace tests, Clippy, GPU feature check and GPU feature tests on `df52400bd2dda264b63b3d551e76d7b42bb73558`.
- PR #61 squash-merged as `cdc96e96de04682333675de156524f6255d780e7`. No production behavior changed.

## 2026-12-30 — PR #64 merged: final-readback device-loss regression

- Added deterministic mock coverage for typed device loss during final GPU readback after both graph passes complete and populate the cache.
- Verified exactly one CPU fallback render, one attempted readback, and invalidation/retirement of both stale cached allocations through their original device owner.
- Exact-head Windows CI run `52759936499` passed on `a566f75e0ccbb820841cf79e9dece8ff32237eaf`: formatting, isolated regression, workspace tests, Clippy, GPU feature check and GPU feature tests.
- PR #64 squash-merged as `61c29ac6e0fbb08cefb73b0ffbc0356301a8a7c2`. Test-only coverage; no production behavior changed.

## 2026-12-30 — PR #66 merged: automatic stale-cache retirement after GPU loss

- Fixed the CPU fallback path so typed terminal GPU device loss invalidates the failed executor's device owner and retires its cached GPU allocations through the original generation-bound owner.
- Added retirement polling and one retry for deferred cache allocations; outstanding external pins, leases and submissions remain governed by the existing deferred-retirement mechanism.
- Updated dispatch-loss and final-readback-loss regressions to verify cleanup is performed by production fallback code, not manually by tests.
- Exact-head Windows CI run `52767923657` passed on `3087385590e652f27bd6dc32c209c9bd3444af22`: formatting, isolated regression, workspace tests, Clippy, GPU feature check and GPU feature tests.
- PR #66 squash-merged as `f04833195bdb614e9e8f93c6cdf940f6b0e115a4`.
- GPU fan-out remains disabled.

## 2026-12-30 — Initial typed DNG camera-profile metadata

- Added `dng_profile::DngProfileMetadata` to extract DNG ColorMatrix, CameraCalibration and ForwardMatrix pairs, calibration illuminants, AnalogBalance, AsShotNeutral and BaselineExposure from preserved typed TIFF tags.
- Added validation for tag types, duplicate IDs, rational denominators, matrix/vector lengths, finite values and required illuminant associations; CameraCalibration is validated as a square 3×3 or 4×4 matrix, distinct from ColorMatrix/ForwardMatrix shapes.
- Metadata extraction only; camera-matrix composition, dual-illuminant interpolation, profile hue/saturation maps, look tables and camera-to-working-space conversion remain unimplemented.
- Exact-head Windows CI #1578 (run `52783386404`) passed on `631a28f72a1ecf8d06dee6d61e19d164f3a3aae4`; PR #69 squash-merged as `9a5edccbd80e41b6cc71e84726a6a5f20dffb511`.
- Post-merge `main` CI run `52784630604` completed successfully on `9a5edccbd80e41b6cc71e84726a6a5f20dffb511`: formatting, isolated cached-cancellation regression, workspace tests, Clippy, GPU feature check and GPU feature tests all passed.
- PR #70 documentation synchronization squash-merged as `4e914743dc8cb5f2e56d1a96acf7b0dab027c46d`; documentation-only main CI run `52787838999` completed successfully (documentation diff validation passed; Rust checks correctly skipped).


## 2026-12-30 — DNG profile dimensional validation (PR #72)

- Added `DngProfileMetadata::validate_color_planes(n)` to cross-check all present ColorMatrix/ForwardMatrix (3×n), CameraCalibration (n×n), AnalogBalance and AsShotNeutral (n) values against a caller-supplied 3/4-plane camera color space.
- Added tests for valid three-/four-plane profiles, inconsistent cross-field dimensions and unsupported plane counts.
- Metadata-only API; no inference of ColorPlanes, ReductionMatrix parsing, interpolation, matrix composition, rendering or GPU behavior.


## 2026-12-30 — DNG profile dimension validation merged

- PR #72 squash-merged as `840534b8b45a627c3ab7c2362a96edd3aa6f420d`.
- Exact-head CI run `52788548004` passed formatting, isolated cached-cancellation regression, workspace tests, Clippy, GPU feature check and GPU feature tests.
- Post-merge `main` CI run `52799914807` was still running when this record was prepared; its result must be checked before declaring post-merge validation complete.


## 2026-12-30 — DNG CFA plane-count source (PR #75)

- Added `cfa_plane_color_count(dng_tags)` to derive a 3-/4-plane count from the BYTE count of DNG tag `CFAPlaneColor` (50710), whose count is defined as `ColorPlanes`.
- Missing tag returns `None`; no default is guessed and no proprietary NEF plane count is inferred.
- Added tests for 3-/4-plane payloads, wrong TIFF type, invalid counts and duplicate tags.

## 2026-12-30 — DNG CFA plane-count source merged

- PR #75 squash-merged as `e6bc70b925623115a029c8efd742d055110e5155`.
- Exact-head Windows CI run `52800466471` passed formatting, isolated cached-cancellation regression, workspace tests, Clippy, GPU feature check and GPU feature tests on `8a8a66d342f7ca4748d27a1d3f5b5f19b55f875f`.
- No separate `push` workflow run was returned for the merge commit; post-merge main-branch code CI is not claimed.


## 2026-12-30 — DNG-aware ColorPlanes integration merged (PR #77)

- Added the guarded DNG profile entry point requiring DNGVersion tag 50706 and resolving ColorPlanes from CFAPlaneColor tag 50710 or the DNG-defined CFA default.
- Added `DngProfileMetadata::from_dng_tags` to parse and validate profile dimensions at one boundary.
- Exact-head Windows CI run `52826086838` passed the full formatting, regression, workspace, Clippy and GPU feature matrix on `19f32d76ca94f5932177cba4c547cecb1e8fb0cf`.
- PR #77 squash-merged as `3650ce92f630de57844cdd56ac678bbcbe34dca2`.

## 2026-12-30 — Rawler DNG tag extraction correction (PR #78, merged)

- Found that Rawler 0.8.0's DNG decoder constructs `RawImage` with an empty `dng_tags` map; the prior adapter copy therefore did not expose actual DNG profile tags.
- Added a DNG-only TIFF IFD-tree read using Rawler's public `GenericTiffReader`, extracting the bounded DNGVersion, CFAPlaneColor and camera-profile tag set while preserving typed TIFF values.
- Added synthetic TIFF-to-profile integration coverage and an opt-in real Ricoh GR III DNG fixture test. The CC0 fixture is fetched outside Git history and verified against a pinned SHA-256. The DNG 1.2 sample omits optional CFAPlaneColor, so the real-fixture test exercises the DNG default three-plane mapping.
- Real CC0 Ricoh GR III DNG fixture workflow run `52832439324` passed: CFA present, CFAPlaneColor absent, DNG default resolved to three planes, both nine-coefficient ColorMatrices and illuminants 17/21 extracted. Exact-head Windows Rust/GPU run `52832439262` passed formatting, isolated cancellation regression, 182 workspace tests, Clippy, GPU feature check and GPU feature tests. PR #78 squash-merged as `ef50baa45acc348925d306c691fd50c05aa2b46c`. No matrix composition/interpolation, demosaic, RAW sensor boundary or GPU execution behavior changes.

## 2026-12-30 — RAW fixture download retry (PR #79, validation pending)

- Post-merge combined fixture workflow failed before decoding because raw.pixls.us timed out while downloading the first Nikon D850 NEF.
- Added bounded retries, exponential backoff, 120-second request timeouts, User-Agent and partial-file cleanup to both D850+DNG and focused DNG fixture download scripts.
- Kept the combined D850 NEF + Ricoh DNG fixture corpus on scheduled/manual dispatch because raw.pixls.us was unreachable across five attempts; external fixture hosting no longer gates code PRs or main pushes.
- Exact-head Rust CI and combined fixture validation are pending. This is a test-fixture network reliability fix, not a decoder code change.


## 2026-12-31 — PR #79 merged: RAW fixture download reliability

- Added bounded retry/backoff, request timeouts, User-Agent and partial-download cleanup to the D850 and DNG fixture scripts.
- Moved the combined external-fixture workflow to scheduled/manual execution so raw.pixls.us availability does not gate ordinary code PRs or main pushes.
- PR #79 squash merge: `29b75cb72f4b850566781119c44f9141a3c8f4d9`.
- Post-merge Windows Rust/GPU CI run `52932622154` passed formatting, isolated regression, workspace tests, Clippy, GPU feature check and GPU feature tests.
- External D850 fixture download/decode remains unverified after the hosting timeout; no decoder success is claimed.


## 2026-12-31 — Guarded three-plane DNG color adapter (working branch)

- Added optional `dng-color` feature backed by upstream `rawcolor 0.1.1` (MIT OR Apache-2.0; zero runtime dependencies).
- Added three-plane conversion from validated DNG ColorMatrix1/2, CalibrationIlluminant1/2 and AnalogBalance metadata to a `rawcolor::CameraProfile`.
- Profiles containing ForwardMatrix are rejected pending full DNG white-balance transform parity; unsupported illuminants and four-plane profiles are rejected explicitly.
- CameraCalibration is deliberately rejected pending CameraCalibrationSignature matching; ReductionMatrix and four-plane transforms remain future work.
- Added an optional real-fixture assertion to the CC0 Ricoh GR III DNG integration test and enabled `dng-color` in its manual validator script.
- CPU-side only; RAW sensor samples and GPU execution are unchanged. Formatting, isolated regression and workspace tests passed on code head `acbfd24`; Clippy/GPU rerun and the external fixture workflow remain pending.


## 2026-12-31 — PR #81 validation update

- Windows CI run #1759 (ID `52936656506`) passed on exact code head `df64b454ccfde112c2c6523b0b216bcb49e369ee`: formatting, isolated regression, workspace/all-features tests, Clippy, GPU feature check and GPU feature tests.
- Manual DNG fixture workflow run #17 (`52942039831`) passed on exact head `28dea984295f873811735ee10a735b437b768c47`: Ricoh GR III decoded as 6112×4064 with CFA, three color planes, two 9-value ColorMatrices and illuminants 17/21; the adapter returned finite coefficients at 5000 K. Independent Adobe DNG SDK numerical parity remains outstanding.


## 2026-12-31 — Official Adobe DNG SDK reference acquisition (PR #81 validation)

- Added an isolated Windows Actions audit workflow for the official Adobe DNG SDK 1.7.1 build 2835.
- Verified the official archive (80,563,058 bytes; SHA-256 `4bd01a0346ab1cd41f971e644b94a94e4119311a7a7dea5568e3a258526294f3`) and the pinned Ricoh GR III DNG fixture SHA-256.
- Inspected Adobe's shipped `LICENSE.txt` and `DNG_ReadMe.txt`; the documented Windows build configuration is Validate Release with Visual Studio and Clang tools.
- The acquisition/license audit passed (Actions run `52987655817`). The subsequent official validator build/render run `52987973697` is in progress; no binary numerical parity is claimed yet.
- SDK archive, source, binaries and rendered TIFF are kept outside the NewDay repository; only the audit log is retained as a short-lived Actions artifact.


### 2026-12-31 — Adobe SDK validator build follow-up

- The initial direct validator build isolated a configuration mismatch: JXL references inherited `Validate Release|x64`, while their projects expose `Release|x64` (MSB8013); separate JXL dependency build succeeded.
- The temporary CI copy of `dng_validate.vcxproj` now maps its JXL project references to `Release|x64`; official SDK files remain unmodified and outside the repository.
- Corrected workflow run `52991644341` queued; binary execution and matrix parity are still pending.


### 2026-12-31 — Adobe DNG SDK matrix probe and validator dependencies

- Added `scripts/patch-adobe-dng-sdk-probe.ps1` to instrument only the temporary extracted Adobe validator source and emit parsed profile matrices, calibration temperatures and AnalogBalance.
- Refined the isolated Windows workflow to build official JXL dependencies in Release, map validator project references to that configuration, compile the SDK-bundled zlib sources, and disable XMP-only translation units/link inputs for the profile-only fixture.
- No Adobe SDK code/binaries are committed or redistributed. No production NewDay or GPU code changed.
- Current official validator workflow: run `52993631358` (in progress at the time of this entry). Matrix-level binary parity is still pending.


## 2026-12-31 — Adobe SDK reference harness correction

- Updated the isolated Windows reference build to compile Adobe's bundled XMPCore and XMPFiles static libraries before the validator, retaining XMP support required by the JPEG XL metadata implementation.
- Retargeted the temporary XMP build to the VS2022-compatible v143 toolset.
- The latest run `53000672195` passed XMP static-library compilation; JPEG XL dependency compilation is ongoing. The official validator and numerical comparison remain pending.
- No NewDay runtime, RAW pipeline or GPU implementation was changed.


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


## 2026-12-31 — Merge guarded three-plane DNG color adapter (PR #81)

- Merged optional `dng-color` adapter backed by `rawcolor 0.1.1`.
- Supports validated three-plane DNG ColorMatrix1/2, CalibrationIlluminant1/2 and AnalogBalance with Adobe-compatible normalization and reciprocal-CCT interpolation.
- Explicitly rejects unsupported ForwardMatrix/CameraCalibration and four-plane/ReductionMatrix profile cases.
- Validated five pinned CC0 Canon/Nikon/Sony native RAW samples.
- Official Adobe DNG SDK 1.7.1 build 2835 binary parity passed at 5000 K for all nine matrix coefficients (maximum absolute delta `2.22e-16`); SDK remains isolated reference-only CI tooling.
- Squash merge: `16235974221bf86e192e591177b31226ff082faa`.
- CPU-only color metadata/math change; no GPU pipeline behavior changed.


## 2026-12-31 — NewDay core readiness audit

- Added `docs/CORE_READINESS_AUDIT.md` with an evidence-based maturity assessment and comparison of Lightroom Classic, RawTherapee and RapidRAW.
- Recorded current state as early engine alpha / research-grade foundations, not a finished RAW core.
- Reprioritized work toward end-to-end CPU RAW development, golden-stage validation, raster output/ICC, preview quality tiers, bounded CPU tile rendering and target-camera image-quality tests.
- Explicitly kept GPU branch execution out of the immediate product critical path; no runtime code changed.


## 2026-12-31 — Documentation consistency correction (PR #84 follow-up)

- Corrected `docs/GPU.md`, `docs/RAW_PIPELINE.md`, `docs/ARCHITECTURE.md` and `docs/CORE_READINESS_AUDIT.md` to reflect the existing priority-aware CPU scheduler and graph-aware ROI tile executor; these are implemented and must not be recreated.
- Clarified the boundary between CPU graph-tile execution and the separate strict unary GPU executor. Graph-wide GPU DAG execution/fan-out remains unimplemented.
- Updated roadmap and handoff priorities: complete the end-to-end CPU RAW develop path, raster writer/output color management, preview tiers, and validation/measurement of the existing tile path.
- Documentation-only changes; no runtime code or `main` changes.


## 2026-12-31 — DNG documentation status reconciliation

- Replaced stale working-branch/pending language with the merged PR #81 status and completed Adobe DNG SDK binary parity result (`2.22e-16` maximum coefficient delta at 5000 K).
- Clarified that this validates only the supported three-plane ColorMatrix interpolation path; unsupported DNG profile cases and end-to-end RAW camera characterization remain open.
- Documentation-only correction; no runtime behavior changed.


## 2026-12-31 — Initial integrated CPU DNG develop path (PR #85)

- Added opt-in `raw-develop`, composing Rawler DNG decode, typed DNG metadata, guarded three-plane DNG profile interpretation, As Shot/CCT-Duv white balance, Bayer demosaic, camera-to-working-space conversion and scene-linear exposure.
- Added `demosaic_with_white_balance` so gains are applied to normalized CFA samples before MHC/RCD reconstruction rather than approximated as a post-demosaic multiplier.
- Added synthetic DNG develop, manual WB/exposure, unsupported non-DNG rejection, observed-CFA gain-ordering and optional RCD path tests.
- Output remains unclipped scene-linear RGB; display transform, orientation/crop, native proprietary RAW camera characterization and raster output are not included.
- Exact-head CI run `53019429092` passed all workspace/all-feature tests, Clippy and GPU checks on code head `a26d3ab431ef7a3f73f9384052e12169d432701a`; documentation follow-up requires a fresh final-head run.

## Native RAW color validation gate (2027-01-02)

- Added `docs/NATIVE_RAW_COLOR_VALIDATION.md` to distinguish decoder metadata agreement from validated colorimetric rendering.
- The current five-file Rawler/LibRaw comparison is metadata-only: no LibRaw demosaic, color conversion or image rendering is run. The ~4e-8 D65 matrix agreement is not evidence that the DNG ColorMatrix interpretation is correct for native camera-database entries.
- The native adapter currently reuses DNG ColorMatrix normalization and ColorMatrix-only inverse/CAT processing for Rawler camera-database matrices. This remains an explicit validation risk pending independently sourced neutral/chart RAWs and per-stage golden tests.
- Do not claim accurate or universal Canon/Nikon/Sony color rendering. Current 128x128 crop smoke fixtures prove finite pipeline wiring only.
- Next gate: document matrix field semantics and direction; source licensed neutral/chart RAWs; compare Rawler/LibRaw `cam_xyz`, `rgb_cam`, `ccm`, WB and sensor metadata; add full-resolution per-stage and patch Delta E regressions; revisit use of DNG normalization if provenance does not support it.

## 2027-01-02 — Native RAW geometry plan

- Defined the next pipeline stage for ActiveArea, crop, masked optical-black areas and EXIF orientation. These decoder metadata fields are preserved but not yet applied by the develop path.
- Specified post-demosaic sensor-coordinate ordering, strict geometry validation, source provenance and inverse coordinate mapping; no rendering implementation or image-quality claim is added.

## 2027-01-02 — Native RAW geometry plan

- Defined the next pipeline stage for ActiveArea, crop, masked optical-black areas and EXIF orientation. These decoder metadata fields are preserved but not yet applied by the develop path.
- Specified post-demosaic sensor-coordinate ordering, strict geometry validation, source provenance and inverse coordinate mapping; no rendering implementation or image-quality claim is added.

## 2027-01-02 — Native RAW geometry contract

- Documented the next sensor-coordinate stage for ActiveArea, crop, masked optical-black areas and all eight EXIF orientation states.
- Required checked rectangle validation, explicit crop precedence, post-demosaic transform ordering and output-to-sensor mapping. No geometry runtime implementation is claimed yet.

### Fixed — DNG fractional crop safety (2027-01-02)

- Reject fractional/malformed, zero-denominator, incomplete and unresolved/out-of-bounds `DefaultCropOrigin` and `DefaultCropSize` values because the pinned Rawler 0.8.0 decoder truncates RATIONAL values through `f32` when producing integer geometry; RawSpeed independently rejects fractional crop coordinates.
- Added regression coverage for Rawler's conversion behavior and NewDay's fail-closed crop validation.


### Fixed — 2027-01-02

- Made RAW output-mask validity queries overflow-safe for publicly constructed transforms with malformed rectangles near `u32::MAX`; added a regression test.


### Added — RAW geometry validity propagation (2027-01-02)

- Merged PR #92 (`133f81d8c86f492504e6882db1084a87c1ae8938`): checked post-demosaic crop/orientation geometry, output-space masked-region validity, and a `DevelopedRawTileSource` adapter for CPU graph tiles.
- CPU tile validity is distinct from alpha and survives ROI cropping, CPU cache serialization and graph propagation. GPU masked inputs remain rejected until GPU resident buffers/cache transport validity metadata.
- Exact-head Rust/GPU CI `53340550823` and five-camera fixture CI `53340550785` passed before merge.

### Added — GPU validity-plane transport foundation (2027-01-02)

- Added `GpuValidityPlane` as a separate R32Float resource with canonical binary values, bounds-safe queries, backend upload and strict readback validation.
- Kept validity independent from RGBA alpha. This is a low-level transport slice only; resident graph integration, cache identity, aggregate allocation accounting and GPU masked-input enablement remain open.
