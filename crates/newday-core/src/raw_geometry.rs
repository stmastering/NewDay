//! Post-demosaic RAW geometry with an explicit mapping back to sensor coordinates.
//!
//! Geometry is intentionally separate from sensor normalization and CFA demosaic.
//! The returned pixels are scene-linear and are not clipped or display-encoded.

use crate::{
    engine::{EngineError, LinearRgbImage},
    raw::{Orientation, RawRect},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CropSource {
    FullFrame,
    ActiveArea,
    DngDefaultCrop,
    DecoderRecommendedCrop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SensorPoint {
    pub x: u32,
    pub y: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GeometryRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl GeometryRect {
    pub fn from_raw(rect: RawRect) -> Self {
        Self {
            x: rect.x,
            y: rect.y,
            width: rect.width,
            height: rect.height,
        }
    }

    pub fn right(self) -> Option<u32> {
        self.x.checked_add(self.width)
    }

    pub fn bottom(self) -> Option<u32> {
        self.y.checked_add(self.height)
    }

    pub fn validate_within(self, width: u32, height: u32) -> Result<(), GeometryError> {
        let right = self.right().ok_or(GeometryError::RectangleOverflow)?;
        let bottom = self.bottom().ok_or(GeometryError::RectangleOverflow)?;
        if self.width == 0 || self.height == 0 {
            return Err(GeometryError::EmptyRectangle);
        }
        if right > width || bottom > height {
            return Err(GeometryError::RectangleOutOfBounds {
                rect: self,
                width,
                height,
            });
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GeometrySettings {
    /// Optional decoder-provided active sensor area. If absent, the full frame is used.
    pub active_area: Option<GeometryRect>,
    /// Optional DNG DefaultCrop rectangle already translated to full sensor coordinates.
    pub dng_default_crop: Option<GeometryRect>,
    /// Optional decoder-recommended crop already translated to full sensor coordinates.
    pub decoder_recommended_crop: Option<GeometryRect>,
    /// Optional metadata describing masked optical-black areas in sensor coordinates.
    /// These are provenance only; they do not shrink visible geometry.
    pub masked_areas: Vec<GeometryRect>,
    /// Orientation from the source metadata. Unknown is rejected, not treated as Normal.
    pub orientation: Orientation,
}

impl Default for GeometrySettings {
    fn default() -> Self {
        Self {
            active_area: None,
            dng_default_crop: None,
            decoder_recommended_crop: None,
            masked_areas: Vec::new(),
            orientation: Orientation::Normal,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GeometryTransform {
    /// Rectangle in decoded sensor coordinates selected before orientation.
    pub sensor_crop: GeometryRect,
    /// Why the selected visible bounds were chosen.
    pub crop_source: CropSource,
    /// Orientation applied after crop, from source metadata.
    pub orientation: Orientation,
    /// Output image dimensions after the crop and orientation.
    pub output_width: u32,
    pub output_height: u32,
}

impl GeometryTransform {
    /// Map an output pixel coordinate back to its original decoded sensor pixel.
    pub fn output_to_sensor(self, x: u32, y: u32) -> Result<SensorPoint, GeometryError> {
        if x >= self.output_width || y >= self.output_height {
            return Err(GeometryError::OutputCoordinateOutOfBounds {
                x,
                y,
                width: self.output_width,
                height: self.output_height,
            });
        }

        let (crop_x, crop_y) = match self.orientation {
            Orientation::Normal => (x, y),
            Orientation::MirrorHorizontal => (self.sensor_crop.width - 1 - x, y),
            Orientation::Rotate180 => (
                self.sensor_crop.width - 1 - x,
                self.sensor_crop.height - 1 - y,
            ),
            Orientation::MirrorVertical => (x, self.sensor_crop.height - 1 - y),
            Orientation::Transpose => (y, x),
            Orientation::Rotate90 => (y, self.sensor_crop.height - 1 - x),
            Orientation::Transverse => (
                self.sensor_crop.width - 1 - y,
                self.sensor_crop.height - 1 - x,
            ),
            Orientation::Rotate270 => (self.sensor_crop.width - 1 - y, x),
            Orientation::Unknown => return Err(GeometryError::UnknownOrientation),
        };

        Ok(SensorPoint {
            x: self.sensor_crop.x + crop_x,
            y: self.sensor_crop.y + crop_y,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GeometryError {
    EmptyRectangle,
    RectangleOverflow,
    RectangleOutOfBounds {
        rect: GeometryRect,
        width: u32,
        height: u32,
    },
    ActiveAreaDoesNotContainCrop,
    OutputCoordinateOutOfBounds {
        x: u32,
        y: u32,
        width: u32,
        height: u32,
    },
    UnknownOrientation,
    InvalidImage(EngineError),
}

impl std::fmt::Display for GeometryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for GeometryError {}

/// Choose and apply crop/orientation to scene-linear RGB after demosaic.
///
/// Precedence: DNG DefaultCrop, then decoder RecommendedCrop, then ActiveArea,
/// then full frame. An explicit crop must be wholly inside ActiveArea. No
/// implicit intersection is performed because it would conceal malformed metadata.
pub fn apply_geometry(
    image: &LinearRgbImage,
    settings: GeometrySettings,
) -> Result<(LinearRgbImage, GeometryTransform), GeometryError> {
    let width = image.width();
    let height = image.height();
    // Validate masked-area metadata independently of the visible crop. These
    // rectangles remain in sensor coordinates and must not redefine image bounds.
    for area in &settings.masked_areas {
        area.validate_within(width, height)?;
    }
    if width == 0 || height == 0 {
        return Err(GeometryError::EmptyRectangle);
    }

    let full = GeometryRect {
        x: 0,
        y: 0,
        width,
        height,
    };
    let active = settings.active_area.unwrap_or(full);
    active.validate_within(width, height)?;

    let (crop, crop_source) = if let Some(crop) = settings.dng_default_crop {
        (crop, CropSource::DngDefaultCrop)
    } else if let Some(crop) = settings.decoder_recommended_crop {
        (crop, CropSource::DecoderRecommendedCrop)
    } else if settings.active_area.is_some() {
        (active, CropSource::ActiveArea)
    } else {
        (full, CropSource::FullFrame)
    };
    crop.validate_within(width, height)?;

    let active_right = active.right().ok_or(GeometryError::RectangleOverflow)?;
    let active_bottom = active.bottom().ok_or(GeometryError::RectangleOverflow)?;
    let crop_right = crop.right().ok_or(GeometryError::RectangleOverflow)?;
    let crop_bottom = crop.bottom().ok_or(GeometryError::RectangleOverflow)?;
    if crop.x < active.x
        || crop.y < active.y
        || crop_right > active_right
        || crop_bottom > active_bottom
    {
        return Err(GeometryError::ActiveAreaDoesNotContainCrop);
    }

    if settings.orientation == Orientation::Unknown {
        return Err(GeometryError::UnknownOrientation);
    }

    let (output_width, output_height) = match settings.orientation {
        Orientation::Transpose
        | Orientation::Rotate90
        | Orientation::Transverse
        | Orientation::Rotate270 => (crop.height, crop.width),
        _ => (crop.width, crop.height),
    };

    let capacity = usize::try_from(u64::from(output_width) * u64::from(output_height))
        .map_err(|_| GeometryError::RectangleOverflow)?;
    let mut pixels = vec![[0.0_f32; 3]; capacity];

    for y in 0..crop.height {
        for x in 0..crop.width {
            let (output_x, output_y) = match settings.orientation {
                Orientation::Normal => (x, y),
                Orientation::MirrorHorizontal => (crop.width - 1 - x, y),
                Orientation::Rotate180 => (crop.width - 1 - x, crop.height - 1 - y),
                Orientation::MirrorVertical => (x, crop.height - 1 - y),
                Orientation::Transpose => (y, x),
                Orientation::Rotate90 => (crop.height - 1 - y, x),
                Orientation::Transverse => (crop.height - 1 - y, crop.width - 1 - x),
                Orientation::Rotate270 => (y, crop.width - 1 - x),
                Orientation::Unknown => return Err(GeometryError::UnknownOrientation),
            };
            let source_index = (crop.y + y) as usize * width as usize + (crop.x + x) as usize;
            let destination_index = output_y as usize * output_width as usize + output_x as usize;
            pixels[destination_index] = image.pixels()[source_index];
        }
    }

    let output = LinearRgbImage::new(output_width, output_height, pixels)
        .map_err(GeometryError::InvalidImage)?;
    let transform = GeometryTransform {
        sensor_crop: crop,
        crop_source,
        orientation: settings.orientation,
        output_width,
        output_height,
    };
    Ok((output, transform))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_image() -> LinearRgbImage {
        // Asymmetric values make mirrors, rotations and transpositions observable.
        LinearRgbImage::new(
            3,
            2,
            vec![
                [1.0, 0.0, 0.0],
                [2.0, 0.0, 0.0],
                [3.0, 0.0, 0.0],
                [4.0, 0.0, 0.0],
                [5.0, 0.0, 0.0],
                [6.0, 0.0, 0.0],
            ],
        )
        .unwrap()
    }

    fn settings(orientation: Orientation) -> GeometrySettings {
        GeometrySettings {
            orientation,
            ..GeometrySettings::default()
        }
    }

    #[test]
    fn full_frame_is_identity_and_maps_to_sensor() {
        let (image, transform) =
            apply_geometry(&test_image(), settings(Orientation::Normal)).unwrap();
        assert_eq!((image.width(), image.height()), (3, 2));
        assert_eq!(image.pixels()[0][0], 1.0);
        assert_eq!(image.pixels()[5][0], 6.0);
        assert_eq!(
            transform.output_to_sensor(2, 1).unwrap(),
            SensorPoint { x: 2, y: 1 }
        );
        assert_eq!(transform.crop_source, CropSource::FullFrame);
    }

    #[test]
    fn active_area_crop_uses_sensor_coordinates_and_explicit_precedence() {
        let settings = GeometrySettings {
            active_area: Some(GeometryRect {
                x: 1,
                y: 0,
                width: 2,
                height: 2,
            }),
            dng_default_crop: Some(GeometryRect {
                x: 1,
                y: 0,
                width: 1,
                height: 2,
            }),
            decoder_recommended_crop: Some(GeometryRect {
                x: 2,
                y: 0,
                width: 1,
                height: 2,
            }),
            masked_areas: Vec::new(),
            orientation: Orientation::Normal,
        };
        let (image, transform) = apply_geometry(&test_image(), settings).unwrap();
        assert_eq!((image.width(), image.height()), (1, 2));
        assert_eq!(image.pixels()[0][0], 2.0);
        assert_eq!(image.pixels()[1][0], 5.0);
        assert_eq!(transform.crop_source, CropSource::DngDefaultCrop);
        assert_eq!(
            transform.output_to_sensor(0, 1).unwrap(),
            SensorPoint { x: 1, y: 1 }
        );
    }

    #[test]
    fn decoder_crop_is_used_when_no_dng_crop_exists() {
        let settings = GeometrySettings {
            decoder_recommended_crop: Some(GeometryRect {
                x: 1,
                y: 0,
                width: 2,
                height: 2,
            }),
            ..GeometrySettings::default()
        };
        let (image, transform) = apply_geometry(&test_image(), settings).unwrap();
        assert_eq!((image.width(), image.height()), (2, 2));
        assert_eq!(image.pixels()[0][0], 2.0);
        assert_eq!(transform.crop_source, CropSource::DecoderRecommendedCrop);
    }

    #[test]
    fn rejects_active_area_that_does_not_contain_selected_crop() {
        let settings = GeometrySettings {
            active_area: Some(GeometryRect {
                x: 1,
                y: 0,
                width: 1,
                height: 2,
            }),
            dng_default_crop: Some(GeometryRect {
                x: 0,
                y: 0,
                width: 2,
                height: 2,
            }),
            ..GeometrySettings::default()
        };
        assert_eq!(
            apply_geometry(&test_image(), settings).unwrap_err(),
            GeometryError::ActiveAreaDoesNotContainCrop
        );
    }

    #[test]
    fn rejects_empty_overflowing_and_out_of_bounds_rectangles() {
        assert_eq!(
            GeometryRect {
                x: 0,
                y: 0,
                width: 0,
                height: 1
            }
            .validate_within(3, 2)
            .unwrap_err(),
            GeometryError::EmptyRectangle
        );
        assert_eq!(
            GeometryRect {
                x: u32::MAX,
                y: 0,
                width: 2,
                height: 1
            }
            .validate_within(u32::MAX, 2)
            .unwrap_err(),
            GeometryError::RectangleOverflow
        );
        assert!(matches!(
            GeometryRect {
                x: 2,
                y: 1,
                width: 2,
                height: 1
            }
            .validate_within(3, 2),
            Err(GeometryError::RectangleOutOfBounds { .. })
        ));
    }

    #[test]
    fn unknown_orientation_fails_closed() {
        assert_eq!(
            apply_geometry(&test_image(), settings(Orientation::Unknown)).unwrap_err(),
            GeometryError::UnknownOrientation
        );
    }

    #[test]
    fn every_orientation_is_a_lossless_permutation_with_inverse_mapping() {
        let source = test_image();
        let cases = [
            (
                Orientation::Normal,
                vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0],
                (3, 2),
            ),
            (
                Orientation::MirrorHorizontal,
                vec![3.0, 2.0, 1.0, 6.0, 5.0, 4.0],
                (3, 2),
            ),
            (
                Orientation::Rotate180,
                vec![6.0, 5.0, 4.0, 3.0, 2.0, 1.0],
                (3, 2),
            ),
            (
                Orientation::MirrorVertical,
                vec![4.0, 5.0, 6.0, 1.0, 2.0, 3.0],
                (3, 2),
            ),
            (
                Orientation::Transpose,
                vec![1.0, 4.0, 2.0, 5.0, 3.0, 6.0],
                (2, 3),
            ),
            (
                Orientation::Rotate90,
                vec![4.0, 1.0, 5.0, 2.0, 6.0, 3.0],
                (2, 3),
            ),
            (
                Orientation::Transverse,
                vec![6.0, 3.0, 5.0, 2.0, 4.0, 1.0],
                (2, 3),
            ),
            (
                Orientation::Rotate270,
                vec![3.0, 6.0, 2.0, 5.0, 1.0, 4.0],
                (2, 3),
            ),
        ];
        for (orientation, expected, dimensions) in cases {
            let (image, transform) = apply_geometry(&source, settings(orientation)).unwrap();
            assert_eq!(
                (image.width(), image.height()),
                dimensions,
                "{orientation:?}"
            );
            let actual: Vec<f32> = image.pixels().iter().map(|p| p[0]).collect();
            assert_eq!(actual, expected, "{orientation:?}");
            for y in 0..image.height() {
                for x in 0..image.width() {
                    let source_point = transform.output_to_sensor(x, y).unwrap();
                    let source_index =
                        source_point.y as usize * source.width() as usize + source_point.x as usize;
                    assert_eq!(
                        image.pixels()[y as usize * image.width() as usize + x as usize][0],
                        source.pixels()[source_index][0],
                        "{orientation:?} at {x},{y}"
                    );
                }
            }
        }
    }

    #[test]
    fn masked_area_metadata_is_not_treated_as_a_crop() {
        // This API intentionally has no masked-area crop input. Optical-black masks
        // stay in the sensor contract and cannot silently shrink visible bounds.
        let (image, transform) =
            apply_geometry(&test_image(), GeometrySettings::default()).unwrap();
        assert_eq!((image.width(), image.height()), (3, 2));
        assert_eq!(transform.crop_source, CropSource::FullFrame);
    }

    #[test]
    fn valid_masked_area_is_retained_as_sensor_metadata_without_changing_crop() {
        let settings = GeometrySettings {
            masked_areas: vec![GeometryRect {
                x: 0,
                y: 0,
                width: 1,
                height: 1,
            }],
            ..GeometrySettings::default()
        };
        let (image, transform) = apply_geometry(&test_image(), settings).unwrap();
        assert_eq!((image.width(), image.height()), (3, 2));
        assert_eq!(transform.crop_source, CropSource::FullFrame);
    }

    #[test]
    fn out_of_bounds_masked_area_is_rejected() {
        let settings = GeometrySettings {
            masked_areas: vec![GeometryRect {
                x: 2,
                y: 1,
                width: 2,
                height: 1,
            }],
            ..GeometrySettings::default()
        };
        assert!(matches!(
            apply_geometry(&test_image(), settings),
            Err(GeometryError::RectangleOutOfBounds { .. })
        ));
    }

    #[test]
    fn preserves_scene_linear_negative_and_hdr_values() {
        let source = LinearRgbImage::new(1, 2, vec![[-0.1, 0.2, 1.5], [2.0, 0.5, 0.1]]).unwrap();
        let (output, _) = apply_geometry(&source, GeometrySettings::default()).unwrap();
        assert_eq!(output.pixels(), source.pixels());
    }
}
