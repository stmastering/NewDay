# NewDay — current engineering handoff

Updated: 2027-01-02  
Repository: https://github.com/stmastering/NewDay  
Current integration branch: `work/raw-geometry-stage-v2`  
Current branch head at handoff: `b6081cfe0118f29f93ea321a95455532a6c7923c` (newer CI/documentation commits may follow this snapshot; always re-fetch the branch head before continuing).

## Project direction

NewDay is a non-commercial, Windows-first, non-destructive photo editor. The engine is being developed in Rust. RapidRAW is an architectural reference for RAW/GPU pipeline design, not the product identity or a codebase to rename NewDay into.

Use existing open-source code, libraries, models and weights where technically suitable. Check each component's licence, attribution, model-use and redistribution requirements; non-commercial intent does not automatically remove those obligations. Keep unsupported RAW/profile cases explicit and fail closed rather than inventing camera color.

## Repository and merge safety

- `main` was last verified at `59abfbf84de86c5c84bff89e20110824df9b25cb`; it has not been changed by this work.
- PR #90 (`work/native-camera-profile-v1`) is an ancestor of PR #91 (`work/native-raw-color-validation-v1`).
- PR #91 is an ancestor of `work/raw-geometry-stage-v2`; the geometry branch is 37 commits ahead of PR #91's current head and 108 commits ahead of `main`.
- Do not create a third overlapping PR. Once the exact current geometry-branch head passes full CI, fast-forward PR #91's head branch to that verified commit, update its title/body, and merge the consolidated PR with a squash commit. Then verify whether GitHub marks PR #90 merged as an ancestor; if not, close PR #90 as superseded with a link to the consolidated merge.
- Never merge while CI is pending, cancelled, or failing. Re-fetch the exact PR head SHA and its checks immediately before merge.

## Implemented RAW work on the integration branch

### Native camera-profile path

- Opt-in `native-raw-develop` is separate from embedded-DNG `raw-develop`.
- Native profile adapter requires one Standard A (17) and one D65 (21) three-plane matrix with decoder-camera-database provenance.
- DNGVersion tag 50706 is rejected in the native adapter so embedded DNG continues through the DNG develop path.
- White balance is applied before demosaic; native output stops at unclipped scene-linear working RGB.
- Five-camera metadata comparison with LibRaw is metadata-only. It does not prove rendered color accuracy. The native profile path remains experimental pending neutral/chart captures and per-stage golden tests.

### Post-demosaic geometry v2

- `raw_geometry` is called from both DNG and opt-in native RAW develop paths after demosaic, camera-to-working conversion and scene-linear exposure.
- ActiveArea, DNG DefaultCrop, decoder RecommendedCrop, MaskedAreas and orientation are distinct metadata inputs.
- DNG tags 50719/50720 are parsed as DefaultCropOrigin/DefaultCropSize. Origin is relative to ActiveArea and translated to decoded sensor coordinates.
- Crop precedence is DNG DefaultCrop, decoder RecommendedCrop, ActiveArea, then full frame.
- Invalid, empty, overflowing, fractional or out-of-bounds DNG crop metadata is rejected rather than silently rounded/clamped.
- MaskedAreas are validated independently in sensor coordinates; they do not shrink visible crop.
- All eight EXIF orientations are lossless pixel permutations. `GeometryTransform::output_to_sensor()` maps output pixels back to decoded sensor coordinates.
- Geometry is after demosaic by design: cropping the Bayer mosaic early could change CFA phase and truncate the demosaic halo.

## Validation status

- Synthetic geometry tests cover crop precedence, rectangle bounds, all eight orientation permutations, inverse sensor mapping, MaskedAreas separation and preservation of negative/HDR scene-linear values.
- An end-to-end DNG develop test covers tags 50719/50720 and verifies the output crop dimensions and sensor-coordinate transform.
- Full-resolution Canon/Nikon/Sony geometry golden fixtures are not yet available or validated.
- Exact-head Windows CI must pass formatting, isolated cancellation regression, DNG feature-isolation check, serial workspace tests, Clippy and GPU feature checks. The workflow now uses `Swatinem/rust-cache@v2` and no longer has the redundant always-true scope gate.
- Previous workflow runs on intermediate commits were cancelled or failed during formatting. They are not evidence of a passing current head.

## Current product limitations

- Native RAW color path is experimental; no universal Canon/Nikon/Sony color-accuracy claim is justified.
- No complete DCP interpretation (including all ForwardMatrix, CameraCalibration, ReductionMatrix and four-plane cases).
- Raster input decode exists, but raster writing/export is not implemented.
- No display/tone transform or output ICC embedding.
- No finished desktop UI, non-destructive document/history, catalog or installer.

## Next steps

1. Finish full CI on the exact current branch head; fix every formatting, compile, test, Clippy or GPU failure before proceeding.
2. Fast-forward PR #91 to the verified geometry branch head, update its description and confirm the final PR checks.
3. Squash-merge the consolidated PR into `main`; verify the resulting main SHA, workflow status and PR #90/#91 state. Do not leave overlapping open PRs.
4. Add full-resolution geometry golden fixtures for supported Canon, Nikon and Sony camera models, including orientation and crop metadata. Record exact model/firmware/compression and fixture licence.
5. Propagate `GeometryTransform` into ROI, masks, cache identity and export metadata.
6. Continue the RAW pipeline toward a tagged raster writer, display transform and output ICC embedding; do not describe the current scene-linear stage as a finished editor.

## Documentation discipline

For each material implementation, bug fix, CI/PR state change or milestone, update the relevant documentation in the same branch. At minimum keep `ROADMAP.md`, `RAW_PIPELINE.md`, `CORE_READINESS_AUDIT.md`, `CHANGELOG.md` and this handoff consistent. Distinguish implemented code, synthetic tests, exact-head CI and real-camera validation; never present one as evidence for another.
