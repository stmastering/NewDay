//! Optional ICC RGB-float transforms powered by Little CMS.
//!
//! Buffers passed here are encoded coordinates in the source ICC profile.
//! This module does not decode transfer curves or declare a scene-linear working
//! space; those remain explicit graph operations owned by NewDay.

use lcms2::{
    ColorSpaceSignature, Error as LcmsError, Intent, PixelFormat, Profile, ThreadContext, Transform,
};

type RgbTransform = Transform<[f32; 3], [f32; 3], ThreadContext>;

/// Create the standard sRGB ICC profile as bytes using a context-owned LCMS profile.
pub fn srgb_profile_bytes() -> Result<Vec<u8>, IccError> {
    let context = ThreadContext::new();
    let profile = Profile::new_srgb_context(&context);
    Ok(profile.icc()?)
}

/// Create a linear-light sRGB matrix/TRC profile (D65, sRGB primaries, gamma 1.0).
///
/// This is a declared scene-linear working space. It is not the encoded sRGB profile:
/// its transfer curves are linear, while the sRGB primaries and D65 white point remain.
pub fn linear_srgb_profile_bytes() -> Result<Vec<u8>, IccError> {
    let context = ThreadContext::new();
    let white_point = lcms2::CIExyY {
        x: 0.3127,
        y: 0.3290,
        Y: 1.0,
    };
    let primaries = lcms2::CIExyYTRIPLE {
        Red: lcms2::CIExyY {
            x: 0.640,
            y: 0.330,
            Y: 1.0,
        },
        Green: lcms2::CIExyY {
            x: 0.300,
            y: 0.600,
            Y: 1.0,
        },
        Blue: lcms2::CIExyY {
            x: 0.150,
            y: 0.060,
            Y: 1.0,
        },
    };
    let linear_curve = lcms2::ToneCurve::new(1.0);
    let profile = Profile::new_rgb_context(
        &context,
        &white_point,
        &primaries,
        &[&linear_curve, &linear_curve, &linear_curve],
    )?;
    Ok(profile.icc()?)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderingIntent {
    Perceptual,
    RelativeColorimetric,
    Saturation,
    AbsoluteColorimetric,
}

impl From<RenderingIntent> for Intent {
    fn from(value: RenderingIntent) -> Self {
        match value {
            RenderingIntent::Perceptual => Self::Perceptual,
            RenderingIntent::RelativeColorimetric => Self::RelativeColorimetric,
            RenderingIntent::Saturation => Self::Saturation,
            RenderingIntent::AbsoluteColorimetric => Self::AbsoluteColorimetric,
        }
    }
}

#[derive(Debug)]
pub enum IccError {
    Lcms(LcmsError),
    SourceProfileIsNotRgb(ColorSpaceSignature),
    DestinationProfileIsNotRgb(ColorSpaceSignature),
    BufferLengthMismatch { source: usize, destination: usize },
    NonFiniteInput { pixel: usize, channel: usize },
    NonFiniteOutput { pixel: usize, channel: usize },
}

impl std::fmt::Display for IccError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for IccError {}

impl From<LcmsError> for IccError {
    fn from(value: LcmsError) -> Self {
        Self::Lcms(value)
    }
}

/// A reusable RGB-float ICC transform.
///
/// Context and profiles stay owned by the adapter. The transform is declared first
/// so Rust drops it before the profile handles and thread context it was built with.
/// The context-aware Little CMS API makes this object movable between worker threads;
/// its cached transform is intentionally not shared concurrently.
pub struct RgbFloatTransform {
    transform: RgbTransform,
    _source_profile: Profile<ThreadContext>,
    _destination_profile: Profile<ThreadContext>,
    _context: ThreadContext,
}

impl std::fmt::Debug for RgbFloatTransform {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RgbFloatTransform").finish_non_exhaustive()
    }
}

impl RgbFloatTransform {
    /// Build a transform from two complete ICC profile byte streams.
    ///
    /// Both profiles must describe RGB device spaces. Pixel values are interpreted
    /// according to those profiles' TRCs; this is not a generic scene-linear matrix.
    pub fn from_icc(
        source_profile: &[u8],
        destination_profile: &[u8],
        intent: RenderingIntent,
    ) -> Result<Self, IccError> {
        let context = ThreadContext::new();
        let source = Profile::new_icc_context(&context, source_profile)?;
        let destination = Profile::new_icc_context(&context, destination_profile)?;

        let source_space = source.color_space();
        if source_space != ColorSpaceSignature::RgbData {
            return Err(IccError::SourceProfileIsNotRgb(source_space));
        }

        let destination_space = destination.color_space();
        if destination_space != ColorSpaceSignature::RgbData {
            return Err(IccError::DestinationProfileIsNotRgb(destination_space));
        }

        let transform: RgbTransform = Transform::new_context(
            &context,
            &source,
            PixelFormat::RGB_FLT,
            &destination,
            PixelFormat::RGB_FLT,
            intent.into(),
        )?;

        Ok(Self {
            transform,
            _source_profile: source,
            _destination_profile: destination,
            _context: context,
        })
    }

