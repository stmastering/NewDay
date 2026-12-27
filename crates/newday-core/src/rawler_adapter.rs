//! Optional adapter from rawler's decoded sensor buffer into NewDay's RAW contract.
//!
//! The adapter deliberately avoids rawler's `apply_scaling` and `develop` helpers.
//! Sensor integers and black/white metadata cross the boundary independently.

use crate::raw::{
    CfaColor, CfaPattern, LevelMap, Orientation, RawDecoder, RawError, RawFrame, RawMetadata,
    RawRect,
};
use rawler::rawimage::{RawImageData, RawPhotometricInterpretation};

#[derive(Debug, Default, Clone, Copy)]
pub struct RawlerDecoder;

impl RawlerDecoder {
    fn rect(value: rawler::imgop::Rect) -> Result<RawRect, RawError> {
        let x = u32::try_from(value.x()).map_err(|_| RawError::InvalidArea)?;
        let y = u32::try_from(value.y()).map_err(|_| RawError::InvalidArea)?;
        let width = u32::try_from(value.width()).map_err(|_| RawError::InvalidArea)?;
        let height = u32::try_from(value.height()).map_err(|_| RawError::InvalidArea)?;
        Ok(RawRect {
            x,
            y,
            width,
            height,
        })
    }

    fn level_maps(image: &rawler::RawImage) -> Result<(LevelMap, LevelMap), RawError> {
        let black_values = image.blacklevel.as_vec();
        let black = LevelMap {
            width: u8::try_from(image.blacklevel.width).map_err(|_| RawError::InvalidLevelMap)?,
            height: u8::try_from(image.blacklevel.height).map_err(|_| RawError::InvalidLevelMap)?,
            components: u8::try_from(image.blacklevel.cpp)
                .map_err(|_| RawError::InvalidLevelMap)?,
            values: black_values,
        };

        let mut white_values = image.whitelevel.as_vec();
        let components = image.cpp;
        if components == 1 {
            let first = *white_values.first().ok_or(RawError::InvalidLevelMap)?;
            // For a single-plane mosaic, only a uniform decoder white level can be
            // represented without inventing a CFA-to-white-level channel mapping.
            if white_values.iter().any(|value| *value != first) {
                return Err(RawError::InvalidLevelMap);
            }
            white_values.truncate(1);
        } else {
            if white_values.len() < components {
                return Err(RawError::InvalidLevelMap);
            }
            white_values.truncate(components);
        }
        let white = LevelMap {
            width: 1,
            height: 1,
            components: u8::try_from(white_values.len()).map_err(|_| RawError::InvalidLevelMap)?,
            values: white_values,
        };
        Ok((black, white))
    }

    fn cfa(image: &rawler::RawImage) -> Result<Option<CfaPattern>, RawError> {
        let RawPhotometricInterpretation::Cfa(config) = &image.photometric else {
            return Ok(None);
        };
        let width = u8::try_from(config.cfa.width).map_err(|_| RawError::InvalidCfa)?;
        let height = u8::try_from(config.cfa.height).map_err(|_| RawError::InvalidCfa)?;
        let mut cells = Vec::with_capacity(usize::from(width) * usize::from(height));
        for y in 0..usize::from(height) {
            for x in 0..usize::from(width) {
                cells.push(match config.cfa.cfa_color_at(y, x) {
                    rawler::cfa::CFAColor::RED => CfaColor::Red,
                    rawler::cfa::CFAColor::GREEN | rawler::cfa::CFAColor::FUJI_GREEN => {
                        CfaColor::Green
                    }
                    rawler::cfa::CFAColor::BLUE => CfaColor::Blue,
                    _ => CfaColor::Extra,
                });
            }
        }
        Ok(Some(CfaPattern {
            width,
            height,
            cells,
        }))
    }
}

impl RawDecoder for RawlerDecoder {
    fn name(&self) -> &'static str {
        "rawler 0.8.0"
    }

    fn decode_sensor(&self, path: &std::path::Path) -> Result<RawFrame, RawError> {
        let image =
            rawler::decode_file(path).map_err(|error| RawError::Decoder(error.to_string()))?;
        let cfa = Self::cfa(&image)?;
        let (black_levels, white_levels) = Self::level_maps(&image)?;
        let samples = match image.data {
            RawImageData::Integer(data) => data,
            RawImageData::Float(_) => return Err(RawError::UnsupportedSampleFormat),
        };
        let camera_white_balance = image.wb_coeffs;
        let camera_white_balance = camera_white_balance
            .iter()
            .all(|value| value.is_finite() && *value > 0.0)
            .then_some(camera_white_balance);
        let orientation = match image.orientation {
            rawler::Orientation::Normal => Orientation::Normal,
            rawler::Orientation::HorizontalFlip => Orientation::MirrorHorizontal,
            rawler::Orientation::Rotate180 => Orientation::Rotate180,
            rawler::Orientation::VerticalFlip => Orientation::MirrorVertical,
            rawler::Orientation::Transpose => Orientation::Transpose,
            rawler::Orientation::Rotate90 => Orientation::Rotate90,
            rawler::Orientation::Transverse => Orientation::Transverse,
            rawler::Orientation::Rotate270 => Orientation::Rotate270,
            rawler::Orientation::Unknown => Orientation::Unknown,
        };
        let metadata = RawMetadata {
            make: image.make,
            model: image.model,
            width: u32::try_from(image.width).map_err(|_| RawError::InvalidDimensions)?,
            height: u32::try_from(image.height).map_err(|_| RawError::InvalidDimensions)?,
            bits_per_sample: u8::try_from(image.bps).map_err(|_| RawError::InvalidBitDepth(0))?,
            components_per_pixel: u8::try_from(image.cpp)
                .map_err(|_| RawError::InvalidComponentCount(0))?,
            cfa,
            black_levels,
            white_levels,
            camera_white_balance,
            xyz_to_camera: image.xyz_to_cam,
            active_area: image.active_area.map(Self::rect).transpose()?,
            recommended_crop: image.crop_area.map(Self::rect).transpose()?,
            masked_areas: image
                .blackareas
                .into_iter()
                .map(Self::rect)
                .collect::<Result<_, _>>()?,
            orientation,
        };
        let frame = RawFrame { metadata, samples };
        frame.validate()?;
        Ok(frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn level_maps_preserve_spatial_black_levels() {
        let black = LevelMap {
            width: 2,
            height: 2,
            components: 1,
            values: vec![64.0, 65.0, 66.0, 67.0],
        };
        assert_eq!(black.value_at(1, 1, 0), Some(67.0));
    }
}
