# Raster I/O contract

## Decoder boundary

The optional `raster-image` feature uses image-rs 0.25.10 for JPEG, PNG, TIFF and WebP.
It is an encoded-raster adapter, not a RAW decoder. NEF/CR2/ARW and other sensor formats
remain on the separate RAW path.

The decoder returns a typed interleaved buffer and the metadata exposed by image-rs:

- gray, gray+alpha, RGB or RGBA;
- 8-bit, 16-bit or supported 32-bit float sample storage;
- ICC profile bytes, EXIF, XMP and IPTC payloads when the source decoder exposes them;
- source/original encoded color type, CICP color-space descriptors and EXIF orientation.

The decoder does not silently convert to 8-bit RGB, discard alpha, apply EXIF orientation,
apply a transfer curve, convert an embedded ICC profile, composite transparency or clip
sample values. The stored width/height and sample order describe the encoded pixel array.
`display_dimensions()` reports the dimensions after the retained orientation without
mutating that array.

## Color handling

Pixels remain in the source profile/device encoding. ICC bytes and CICP descriptions are
metadata for a later explicit color-management node. Raster decoding does not output
scene-linear RGB. Do not feed encoded raster samples into scene-linear exposure operations
until an explicit transfer/profile conversion has taken place.

When a file contains no usable ICC/CICP information, the decoder does not invent an
embedded profile. With both `raster-image` and `icc-lcms2` enabled, the caller can request
`RasterImage::to_linear_srgb`. It prefers the embedded RGB ICC profile and converts into
an LCMS-generated linear-sRGB profile. If the ICC profile is absent, the caller must
explicitly choose `RasterUnprofiledPolicy::AssumeSrgb`; `Reject` is the safer strict mode.

The resulting `RasterLinearImage` holds scene-linear RGB and straight, unassociated alpha.
Integer alpha is normalized to 0..=1; float alpha is preserved. RGB is not clamped and may
contain negative values or highlight headroom. The conversion currently accepts RGB/RGBA
8-bit, 16-bit and float buffers. Grayscale and CMYK source layouts are rejected rather
than converted by guesswork. RAW sensor buffers still follow the separate sensor,
demosaic and camera-characterization pipeline.

## Safety and memory limits

`RasterDecodeLimits` sets strict maximum width and height and a maximum decoded-byte
budget. The decoder's reported decoded byte count is checked before materializing pixels,
and image-rs receives allocation/dimension limits. The underlying image-rs allocation
limit is best-effort for codecs that cannot account for every intermediate allocation;
it is not a hard process-wide memory sandbox. The image-rs 0.25.10 release notes also
warn that some decoders may panic on malicious input. Applications should treat files
from untrusted sources as hostile: decode away from the UI thread, enforce document-level
memory budgets, and use process isolation when a hard failure boundary is required.
NewDay does not yet provide a separate decoder process or a process-wide memory sandbox.

## Current limits

- The decoder is still behind an opt-in Cargo feature; default builds stay lightweight.
- JPEG/PNG/TIFF/WebP are supported; additional formats require explicit feature and license review.
- Animation/frame-sequence policy, multipage TIFF page selection and orientation-applied
  rendered variants are not implemented.
- Decode tests cover RGB8 PNG, 16-bit grayscale PNG, JPEG/TIFF/WebP smoke paths, dimension limits and malformed input.
- ICC integration tests cover embedded-profile use, explicit sRGB fallback, transfer-curve decoding, straight alpha preservation and unprofiled rejection.
- Raster writing/encoding is not yet implemented.
