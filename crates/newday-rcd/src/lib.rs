//! Safe Rust adapter around the GPL-3.0-only RCD demosaicing implementation.
//!
//! The C implementation is isolated in this crate so the rest of NewDay can keep
//! its unsafe-code-forbidden policy. Input mosaics and output RGB are caller-owned;
//! the C algorithm writes only the 4-pixel-safe interior and preserves caller-provided
//! bilinear edge pixels.

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RcdError {
    InvalidDimensions,
    InvalidBufferLength,
    UnsupportedBayerPattern,
    NonFiniteSample,
    AllocationFailed,
    NonFiniteOutput { pixel: usize, channel: usize },
    NativeStatus(i32),
}

impl fmt::Display for RcdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for RcdError {}

unsafe extern "C" {
    fn newday_rcd_demosaic(
        raw: *const f32,
        rgb: *mut f32,
        width: u32,
        height: u32,
        cfa_pattern: *const u8,
    ) -> i32;
}

fn is_bayer_pattern(cfa: &[u8; 4]) -> bool {
    let diagonal =
        (cfa[0] == 0 && cfa[3] == 2 || cfa[0] == 2 && cfa[3] == 0) && cfa[1] == 1 && cfa[2] == 1;
    let off_diagonal =
        cfa[0] == 1 && cfa[3] == 1 && (cfa[1] == 0 && cfa[2] == 2 || cfa[1] == 2 && cfa[2] == 0);
    diagonal || off_diagonal
}

/// Apply RCD to an existing RGB image.
///
/// raw contains normalized, scene-linear Bayer samples. rgb must already contain
/// a usable edge fallback (NewDay passes its bilinear result). The upstream algorithm
/// has a four-pixel support radius; dimensions smaller than 9 pixels in either axis
/// are returned unchanged.
pub fn demosaic_in_place(
    raw: &[f32],
    rgb: &mut [[f32; 3]],
    width: u32,
    height: u32,
    cfa: &[u8; 4],
) -> Result<(), RcdError> {
    if width == 0 || height == 0 {
        return Err(RcdError::InvalidDimensions);
    }

    let pixel_count = (width as usize)
        .checked_mul(height as usize)
        .ok_or(RcdError::InvalidDimensions)?;
    if pixel_count > i32::MAX as usize || width > i32::MAX as u32 || height > i32::MAX as u32 {
        return Err(RcdError::InvalidDimensions);
    }
    if raw.len() != pixel_count || rgb.len() != pixel_count {
        return Err(RcdError::InvalidBufferLength);
    }
    if !is_bayer_pattern(cfa) {
        return Err(RcdError::UnsupportedBayerPattern);
    }
    if raw
        .iter()
        .chain(rgb.iter().flatten())
        .any(|sample| !sample.is_finite())
    {
        return Err(RcdError::NonFiniteSample);
    }

    // RCD uses a 9x9 neighbourhood around each reconstructed centre. The caller's
    // bilinear fallback is sufficient for smaller images.
    if width < 9 || height < 9 {
        return Ok(());
    }

    // SAFETY: all pointers refer to validated, uniquely borrowed contiguous slices;
    // dimensions and CFA pattern are checked above. The native implementation writes
    // only within the output slice and does not retain any pointer after returning.
    let status = unsafe {
        newday_rcd_demosaic(
            raw.as_ptr(),
            rgb.as_mut_ptr().cast::<f32>(),
            width,
            height,
            cfa.as_ptr(),
        )
    };

    match status {
        1 => {
            for (pixel_index, pixel) in rgb.iter().enumerate() {
                if let Some(channel) = pixel.iter().position(|sample| !sample.is_finite()) {
                    return Err(RcdError::NonFiniteOutput {
                        pixel: pixel_index,
                        channel,
                    });
                }
            }
            Ok(())
        }
        0 => Err(RcdError::AllocationFailed),
        status => Err(RcdError::NativeStatus(status)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_bad_buffer_lengths_without_calling_native_code() {
        let raw = [0.5; 4];
        let mut rgb = [[0.0; 3]; 3];
        assert_eq!(
            demosaic_in_place(&raw, &mut rgb, 2, 2, &[0, 1, 1, 2]),
            Err(RcdError::InvalidBufferLength)
        );
    }

    #[test]
    fn accepts_all_four_bayer_phases() {
        for cfa in [[0, 1, 1, 2], [2, 1, 1, 0], [1, 0, 2, 1], [1, 2, 0, 1]] {
            let raw = vec![0.5; 64];
            let mut rgb = vec![[0.5, 0.5, 0.5]; 64];
            assert_eq!(demosaic_in_place(&raw, &mut rgb, 8, 8, &cfa), Ok(()));
        }
    }

    #[test]
    fn rejects_non_bayer_patterns() {
        let raw = vec![0.5; 64];
        let mut rgb = vec![[0.5, 0.5, 0.5]; 64];
        assert_eq!(
            demosaic_in_place(&raw, &mut rgb, 8, 8, &[0, 1, 2, 3]),
            Err(RcdError::UnsupportedBayerPattern)
        );
    }
}
