# RAW pipeline contract

## Required stages

1. Container parsing and metadata extraction.
2. Sensor sample unpacking with original bit depth and decoder provenance.
3. Black/white level normalization, preserving per-channel/per-row/per-tile metadata where present.
4. Sensor-domain corrections (masked pixels, bad pixels, linearization and camera-specific corrections as applicable).
5. Demosaic selected by CFA and quality tier.
6. Camera white balance in the correct sensor/channel domain.
7. Camera characterization (DCP or validated matrix/profile path).
8. Conversion into the declared scene-linear working space.
9. Shared image graph for exposure, tone, color, local adjustments and output rendering.

Do not apply display gamma, creative tone curves or output ICC conversion to sensor samples. Do not silently clamp highlights during normalization.

## Decoder candidate

`rawler` 0.8.0 is integrated behind the optional `rawler-decoder` feature as the first pure-Rust adapter. Its published camera
matrix lists Nikon D850 12-bit and 14-bit as supported. Version 0.8.0 is LGPL-2.1 and
requires Rust 1.89, so adopting it means deliberately raising the workspace MSRV from
1.78. The decoder exposes sensor data and metadata (including active/crop areas,
orientation, black/white levels, CFA interpretation and camera matrices); the adapter
must preserve these rather than call the library's `apply_scaling` or `develop` helpers
at the ingestion boundary. This is a candidate decision, not a claim that NEF fixtures
have already been validated. See `docs/THIRD_PARTY.md`.

## Decoder adapter

The `RawDecoder` trait returns unpacked sensor samples and metadata only. An implementation must state whether samples are cropped, whether optical-black margins are included, how CFA phase is represented, how black/white levels are sourced, and how orientation is represented. Decoder warnings must remain observable.

The core validates dimensions, bit depth, interleaved sample count, repeating CFA geometry, spatial black/white level maps, white-balance values, active/recommended areas and masked sensor areas. Level maps retain their own repeating width, height and component count; no assumption is made that black level is one scalar or four Bayer values. The core also provides an unclipped black-subtracted/white-normalized float conversion. The rawler adapter currently accepts integer sensor buffers; float DNG buffers are reported as unsupported rather than coerced.

## Nikon D850 validation matrix

A future fixture corpus must include, where legally available:

- 12-bit and 14-bit NEF;
- uncompressed and lossless-compressed variants;
- high-ISO and low-ISO scenes;
- saturated highlights and deep shadows;
- neutral/color chart and fine repeating detail;
- embedded preview and EXIF metadata.

Compare sensor metadata and unpacked sample statistics separately from rendered RGB. Then compare demosaic, white balance, camera profile, tone curve and output transform independently. The in-camera JPEG is a useful appearance reference, not a linear sensor ground truth.

## Current implementation status

Implemented: decoder trait, general repeating CFA model, spatial/component level maps, sensor areas/orientation, sample layout and validation tests, plus unclipped sensor normalization.

Not implemented: LibRaw/rawler adapter, NEF decoding, CFA unpacking, demosaic, DCP parsing, camera matrix interpolation, D850 fixture tests or rendering.