    /// Convert between separate RGB-float buffers.
    ///
    /// The output slice must have the same number of pixels as the input. All
    /// input channels are validated before any destination write. If a non-finite
    /// output is detected, the destination tile is invalid and must be discarded.
    /// This out-of-place form lets graph nodes write into their output allocation
    /// without cloning a full image.
    pub fn transform_into(
        &self,
        source: &[[f32; 3]],
        destination: &mut [[f32; 3]],
    ) -> Result<(), IccError> {
        if source.len() != destination.len() {
            return Err(IccError::BufferLengthMismatch {
                source: source.len(),
                destination: destination.len(),
            });
        }

        for (pixel, channels) in source.iter().enumerate() {
            for (channel, value) in channels.iter().enumerate() {
                if !value.is_finite() {
                    return Err(IccError::NonFiniteInput { pixel, channel });
                }
            }
        }

        for (source_chunk, destination_chunk) in source
            .chunks(u32::MAX as usize)
            .zip(destination.chunks_mut(u32::MAX as usize))
        {
            self.transform
                .transform_pixels(source_chunk, destination_chunk);
        }

        for (pixel, channels) in destination.iter().enumerate() {
            for (channel, value) in channels.iter().enumerate() {
                if !value.is_finite() {
                    return Err(IccError::NonFiniteOutput { pixel, channel });
                }
            }
        }

        Ok(())
    }

    /// Convert a complete image buffer in place, committing only a valid result.
    ///
    /// This convenience method uses a temporary copy to preserve the original
    /// image if validation fails. Tile-based graph execution should prefer
    /// `transform_into` and discard its output tile if an error is returned.
    /// No clipping is applied: valid transforms may produce values outside 0..=1.
    pub fn apply(&self, pixels: &mut [[f32; 3]]) -> Result<(), IccError> {
        let mut converted = vec![[0.0; 3]; pixels.len()];
        self.transform_into(pixels, &mut converted)?;
        pixels.copy_from_slice(&converted);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn srgb_profile_bytes() -> Vec<u8> {
        let context = ThreadContext::new();
        Profile::new_srgb_context(&context).icc().unwrap()
    }

    #[test]
    fn s_rgb_profile_transform_preserves_float_samples() {
        let profile = srgb_profile_bytes();
        let transform =
            RgbFloatTransform::from_icc(&profile, &profile, RenderingIntent::RelativeColorimetric)
                .unwrap();

        let mut pixels = [[0.0, 0.18, 1.0], [1.25, -0.02, 0.5], [0.03, 0.7, 0.9]];
        let original = pixels;
        transform.apply(&mut pixels).unwrap();

        for (actual, expected) in pixels.iter().flatten().zip(original.iter().flatten()) {
            assert!((*actual - *expected).abs() < 1e-4, "{actual} != {expected}");
        }
    }

    #[test]
    fn linear_srgb_working_profile_decodes_srgb_transfer_curve() {
        let source = super::srgb_profile_bytes().unwrap();
        let destination = linear_srgb_profile_bytes().unwrap();
        let transform = RgbFloatTransform::from_icc(
            &source,
            &destination,
            RenderingIntent::RelativeColorimetric,
        )
        .unwrap();

        let mut pixels = [[0.0, 0.18, 0.5], [1.0, 0.5, 0.18]];
        transform.apply(&mut pixels).unwrap();
        assert!((pixels[0][0] - 0.0).abs() < 1e-5);
        assert!((pixels[0][1] - 0.0272118).abs() < 2e-4);
        assert!((pixels[0][2] - 0.2140411).abs() < 2e-4);
        assert!((pixels[1][0] - 1.0).abs() < 1e-4);
    }

    #[test]
    fn rejects_non_rgb_profiles() {
        let gray_curve = lcms2::ToneCurve::new(1.0);
        let gray = Profile::new_gray(lcms2::CIExyY::d50(), &gray_curve)
            .unwrap()
            .icc()
            .unwrap();
        let rgb = srgb_profile_bytes();

        assert!(matches!(
            RgbFloatTransform::from_icc(&gray, &rgb, RenderingIntent::Perceptual),
            Err(IccError::SourceProfileIsNotRgb(
                ColorSpaceSignature::GrayData
            ))
        ));
    }

    #[test]
    fn transform_into_writes_out_of_place_and_rejects_bad_lengths() {
        let profile = srgb_profile_bytes();
        let transform =
            RgbFloatTransform::from_icc(&profile, &profile, RenderingIntent::Perceptual).unwrap();
        let source = [[0.1, 0.3, 0.8], [1.2, 0.0, -0.1]];
        let mut destination = [[9.0; 3]; 2];

        transform.transform_into(&source, &mut destination).unwrap();
        for (actual, expected) in destination.iter().flatten().zip(source.iter().flatten()) {
            assert!((*actual - *expected).abs() < 1e-4);
        }

        let mut short_destination = [[7.0; 3]; 1];
        assert!(matches!(
            transform.transform_into(&source, &mut short_destination),
            Err(IccError::BufferLengthMismatch {
                source: 2,
                destination: 1
            })
        ));
        assert_eq!(short_destination, [[7.0; 3]]);
    }

    #[test]
    fn rejects_invalid_profile_bytes() {
        assert!(matches!(
            RgbFloatTransform::from_icc(&[0_u8; 32], &[0_u8; 32], RenderingIntent::Perceptual),
            Err(IccError::Lcms(_))
        ));
    }

    #[test]
    fn non_finite_input_does_not_mutate_the_buffer() {
        let profile = srgb_profile_bytes();
        let transform =
            RgbFloatTransform::from_icc(&profile, &profile, RenderingIntent::Perceptual).unwrap();
        let mut pixels = [[0.2, 0.3, 0.4], [f32::NAN, 0.5, 0.6]];
        let original = pixels;

        assert!(matches!(
            transform.apply(&mut pixels),
            Err(IccError::NonFiniteInput {
                pixel: 1,
                channel: 0
            })
        ));
        assert_eq!(pixels[0], original[0]);
        assert!(pixels[1][0].is_nan());
        assert_eq!(pixels[1][1..], original[1][1..]);
    }
}
