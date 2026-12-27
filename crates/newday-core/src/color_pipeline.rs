//! Explicit raster/working/display ICC pipeline adapters.
use crate::color::{EncodedSrgb, LinearSrgb};
use crate::icc::{IccError, RenderingIntent, RgbFloatTransform};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TransferFunction {
    Linear,
    Srgb,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SceneReference {
    SceneReferred,
    DisplayReferred,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ColorSpace {
    pub name: &'static str,
    pub transfer: TransferFunction,
    pub reference: SceneReference,
}
pub const SCENE_LINEAR_SRGB: ColorSpace = ColorSpace {
    name: "scene-linear-sRGB",
    transfer: TransferFunction::Linear,
    reference: SceneReference::SceneReferred,
};
pub const ENCODED_SRGB: ColorSpace = ColorSpace {
    name: "sRGB",
    transfer: TransferFunction::Srgb,
    reference: SceneReference::DisplayReferred,
};
#[derive(Debug)]
pub enum ColorPipelineError {
    Icc(IccError),
    LengthMismatch { source: usize, destination: usize },
}
impl std::fmt::Display for ColorPipelineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for ColorPipelineError {}
impl From<IccError> for ColorPipelineError {
    fn from(value: IccError) -> Self {
        Self::Icc(value)
    }
}
/// Decode only the sRGB transfer curve. Extended-range values are preserved.
pub fn decode_srgb(pixels: &[[f32; 3]]) -> Vec<LinearSrgb> {
    pixels
        .iter()
        .map(|p| LinearSrgb(p.map(crate::color::srgb_decode)))
        .collect()
}
/// Encode only the sRGB transfer curve. No clipping or tone mapping is applied.
pub fn encode_srgb(pixels: &[LinearSrgb]) -> Vec<EncodedSrgb> {
    pixels
        .iter()
        .map(|p| EncodedSrgb(p.0.map(crate::color::srgb_encode)))
        .collect()
}
/// Transform profile-encoded RGB into a separate destination buffer.
pub fn transform_icc(
    transform: &RgbFloatTransform,
    source: &[[f32; 3]],
    destination: &mut [[f32; 3]],
) -> Result<(), ColorPipelineError> {
    if source.len() != destination.len() {
        return Err(ColorPipelineError::LengthMismatch {
            source: source.len(),
            destination: destination.len(),
        });
    }
    transform.transform_into(source, destination)?;
    Ok(())
}
pub fn build_icc_transform(
    source_profile: &[u8],
    destination_profile: &[u8],
    intent: RenderingIntent,
) -> Result<RgbFloatTransform, ColorPipelineError> {
    Ok(RgbFloatTransform::from_icc(
        source_profile,
        destination_profile,
        intent,
    )?)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn raster_srgb_decode_encode_are_explicit_and_unclamped() {
        let encoded = [[0.0, 0.18, 1.0], [1.2, -0.02, 0.5]];
        let linear = decode_srgb(&encoded);
        assert!(linear[1].0[0] > 1.0);
        let round_trip = encode_srgb(&linear);
        for (actual, expected) in round_trip
            .iter()
            .flat_map(|p| p.0)
            .zip(encoded.iter().flatten())
        {
            assert!((actual - expected).abs() < 1e-5);
        }
    }
    #[test]
    fn color_spaces_declare_transfer_and_reference() {
        assert_eq!(SCENE_LINEAR_SRGB.transfer, TransferFunction::Linear);
        assert_eq!(SCENE_LINEAR_SRGB.reference, SceneReference::SceneReferred);
        assert_eq!(ENCODED_SRGB.transfer, TransferFunction::Srgb);
    }
}
