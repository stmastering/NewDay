# RCD upstream provenance

- Project: https://github.com/LuisSR/RCD-Demosaicing
- Upstream revision: 0aa9d6e234f55adb0abf55a82be371ad32dbc60d
- Source path: rcd_demosaicing.c
- Upstream source blob: a530d7c7c2580345c783210ae0ab8a2b079b59da
- Upstream author: Luis Sanz Rodríguez
- Upstream algorithm release: 2.3 (2017-11-25)
- License: GPL-3.0-only; complete upstream license text is kept in LICENSE.

## NewDay integration changes

The algorithm body is adapted behind the newday_rcd_demosaic C ABI and a safe Rust wrapper:

- Replaces dcraw globals/macros with explicit raw mosaic, RGB output, dimensions and a 2x2 CFA map.
- Uses normalized float samples rather than 16-bit dcraw image storage.
- Preserves caller-supplied bilinear pixels around the 4-pixel algorithm boundary.
- Removes the upstream 0..1 upper clamp to preserve NewDay scene-linear headroom; negative estimates are still clamped to zero.
- Keeps the RCD implementation in an optional GPL-3.0-only crate; NewDay core only links it with the rawtherapee-rcd feature.

The adaptation is not represented as an unmodified upstream drop-in. Keep this file and the original copyright/license header with future changes.
