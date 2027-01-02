//! Checked post-demosaic RAW geometry.
//!
//! Geometry is applied only after sensor-domain normalization and demosaic. The
//! transform retains an output-to-sensor mapping so masks, ROIs and metadata can
//! continue to refer to the immutable decoded sensor coordinate system.

use crate::{
    engine::{EngineError, LinearRgbImage},
    raw::{Orientation, RawDngTagValue, RawMetadata, RawRect},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RawGeometryCropSource {
    FullSensor,
    ActiveArea,
    DecoderRecommendedCrop,
    DngDefaultCrop,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RawGeometryError {
    ImageDimensionsMismatch,
    InvalidRectangle,
    RecommendedCropOutsideActiveArea,
    MaskedAreaIntersectsVisibleArea,
    UnsupportedOrientation,
    UnsupportedDngCropRepresentation,
    InvalidOutput(EngineError),
}

impl std::fmt::Display for RawGeometryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for RawGeometryError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RawGeometryTransform {
    /// Visible sensor rectangle before orientation. Always in decoded sensor coordinates.
    pub sensor_region: RawRect,
    pub crop_source: RawGeometryCropSource,
    pub orientation: Orientation,
    pub output_width: u32,
    pub output_height: u32,
}

impl RawGeometryTransform {
    /// Map an output pixel coordinate to the original decoded sensor coordinate.
    pub fn output_to_sensor(&self, x: u32, y: u32) -> Option<(u32, u32)> {
        if x >= self.output_width || y >= self.output_height {
            return None;
        }
        let w = self.sensor_region.width;
        let h = self.sensor_region.height;
        let (local_x, local_y) = match self.orientation {
            Orientation::Normal => (x, y),
            Orientation::MirrorHorizontal => (w.checked_sub(1 + x)?, y),
            Orientation::Rotate180 => (w.checked_sub(1 + x)?, h.checked_sub(1 + y)?),
            Orientation::MirrorVertical => (x, h.checked_sub(1 + y)?),
            Orientation::Transpose => (y, x),
            Orientation::Rotate90 => (y, h.checked_sub(1 + x)?),
            Orientation::Transverse => (w.checked_sub(1 + y)?, h.checked_sub(1 + x)?),
            Orientation::Rotate270 => (w.checked_sub(1 + y)?, x),
            Orientation::Unknown => return None,
        };
        if local_x >= w || local_y >= h {
            return None;
        }
        Some((
            self.sensor_region.x.checked_add(local_x)?,
            self.sensor_region.y.checked_add(local_y)?,
        ))
    }
}

fn rect_is_valid(rect: RawRect, width: u32, height: u32) -> bool {
    rect.width > 0
        && rect.height > 0
        && u64::from(rect.x) + u64::from(rect.width) <= u64::from(width)
        && u64::from(rect.y) + u64::from(rect.height) <= u64::from(height)
}

fn contains(outer: RawRect, inner: RawRect) -> bool {
    u64::from(inner.x) >= u64::from(outer.x)
        && u64::from(inner.y) >= u64::from(outer.y)
        && u64::from(inner.x) + u64::from(inner.width)
            <= u64::from(outer.x) + u64::from(outer.width)
        && u64::from(inner.y) + u64::from(inner.height)
            <= u64::from(outer.y) + u64::from(outer.height)
}

fn intersects(a: RawRect, b: RawRect) -> bool {
    u64::from(a.x) < u64::from(b.x) + u64::from(b.width)
        && u64::from(b.x) < u64::from(a.x) + u64::from(a.width)
        && u64::from(a.y) < u64::from(b.y) + u64::from(b.height)
        && u64::from(b.y) < u64::from(a.y) + u64::from(a.height)
}

/// Rawler 0.8.0 converts TIFF RATIONAL crop values to usize through f32 and
/// truncates fractional values. Integer-pixel geometry cannot safely consume
/// that silently rounded rectangle, so reject fractional or malformed DNG crop
/// tags until NewDay has a sub-pixel crop/resampling contract.
fn validate_dng_crop_tags(metadata: &RawMetadata) -> Result<bool, RawGeometryError> {
    let origin = metadata.dng_tags.iter().find(|tag| tag.tag == 50_719);
    let size = metadata.dng_tags.iter().find(|tag| tag.tag == 50_720);
    if origin.is_none() && size.is_none() {
        return Ok(false);
    }
    let (Some(origin), Some(size)) = (origin, size) else {
        return Err(RawGeometryError::UnsupportedDngCropRepresentation);
    };
    fn valid_pair(value: &RawDngTagValue) -> bool {
        match value {
            RawDngTagValue::Short(values) => values.len() == 2,
            RawDngTagValue::Long(values) => values.len() == 2,
            RawDngTagValue::Rational(values) => {
                values.len() == 2
                    && values.iter().all(|value| {
                        value.denominator != 0 && value.numerator % value.denominator == 0
                    })
            }
            _ => false,
        }
    }
    if !valid_pair(&origin.value) || !valid_pair(&size.value) {
        return Err(RawGeometryError::UnsupportedDngCropRepresentation);
    }
    Ok(true)
}

/// Resolve checked sensor geometry without allocating or transforming pixel data.
///
/// This metadata-only entry point lets camera fixture audits validate the exact
/// ActiveArea/crop/orientation contract on full-resolution RAW files cheaply.
pub fn resolve_raw_geometry(
    metadata: &RawMetadata,
) -> Result<RawGeometryTransform, RawGeometryError> {
    let sensor_width = metadata.width;
    let sensor_height = metadata.height;
    if sensor_width == 0 || sensor_height == 0 {
        return Err(RawGeometryError::InvalidRectangle);
    }
    let full = RawRect {
        x: 0,
        y: 0,
        width: sensor_width,
        height: sensor_height,
    };
    let active = metadata.active_area.unwrap_or(full);
    if !rect_is_valid(active, sensor_width, sensor_height) {
        return Err(RawGeometryError::InvalidRectangle);
    }
    let has_dng_default_crop = validate_dng_crop_tags(metadata)?;
    if has_dng_default_crop && metadata.recommended_crop.is_none() {
        return Err(RawGeometryError::UnsupportedDngCropRepresentation);
    }
    let (region, crop_source) = if let Some(crop) = metadata.recommended_crop {
        if !rect_is_valid(crop, sensor_width, sensor_height) {
            return Err(RawGeometryError::InvalidRectangle);
        }
        if !contains(active, crop) {
            return Err(RawGeometryError::RecommendedCropOutsideActiveArea);
        }
        let source = if has_dng_default_crop {
            RawGeometryCropSource::DngDefaultCrop
        } else {
            RawGeometryCropSource::DecoderRecommendedCrop
        };
        (crop, source)
    } else if metadata.active_area.is_some() {
        (active, RawGeometryCropSource::ActiveArea)
    } else {
        (full, RawGeometryCropSource::FullSensor)
    };

    for &masked in &metadata.masked_areas {
        if !rect_is_valid(masked, sensor_width, sensor_height) {
            return Err(RawGeometryError::InvalidRectangle);
        }
        if intersects(region, masked) {
            // Do not silently paint over optical-black data or reinterpret it as crop.
            // A later explicit mask policy can handle partial overlaps safely.
            return Err(RawGeometryError::MaskedAreaIntersectsVisibleArea);
        }
    }

    let (output_width, output_height) = match metadata.orientation {
        Orientation::Normal
        | Orientation::MirrorHorizontal
        | Orientation::Rotate180
        | Orientation::MirrorVertical => (region.width, region.height),
        Orientation::Transpose
        | Orientation::Rotate90
        | Orientation::Transverse
        | Orientation::Rotate270 => (region.height, region.width),
        Orientation::Unknown => return Err(RawGeometryError::UnsupportedOrientation),
    };
    Ok(RawGeometryTransform {
        sensor_region: region,
        crop_source,
        orientation: metadata.orientation,
        output_width,
        output_height,
    })
}

/// Apply resolved geometry to a full-size scene-linear RGB image. Geometry is
/// metadata-first so full-resolution camera fixtures can validate it without
/// allocating a full RGB frame.
pub fn apply_raw_geometry(
    image: LinearRgbImage,
    metadata: &RawMetadata,
) -> Result<(LinearRgbImage, RawGeometryTransform), RawGeometryError> {
    if image.width() != metadata.width || image.height() != metadata.height {
        return Err(RawGeometryError::ImageDimensionsMismatch);
    }
    let transform = resolve_raw_geometry(metadata)?;
    let sensor_width = metadata.width;
    let output_width = transform.output_width;
    let output_height = transform.output_height;
    let capacity = usize::try_from(u64::from(output_width) * u64::from(output_height))
        .map_err(|_| RawGeometryError::InvalidRectangle)?;
    let mut pixels = Vec::with_capacity(capacity);
    for y in 0..output_height {
        for x in 0..output_width {
            let (sensor_x, sensor_y) = transform
                .output_to_sensor(x, y)
                .ok_or(RawGeometryError::UnsupportedOrientation)?;
            let index = usize::try_from(
                u64::from(sensor_y) * u64::from(sensor_width) + u64::from(sensor_x),
            )
            .map_err(|_| RawGeometryError::InvalidRectangle)?;
            pixels.push(image.pixels()[index]);
        }
    }
    let output = LinearRgbImage::new(output_width, output_height, pixels)
        .map_err(RawGeometryError::InvalidOutput)?;
    Ok((output, transform))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::raw::{LevelMap, RawMetadata};

    fn metadata(width: u32, height: u32, orientation: Orientation) -> RawMetadata {
        RawMetadata {
            make: "Test".into(),
            model: "Geometry".into(),
            width,
            height,
            bits_per_sample: 12,
            components_per_pixel: 1,
            cfa: None,
            black_levels: LevelMap {
                width: 1,
                height: 1,
                components: 1,
                values: vec![0.0],
            },
            white_levels: LevelMap {
                width: 1,
                height: 1,
                components: 1,
                values: vec![4095.0],
            },
            camera_white_balance: None,
            white_balance_rgb_applicable: false,
            xyz_to_camera: [[0.0; 3]; 4],
            color_matrices: Vec::new(),
            dng_tags: Vec::new(),
            active_area: None,
            recommended_crop: None,
            masked_areas: Vec::new(),
            orientation,
        }
    }

    fn image(width: u32, height: u32) -> LinearRgbImage {
        let pixels = (0..width * height)
            .map(|v| [v as f32, v as f32 + 100.0, v as f32 + 200.0])
            .collect();
        LinearRgbImage::new(width, height, pixels).unwrap()
    }

    #[test]
    fn all_eight_orientations_preserve_exact_pixel_order_and_inverse_mapping() {
        let orientations = [
            Orientation::Normal,
            Orientation::MirrorHorizontal,
            Orientation::Rotate180,
            Orientation::MirrorVertical,
            Orientation::Transpose,
            Orientation::Rotate90,
            Orientation::Transverse,
            Orientation::Rotate270,
        ];
        for orientation in orientations {
            let meta = metadata(3, 2, orientation);
            let (out, transform) = apply_raw_geometry(image(3, 2), &meta).unwrap();
            let swapped = matches!(
                orientation,
                Orientation::Transpose
                    | Orientation::Rotate90
                    | Orientation::Transverse
                    | Orientation::Rotate270
            );
            assert_eq!(
                (out.width(), out.height()),
                if swapped { (2, 3) } else { (3, 2) }
            );
            for y in 0..out.height() {
                for x in 0..out.width() {
                    let (sx, sy) = transform.output_to_sensor(x, y).unwrap();
                    assert_eq!(
                        out.pixels()[(y * out.width() + x) as usize][0],
                        (sy * 3 + sx) as f32
                    );
                }
            }
            assert_eq!(transform.output_to_sensor(out.width(), 0), None);
        }
    }

    #[test]
    fn active_area_and_recommended_crop_keep_absolute_sensor_mapping() {
        let mut meta = metadata(6, 5, Orientation::Normal);
        meta.active_area = Some(RawRect {
            x: 1,
            y: 1,
            width: 4,
            height: 3,
        });
        meta.recommended_crop = Some(RawRect {
            x: 2,
            y: 1,
            width: 2,
            height: 3,
        });
        let (out, transform) = apply_raw_geometry(image(6, 5), &meta).unwrap();
        assert_eq!((out.width(), out.height()), (2, 3));
        assert_eq!(
            transform.crop_source,
            RawGeometryCropSource::DecoderRecommendedCrop
        );
        assert_eq!(transform.output_to_sensor(0, 0), Some((2, 1)));
        assert_eq!(transform.output_to_sensor(1, 2), Some((3, 3)));
    }

    #[test]
    fn non_zero_crop_origin_maps_exact_pixels_for_all_orientations() {
        let orientations = [
            Orientation::Normal,
            Orientation::MirrorHorizontal,
            Orientation::Rotate180,
            Orientation::MirrorVertical,
            Orientation::Transpose,
            Orientation::Rotate90,
            Orientation::Transverse,
            Orientation::Rotate270,
        ];
        for orientation in orientations {
            let mut meta = metadata(6, 5, orientation);
            meta.active_area = Some(RawRect {
                x: 1,
                y: 1,
                width: 4,
                height: 3,
            });
            meta.recommended_crop = Some(RawRect {
                x: 2,
                y: 1,
                width: 2,
                height: 3,
            });

            let (out, transform) = apply_raw_geometry(image(6, 5), &meta).unwrap();
            let swaps_dimensions = matches!(
                orientation,
                Orientation::Transpose
                    | Orientation::Rotate90
                    | Orientation::Transverse
                    | Orientation::Rotate270
            );
            assert_eq!(
                (out.width(), out.height()),
                if swaps_dimensions { (3, 2) } else { (2, 3) }
            );

            for y in 0..out.height() {
                for x in 0..out.width() {
                    let (sensor_x, sensor_y) =
                        transform.output_to_sensor(x, y).unwrap();
                    assert!((2..4).contains(&sensor_x));
                    assert!((1..4).contains(&sensor_y));
                    let expected = (sensor_y * 6 + sensor_x) as f32;
                    assert_eq!(
                        out.pixels()[(y * out.width() + x) as usize][0],
                        expected,
                        "orientation {orientation:?}, output ({x}, {y})"
                    );
                }
            }
        }
    }

    #[test]
    fn rejects_crop_outside_active_area_and_mask_overlap() {
        let mut meta = metadata(6, 5, Orientation::Normal);
        meta.active_area = Some(RawRect {
            x: 1,
            y: 1,
            width: 4,
            height: 3,
        });
        meta.recommended_crop = Some(RawRect {
            x: 0,
            y: 1,
            width: 2,
            height: 2,
        });
        assert_eq!(
            apply_raw_geometry(image(6, 5), &meta),
            Err(RawGeometryError::RecommendedCropOutsideActiveArea)
        );
        meta.recommended_crop = None;
        meta.masked_areas = vec![RawRect {
            x: 2,
            y: 2,
            width: 1,
            height: 1,
        }];
        assert_eq!(
            apply_raw_geometry(image(6, 5), &meta),
            Err(RawGeometryError::MaskedAreaIntersectsVisibleArea)
        );
    }

    #[test]
    fn dng_default_crop_tags_are_reported_as_the_crop_provenance() {
        let mut meta = metadata(6, 5, Orientation::Normal);
        meta.active_area = Some(RawRect {
            x: 1,
            y: 1,
            width: 4,
            height: 3,
        });
        meta.recommended_crop = Some(RawRect {
            x: 2,
            y: 1,
            width: 2,
            height: 3,
        });
        meta.dng_tags = vec![
            crate::raw::RawDngTag {
                tag: 50_719,
                value: crate::raw::RawDngTagValue::Short(vec![1, 0]),
            },
            crate::raw::RawDngTag {
                tag: 50_720,
                value: crate::raw::RawDngTagValue::Short(vec![2, 3]),
            },
        ];
        let transform = resolve_raw_geometry(&meta).unwrap();
        assert_eq!(transform.crop_source, RawGeometryCropSource::DngDefaultCrop);
        assert_eq!(transform.sensor_region, meta.recommended_crop.unwrap());
        meta.recommended_crop = None;
        assert_eq!(
            resolve_raw_geometry(&meta),
            Err(RawGeometryError::UnsupportedDngCropRepresentation)
        );
    }

    #[test]
    fn fractional_or_malformed_dng_crop_rationals_fail_closed() {
        let mut meta = metadata(8, 6, Orientation::Normal);
        meta.active_area = Some(RawRect {
            x: 1,
            y: 1,
            width: 6,
            height: 4,
        });
        meta.recommended_crop = Some(RawRect {
            x: 1,
            y: 1,
            width: 6,
            height: 4,
        });
        meta.dng_tags = vec![
            crate::raw::RawDngTag {
                tag: 50_719,
                value: RawDngTagValue::Rational(vec![
                    crate::raw::RawRational {
                        numerator: 1,
                        denominator: 2,
                    },
                    crate::raw::RawRational {
                        numerator: 0,
                        denominator: 1,
                    },
                ]),
            },
            crate::raw::RawDngTag {
                tag: 50_720,
                value: RawDngTagValue::Rational(vec![
                    crate::raw::RawRational {
                        numerator: 6,
                        denominator: 1,
                    },
                    crate::raw::RawRational {
                        numerator: 4,
                        denominator: 1,
                    },
                ]),
            },
        ];
        assert_eq!(
            resolve_raw_geometry(&meta),
            Err(RawGeometryError::UnsupportedDngCropRepresentation)
        );

        meta.dng_tags[0].value = RawDngTagValue::Rational(vec![
            crate::raw::RawRational {
                numerator: 0,
                denominator: 1,
            },
            crate::raw::RawRational {
                numerator: 0,
                denominator: 1,
            },
        ]);
        assert!(resolve_raw_geometry(&meta).is_ok());

        meta.dng_tags[0].value = RawDngTagValue::Rational(vec![
            crate::raw::RawRational {
                numerator: 0,
                denominator: 0,
            },
            crate::raw::RawRational {
                numerator: 0,
                denominator: 1,
            },
        ]);
        assert_eq!(
            resolve_raw_geometry(&meta),
            Err(RawGeometryError::UnsupportedDngCropRepresentation)
        );

        meta.dng_tags[0].value = RawDngTagValue::Rational(vec![
            crate::raw::RawRational {
                numerator: 1,
                denominator: 0,
            },
            crate::raw::RawRational {
                numerator: 0,
                denominator: 1,
            },
        ]);
        assert_eq!(
            resolve_raw_geometry(&meta),
            Err(RawGeometryError::UnsupportedDngCropRepresentation)
        );
    }

    #[test]
    fn geometry_metadata_can_be_resolved_without_allocating_pixels() {
        let mut meta = metadata(6, 5, Orientation::Rotate90);
        meta.active_area = Some(RawRect {
            x: 1,
            y: 1,
            width: 4,
            height: 3,
        });
        let transform = resolve_raw_geometry(&meta).unwrap();
        assert_eq!((transform.output_width, transform.output_height), (3, 4));
        assert_eq!(transform.output_to_sensor(0, 0), Some((1, 3)));
        assert_eq!(transform.output_to_sensor(2, 3), Some((4, 1)));
    }

    #[test]
    fn rejects_unknown_orientation_and_dimension_mismatch() {
        let meta = metadata(3, 2, Orientation::Unknown);
        assert_eq!(
            apply_raw_geometry(image(3, 2), &meta),
            Err(RawGeometryError::UnsupportedOrientation)
        );
        let meta = metadata(4, 2, Orientation::Normal);
        assert_eq!(
            apply_raw_geometry(image(3, 2), &meta),
            Err(RawGeometryError::ImageDimensionsMismatch)
        );
    }
}
