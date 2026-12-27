# Color management

## Invariants

- Every image buffer has an explicit color context: primaries/white point, transfer function, scene/display reference, and profile identity where applicable.
- RAW sensor samples are not RGB and carry no RGB transfer function.
- Exposure and scene-referred operations run in linear-light data.
- Display encoding is applied once, at the display/output boundary.
- ICC conversion is an explicit operation with source profile, destination profile, rendering intent and black-point compensation policy.
- A missing/invalid profile follows a documented fallback policy and is surfaced to the caller; it is never silently treated as a known embedded profile.
- Histograms declare their measurement domain (sensor, scene-linear, working RGB, or display RGB).

## Intended pipeline

```text
RAW sensor -> demosaic -> camera characterization -> scene-linear working RGB
Raster file -> decode transfer -> source ICC -> scene-linear working RGB
scene-linear working RGB -> display transform -> monitor ICC -> display
scene-linear working RGB -> output transform -> embedded/export ICC -> file
```

The exact working primaries and white point are still to be fixed before the full color pipeline. The core provides linear-sRGB and encoded-sRGB types plus the IEC sRGB transfer functions. These types do not by themselves define conversion from arbitrary camera or embedded ICC profiles.

## Implementation boundary

Little CMS is integrated behind the optional `icc-lcms2` Cargo feature using the pinned `lcms2` 6.3.0 Rust wrapper and Little CMS 2.19.1. The adapter owns its thread context, source/destination RGB ICC profile handles and reusable RGB float transform. It validates that both profiles are RGB, supports perceptual, relative-colorimetric, saturation and absolute-colorimetric intents, and applies transforms transactionally without clamping the result. `engine::icc::IccTransformNode` reuses the CMM transform and writes encoded RGB tiles directly into caller-owned output buffers, avoiding a full-image clone. The convenience in-place method remains transactional. The context-aware transform can move to a worker thread; its cache is not shared concurrently.

**Important input contract:** `RgbFloatTransform::apply` expects RGB values expressed in the *source profile's device coordinates*, including that profile's transfer characteristics. It does not automatically decode sRGB, convert scene-linear sRGB, or choose a working space. Do not feed `LinearRgbImage` into this adapter as if its values were encoded profile values. The caller must explicitly prepare pixels in the source profile domain and explicitly handle the output domain. This prevents accidental double transfer decoding or hidden tone changes.

Remaining work: connect tile requests to the scheduler and tile cache; declare and generate the scene-linear working profile; add explicit raster decode/encode stages; decide black-point compensation and adaptation flags; key a transform cache by profile-byte fingerprints, intent, flags and pixel format; handle malformed/missing embedded profiles through a surfaced fallback policy. The adapter is the CMM integration boundary, not the complete color-management pipeline.

No AgX or implicit tone mapper is part of this design.
