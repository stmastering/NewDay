//! Optional ICC RGB-float transforms powered by Little CMS.
//!
//! Buffers passed here are encoded coordinates in the source ICC profile.
//! This module does not decode transfer curves or declare a scene-linear working
//! space; those remain explicit graph operations owned by NewDay.

use lcms2::{
    ColorSpaceSignature, Error as LcmsError, Intent, PixelFormat, Profile, ThreadContext,
    Transform,
};

type RgbTransform = Transform<[f32; 3], [f32; 3], ThreadContext>;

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

        let transform = Transform::new_context(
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

    /// Convert a complete image buffer in place.
    ///
    /// Inputs are fully validated before processing. Work is performed on a
    /// temporary copy and only committed after Little CMS returns finite output,
    /// so invalid input or output cannot leave a partially transformed image.
    /// No clipping is applied: valid transforms may produce values outside 0..=1.
    pub fn apply(&self, pixels: &mut [[f32; 3]]) -> Result<(), IccError> {
        for (pixel, channels) in pixels.iter().enumerate() {
            for (channel, value) in channels.iter().enumerate() {
                if !value.is_finite() {
                    return Err(IccError::NonFiniteInput { pixel, channel });
                }
            }
        }

        let mut converted = pixels.to_vec();
        for chunk in converted.chunks_mut(u32::MAX as usize) {
            self.transform.transform_in_place(chunk);
        }

        for (pixel, channels) in converted.iter().enumerate() {
            for (channel, value) in channels.iter().enumerate() {
                if !value.is_finite() {
                    return Err(IccError::NonFiniteOutput { pixel, channel });
                }
            }
        }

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
        let transform = RgbFloatTransform::from_icc(
            &profile,
            &profile,
            RenderingIntent::RelativeColorimetric,
        )
        .unwrap();

        let mut pixels = [[0.0, 0.18, 1.0], [1.25, -0.02, 0.5], [0.03, 0.7, 0.9]];
        let original = pixels;
        transform.apply(&mut pixels).unwrap();

        for (actual, expected) in pixels.iter().flatten().zip(original.iter().flatten()) {
            assert!((actual - expected).abs() < 1e-4, "{actual} != {expected}");
        }
    }

    #[test]
    fn rejects_non_rgb_profiles() {
        let context = ThreadContext::new();
        let gray = Profile::new_gray(
            &lcms2::CIExyY::D50,
            &lcms2::ToneCurve::linear(&context).unwrap(),
        );
        let gray = gray.unwrap().icc().unwrap();
        let rgb = srgb_profile_bytes();

        assert!(matches!(
            RgbFloatTransform::from_icc(&gray, &rgb, RenderingIntent::Perceptual),
            Err(IccError::SourceProfileIsNotRgb(ColorSpaceSignature::GrayData))
        ));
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
        let transform = RgbFloatTransform::from_icc(
            &profile,
            &profile,
            RenderingIntent::Perceptual,
        )
        .unwrap();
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
