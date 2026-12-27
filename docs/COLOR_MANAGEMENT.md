# Color management

## Invariants

- Every image buffer has an explicit color context: primaries/white point, transfer function, scene/display reference, and profile identity where applicable.
- RAW sensor samples are not RGB and carry no RGB transfer function.
- Exposure and scene-referred operations run in linear-light data.
- Display encoding is applied once, at the display/output boundary.
- ICC conversion is an explicit operation with source profile, destination profile, rendering intent and black-point compensation policy.
- A missing/invalid profile follows a documented fallback policy and is surfaced to the caller; it is never silently treated as a known embedded profile.
- Histograms declare their measurement domain (sensor, scene-linear, working RGB, or display RGB).

## Implemented pipeline adapter

The optional `icc-lcms2` feature provides a context-owned Little CMS RGB-float transform. `color_pipeline` makes the additional stages explicit:

- `TransferFunction` distinguishes linear samples from sRGB-encoded samples.
- `SceneReference` distinguishes scene-referred data from display-referred coordinates.
- `SCENE_LINEAR_SRGB` and `ENCODED_SRGB` identify named pipeline boundaries.
- `decode_srgb` and `encode_srgb` convert only the sRGB transfer function and preserve extended-range values.
- `transform_icc` delegates profile-encoded RGB conversion to Little CMS into a separate destination buffer.
- `build_icc_transform` constructs a reusable transform for a chosen rendering intent.

The stages deliberately remain separate. A raster decoder must identify or assign a source profile and decode the file transfer curve before scene-linear processing. Display/export must perform the inverse sequence deliberately. Camera characterization (DCP/matrix and illuminant interpolation) is not an ICC display conversion.

Not yet implemented: production working-profile selection, persistent profile identities, complete black-point compensation policy, transform cache, embedded raster ICC parsing, and monitor/output integration.

## Intended pipeline

```text
RAW sensor -> demosaic -> camera characterization -> scene-linear working RGB
Raster file -> decode transfer -> source ICC -> scene-linear working RGB
scene-linear working RGB -> display transform -> monitor ICC -> display
scene-linear working RGB -> output transform -> embedded/export ICC -> file
```

No AgX or implicit tone mapper is used. Scene-linear values are not clamped.

See `docs/THIRD_PARTY.md` for dependency provenance and licensing.
