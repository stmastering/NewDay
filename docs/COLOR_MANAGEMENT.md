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

The exact working primaries and white point will be fixed before the first full color pipeline implementation. The initial Rust core only provides strongly named linear-sRGB and encoded-sRGB types plus the IEC sRGB transfer functions. These are not a replacement for ICC transforms or camera profiles.

## Implementation boundary

Little CMS is the preferred ICC CMM candidate. Keep it behind a narrow adapter so profile handles and native resources do not leak into graph nodes. Cache transforms by source/destination profile fingerprints, intent, flags and pixel format. Profile bytes, not pointer addresses, define persistent cache identity.

No AgX or implicit tone mapper is part of this design.
