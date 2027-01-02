//! Typed extraction of DNG camera-profile metadata.
//!
//! This module preserves DNG matrix domains and calibration illuminants without
//! applying an unverified camera-to-working-space transform. Matrix interpolation,
//! hue/saturation maps, look tables and rendering remain separate future stages.

use crate::raw::{RawDngTag, RawDngTagValue, RawRect};

pub const CFA_PLANE_COLOR_TAG: u16 = 50_710;
const DNG_VERSION_TAG: u16 = 50_706;
const COLOR_MATRIX_1: u16 = 50_721;
const COLOR_MATRIX_2: u16 = 50_722;
const CAMERA_CALIBRATION_1: u16 = 50_723;
const CAMERA_CALIBRATION_2: u16 = 50_724;
const ANALOG_BALANCE: u16 = 50_727;
const AS_SHOT_NEUTRAL: u16 = 50_728;
const BASELINE_EXPOSURE: u16 = 50_730;
const DEFAULT_CROP_ORIGIN: u16 = 50_719;
const DEFAULT_CROP_SIZE: u16 = 50_720;
const CALIBRATION_ILLUMINANT_1: u16 = 50_778;
const CALIBRATION_ILLUMINANT_2: u16 = 50_779;
const FORWARD_MATRIX_1: u16 = 50_964;
const FORWARD_MATRIX_2: u16 = 50_965;

/// DNG profile fields decoded from their original typed TIFF tag payloads.
///
/// Matrix coefficients remain row-major as exposed by the DNG tag. The caller
/// must not assume a matrix direction beyond the tag's DNG-defined semantics.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DngProfileMetadata {
    pub color_matrix_1: Option<Vec<f64>>,
    pub color_matrix_2: Option<Vec<f64>>,
    pub camera_calibration_1: Option<Vec<f64>>,
    pub camera_calibration_2: Option<Vec<f64>>,
    pub forward_matrix_1: Option<Vec<f64>>,
    pub forward_matrix_2: Option<Vec<f64>>,
    pub analog_balance: Option<Vec<f64>>,
    pub as_shot_neutral: Option<Vec<f64>>,
    pub baseline_exposure: Option<f64>,
    pub calibration_illuminant_1: Option<u16>,
    pub calibration_illuminant_2: Option<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DngProfileError {
    DuplicateTag(u16),
    UnexpectedType(u16),
    InvalidMatrixLength { tag: u16, actual: usize },
    InvalidVectorLength { tag: u16, actual: usize },
    InvalidValue(u16),
    InvalidRationalDenominator(u16),
    InvalidColorPlaneCount(usize),
    InvalidCropMetadata(u16),
}

impl std::fmt::Display for DngProfileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for DngProfileError {}

fn numeric_values(tag: u16, value: &RawDngTagValue) -> Result<Vec<f64>, DngProfileError> {
    let values = match value {
        RawDngTagValue::Rational(values) => values
            .iter()
            .map(|v| {
                if v.denominator == 0 {
                    Err(DngProfileError::InvalidRationalDenominator(tag))
                } else {
                    Ok(f64::from(v.numerator) / f64::from(v.denominator))
                }
            })
            .collect::<Result<Vec<_>, _>>()?,
        RawDngTagValue::SignedRational(values) => values
            .iter()
            .map(|v| {
                if v.denominator == 0 {
                    Err(DngProfileError::InvalidRationalDenominator(tag))
                } else {
                    Ok(f64::from(v.numerator) / f64::from(v.denominator))
                }
            })
            .collect::<Result<Vec<_>, _>>()?,
        RawDngTagValue::Short(values) => values.iter().map(|v| f64::from(*v)).collect(),
        RawDngTagValue::Long(values) => values.iter().map(|v| f64::from(*v)).collect(),
        RawDngTagValue::SignedShort(values) => values.iter().map(|v| f64::from(*v)).collect(),
        RawDngTagValue::SignedLong(values) => values.iter().map(|v| f64::from(*v)).collect(),
        RawDngTagValue::Float(values) => values.iter().map(|v| f64::from(*v)).collect(),
        RawDngTagValue::Double(values) => values.clone(),
        _ => return Err(DngProfileError::UnexpectedType(tag)),
    };
    if values.iter().any(|v| !v.is_finite()) {
        return Err(DngProfileError::InvalidValue(tag));
    }
    Ok(values)
}

fn matrix(tag: u16, value: &RawDngTagValue) -> Result<Vec<f64>, DngProfileError> {
    let values = numeric_values(tag, value)?;
    // DNG camera spaces commonly have three or four native channels.
    if values.len() != 9 && values.len() != 12 {
        return Err(DngProfileError::InvalidMatrixLength {
            tag,
            actual: values.len(),
        });
    }
    Ok(values)
}

fn square_matrix(tag: u16, value: &RawDngTagValue) -> Result<Vec<f64>, DngProfileError> {
    let values = numeric_values(tag, value)?;
    // CameraCalibration is an N×N matrix (N = 3 or 4 camera channels),
    // unlike ColorMatrix and ForwardMatrix, which are N×3 / 3×N.
    if values.len() != 9 && values.len() != 16 {
        return Err(DngProfileError::InvalidMatrixLength {
            tag,
            actual: values.len(),
        });
    }
    Ok(values)
}

fn positive_vector(tag: u16, value: &RawDngTagValue) -> Result<Vec<f64>, DngProfileError> {
    let values = numeric_values(tag, value)?;
    if (values.len() != 3 && values.len() != 4) || values.iter().any(|v| *v <= 0.0) {
        return Err(DngProfileError::InvalidVectorLength {
            tag,
            actual: values.len(),
        });
    }
    Ok(values)
}

fn illuminant(tag: u16, value: &RawDngTagValue) -> Result<u16, DngProfileError> {
    match value {
        RawDngTagValue::Short(values) if values.len() == 1 => Ok(values[0]),
        RawDngTagValue::Long(values) if values.len() == 1 => {
            u16::try_from(values[0]).map_err(|_| DngProfileError::InvalidValue(tag))
        }
        _ => Err(DngProfileError::UnexpectedType(tag)),
    }
}

fn scalar(tag: u16, value: &RawDngTagValue) -> Result<f64, DngProfileError> {
    let values = numeric_values(tag, value)?;
    if values.len() != 1 {
        return Err(DngProfileError::InvalidVectorLength {
            tag,
            actual: values.len(),
        });
    }
    Ok(values[0])
}

/// Return the DNG ColorPlanes count from CFAPlaneColor (tag 50710).
///
/// DNG defines this field as BYTE with one entry per ColorPlane. The returned
/// count is sourced from decoder-preserved RawMetadata::dng_tags, not inferred
/// from matrix payload dimensions. The caller must handle the DNG-defined
/// default when the tag is absent and distinguish non-DNG RAW metadata.
pub fn cfa_plane_color_count(tags: &[RawDngTag]) -> Result<Option<usize>, DngProfileError> {
    let mut found = None;
    for entry in tags.iter().filter(|entry| entry.tag == CFA_PLANE_COLOR_TAG) {
        if found.is_some() {
            return Err(DngProfileError::DuplicateTag(CFA_PLANE_COLOR_TAG));
        }
        let RawDngTagValue::Byte(values) = &entry.value else {
            return Err(DngProfileError::UnexpectedType(CFA_PLANE_COLOR_TAG));
        };
        if values.len() != 3 && values.len() != 4 {
            return Err(DngProfileError::InvalidVectorLength {
                tag: CFA_PLANE_COLOR_TAG,
                actual: values.len(),
            });
        }
        found = Some(values.len());
    }
    Ok(found)
}

/// Resolve the DNG camera color-plane count without treating proprietary RAW
/// metadata as DNG. DNGVersion (tag 50706) is required by the DNG format.
/// If the source is DNG and contains CFAPlaneColor, its BYTE count is authoritative.
/// For a DNG CFA image with that optional tag absent, the DNG default is RGB (3 planes).
/// Non-DNG sources and non-CFA DNG images without CFAPlaneColor return None.
pub fn dng_color_plane_count(
    tags: &[RawDngTag],
    has_cfa: bool,
) -> Result<Option<usize>, DngProfileError> {
    let mut version = None;
    for entry in tags.iter().filter(|entry| entry.tag == DNG_VERSION_TAG) {
        if version.is_some() {
            return Err(DngProfileError::DuplicateTag(DNG_VERSION_TAG));
        }
        let RawDngTagValue::Byte(bytes) = &entry.value else {
            return Err(DngProfileError::UnexpectedType(DNG_VERSION_TAG));
        };
        if bytes.len() != 4 {
            return Err(DngProfileError::InvalidVectorLength {
                tag: DNG_VERSION_TAG,
                actual: bytes.len(),
            });
        }
        version = Some(bytes);
    }
    if version.is_none() {
        return Ok(None);
    }

    match cfa_plane_color_count(tags)? {
        Some(count) => Ok(Some(count)),
        None if has_cfa => Ok(Some(3)),
        None => Ok(None),
    }
}

/// Resolve DNG DefaultCropOrigin/DefaultCropSize into decoded sensor coordinates.
///
/// DNG crop origin is relative to the top-left of ActiveArea. Fractional pixel
/// coordinates are rejected rather than rounded, and a crop outside ActiveArea
/// or the decoded frame is rejected. Missing both tags returns None; a partial
/// pair is malformed metadata.
pub fn default_crop_rect(
    tags: &[RawDngTag],
    active_area: Option<RawRect>,
    width: u32,
    height: u32,
) -> Result<Option<RawRect>, DngProfileError> {
    let mut origin_tag = None;
    let mut size_tag = None;
    for tag in tags {
        match tag.tag {
            DEFAULT_CROP_ORIGIN => {
                if origin_tag.replace(&tag.value).is_some() {
                    return Err(DngProfileError::DuplicateTag(DEFAULT_CROP_ORIGIN));
                }
            }
            DEFAULT_CROP_SIZE => {
                if size_tag.replace(&tag.value).is_some() {
                    return Err(DngProfileError::DuplicateTag(DEFAULT_CROP_SIZE));
                }
            }
            _ => {}
        }
    }
    let (Some(origin), Some(size)) = (origin_tag, size_tag) else {
        if origin_tag.is_some() || size_tag.is_some() {
            return Err(DngProfileError::InvalidCropMetadata(
                if origin_tag.is_some() {
                    DEFAULT_CROP_SIZE
                } else {
                    DEFAULT_CROP_ORIGIN
                },
            ));
        }
        return Ok(None);
    };

    let origin = numeric_values(DEFAULT_CROP_ORIGIN, origin)?;
    let size = numeric_values(DEFAULT_CROP_SIZE, size)?;
    if origin.len() != 2 || size.len() != 2 {
        return Err(DngProfileError::InvalidCropMetadata(DEFAULT_CROP_ORIGIN));
    }
    let to_integer = |tag: u16, value: f64| -> Result<u32, DngProfileError> {
        if !value.is_finite() || value < 0.0 || value.fract() != 0.0 || value > f64::from(u32::MAX)
        {
            return Err(DngProfileError::InvalidCropMetadata(tag));
        }
        Ok(value as u32)
    };
    let origin_x = to_integer(DEFAULT_CROP_ORIGIN, origin[0])?;
    let origin_y = to_integer(DEFAULT_CROP_ORIGIN, origin[1])?;
    let crop_width = to_integer(DEFAULT_CROP_SIZE, size[0])?;
    let crop_height = to_integer(DEFAULT_CROP_SIZE, size[1])?;
    if crop_width == 0 || crop_height == 0 {
        return Err(DngProfileError::InvalidCropMetadata(DEFAULT_CROP_SIZE));
    }

    let active = active_area.unwrap_or(RawRect {
        x: 0,
        y: 0,
        width,
        height,
    });
    let x = active
        .x
        .checked_add(origin_x)
        .ok_or(DngProfileError::InvalidCropMetadata(DEFAULT_CROP_ORIGIN))?;
    let y = active
        .y
        .checked_add(origin_y)
        .ok_or(DngProfileError::InvalidCropMetadata(DEFAULT_CROP_ORIGIN))?;
    let crop = RawRect {
        x,
        y,
        width: crop_width,
        height: crop_height,
    };
    let within_active = u64::from(crop.x) >= u64::from(active.x)
        && u64::from(crop.y) >= u64::from(active.y)
        && u64::from(crop.x) + u64::from(crop.width)
            <= u64::from(active.x) + u64::from(active.width)
        && u64::from(crop.y) + u64::from(crop.height)
            <= u64::from(active.y) + u64::from(active.height);
    let within_frame = u64::from(crop.x) + u64::from(crop.width) <= u64::from(width)
        && u64::from(crop.y) + u64::from(crop.height) <= u64::from(height);
    if !within_active || !within_frame {
        return Err(DngProfileError::InvalidCropMetadata(DEFAULT_CROP_SIZE));
    }
    Ok(Some(crop))
}

impl DngProfileMetadata {
    /// Extract the DNG tags currently required to stage camera characterization.
    /// Unknown tags remain untouched in RawMetadata and are deliberately ignored.
    pub fn from_tags(tags: &[RawDngTag]) -> Result<Self, DngProfileError> {
        let mut result = Self::default();
        let mut seen = std::collections::BTreeSet::new();
        for entry in tags {
            if !seen.insert(entry.tag) {
                return Err(DngProfileError::DuplicateTag(entry.tag));
            }
            match entry.tag {
                COLOR_MATRIX_1 => result.color_matrix_1 = Some(matrix(entry.tag, &entry.value)?),
                COLOR_MATRIX_2 => result.color_matrix_2 = Some(matrix(entry.tag, &entry.value)?),
                CAMERA_CALIBRATION_1 => {
                    result.camera_calibration_1 = Some(square_matrix(entry.tag, &entry.value)?)
                }
                CAMERA_CALIBRATION_2 => {
                    result.camera_calibration_2 = Some(square_matrix(entry.tag, &entry.value)?)
                }
                FORWARD_MATRIX_1 => {
                    result.forward_matrix_1 = Some(matrix(entry.tag, &entry.value)?)
                }
                FORWARD_MATRIX_2 => {
                    result.forward_matrix_2 = Some(matrix(entry.tag, &entry.value)?)
                }
                ANALOG_BALANCE => {
                    result.analog_balance = Some(positive_vector(entry.tag, &entry.value)?)
                }
                AS_SHOT_NEUTRAL => {
                    result.as_shot_neutral = Some(positive_vector(entry.tag, &entry.value)?)
                }
                BASELINE_EXPOSURE => {
                    result.baseline_exposure = Some(scalar(entry.tag, &entry.value)?)
                }
                CALIBRATION_ILLUMINANT_1 => {
                    result.calibration_illuminant_1 = Some(illuminant(entry.tag, &entry.value)?)
                }
                CALIBRATION_ILLUMINANT_2 => {
                    result.calibration_illuminant_2 = Some(illuminant(entry.tag, &entry.value)?)
                }
                _ => {}
            }
        }
        if result.color_matrix_2.is_some() && result.calibration_illuminant_2.is_none() {
            return Err(DngProfileError::InvalidValue(CALIBRATION_ILLUMINANT_2));
        }
        if result.color_matrix_1.is_some() && result.calibration_illuminant_1.is_none() {
            return Err(DngProfileError::InvalidValue(CALIBRATION_ILLUMINANT_1));
        }
        Ok(result)
    }

    /// Parse and dimension-check a DNG profile when the tags identify a DNG source.
    ///
    /// Returns None for non-DNG metadata. A missing CFAPlaneColor is interpreted
    /// using the DNG RGB default only for a DNG CFA image; proprietary NEF metadata
    /// and non-CFA DNG images are never assigned an inferred plane count.
    pub fn from_dng_tags(
        tags: &[RawDngTag],
        has_cfa: bool,
    ) -> Result<Option<(Self, usize)>, DngProfileError> {
        let Some(color_planes) = dng_color_plane_count(tags, has_cfa)? else {
            return Ok(None);
        };
        let profile = Self::from_tags(tags)?;
        profile.validate_color_planes(color_planes)?;
        Ok(Some((profile, color_planes)))
    }

    /// Validate every present profile field against the DNG camera color-space
    /// dimensionality (ColorPlanes). This is separate from parsing because the
    /// count is defined by the containing RAW/DNG metadata, not by matrix length.
    pub fn validate_color_planes(&self, color_planes: usize) -> Result<(), DngProfileError> {
        if color_planes != 3 && color_planes != 4 {
            return Err(DngProfileError::InvalidColorPlaneCount(color_planes));
        }

        let rectangular_len = 3 * color_planes;
        for (tag, values) in [
            (COLOR_MATRIX_1, &self.color_matrix_1),
            (COLOR_MATRIX_2, &self.color_matrix_2),
            (FORWARD_MATRIX_1, &self.forward_matrix_1),
            (FORWARD_MATRIX_2, &self.forward_matrix_2),
        ] {
            if let Some(values) = values {
                if values.len() != rectangular_len {
                    return Err(DngProfileError::InvalidMatrixLength {
                        tag,
                        actual: values.len(),
                    });
                }
            }
        }

        let square_len = color_planes * color_planes;
        for (tag, values) in [
            (CAMERA_CALIBRATION_1, &self.camera_calibration_1),
            (CAMERA_CALIBRATION_2, &self.camera_calibration_2),
        ] {
            if let Some(values) = values {
                if values.len() != square_len {
                    return Err(DngProfileError::InvalidMatrixLength {
                        tag,
                        actual: values.len(),
                    });
                }
            }
        }

        for (tag, values) in [
            (ANALOG_BALANCE, &self.analog_balance),
            (AS_SHOT_NEUTRAL, &self.as_shot_neutral),
        ] {
            if let Some(values) = values {
                if values.len() != color_planes {
                    return Err(DngProfileError::InvalidVectorLength {
                        tag,
                        actual: values.len(),
                    });
                }
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::raw::{RawRational, RawSignedRational};

    fn tag(tag: u16, value: RawDngTagValue) -> RawDngTag {
        RawDngTag { tag, value }
    }

    #[test]
    fn reads_color_plane_count_from_cfa_plane_color_byte_count() {
        for count in [3_usize, 4] {
            let entry = tag(
                CFA_PLANE_COLOR_TAG,
                RawDngTagValue::Byte((0..count).map(|v| v as u8).collect()),
            );
            assert_eq!(cfa_plane_color_count(&[entry]).unwrap(), Some(count));
        }
        assert_eq!(cfa_plane_color_count(&[]).unwrap(), None);
    }

    #[test]
    fn rejects_invalid_cfa_plane_color_type_count_and_duplicates() {
        let wrong_type = tag(CFA_PLANE_COLOR_TAG, RawDngTagValue::Short(vec![0, 1, 2]));
        assert_eq!(
            cfa_plane_color_count(&[wrong_type]),
            Err(DngProfileError::UnexpectedType(CFA_PLANE_COLOR_TAG))
        );

        for count in [0_usize, 2, 5] {
            let invalid = tag(
                CFA_PLANE_COLOR_TAG,
                RawDngTagValue::Byte((0..count).map(|v| v as u8).collect()),
            );
            assert_eq!(
                cfa_plane_color_count(&[invalid]),
                Err(DngProfileError::InvalidVectorLength {
                    tag: CFA_PLANE_COLOR_TAG,
                    actual: count
                })
            );
        }

        let first = tag(CFA_PLANE_COLOR_TAG, RawDngTagValue::Byte(vec![0, 1, 2]));
        let second = tag(CFA_PLANE_COLOR_TAG, RawDngTagValue::Byte(vec![0, 1, 2, 3]));
        assert_eq!(
            cfa_plane_color_count(&[first, second]),
            Err(DngProfileError::DuplicateTag(CFA_PLANE_COLOR_TAG))
        );
    }

    #[test]
    fn resolves_color_planes_only_for_dng_and_applies_cfa_default_safely() {
        let non_dng = tag(CFA_PLANE_COLOR_TAG, RawDngTagValue::Byte(vec![0, 1, 2, 3]));
        assert_eq!(dng_color_plane_count(&[non_dng], true).unwrap(), None);

        let version = tag(DNG_VERSION_TAG, RawDngTagValue::Byte(vec![1, 6, 0, 0]));
        assert_eq!(
            dng_color_plane_count(std::slice::from_ref(&version), true).unwrap(),
            Some(3)
        );
        assert_eq!(
            dng_color_plane_count(std::slice::from_ref(&version), false).unwrap(),
            None
        );

        for count in [3_usize, 4] {
            let tags = vec![
                version.clone(),
                tag(
                    CFA_PLANE_COLOR_TAG,
                    RawDngTagValue::Byte((0..count).map(|v| v as u8).collect()),
                ),
            ];
            assert_eq!(dng_color_plane_count(&tags, true).unwrap(), Some(count));
        }
    }

    #[test]
    fn rejects_malformed_or_duplicate_dng_version_tags() {
        let wrong_type = tag(DNG_VERSION_TAG, RawDngTagValue::Short(vec![1, 6, 0, 0]));
        assert_eq!(
            dng_color_plane_count(&[wrong_type], true),
            Err(DngProfileError::UnexpectedType(DNG_VERSION_TAG))
        );
        let wrong_length = tag(DNG_VERSION_TAG, RawDngTagValue::Byte(vec![1, 6, 0]));
        assert_eq!(
            dng_color_plane_count(&[wrong_length], true),
            Err(DngProfileError::InvalidVectorLength {
                tag: DNG_VERSION_TAG,
                actual: 3
            })
        );
        let first = tag(DNG_VERSION_TAG, RawDngTagValue::Byte(vec![1, 6, 0, 0]));
        let second = first.clone();
        assert_eq!(
            dng_color_plane_count(&[first, second], true),
            Err(DngProfileError::DuplicateTag(DNG_VERSION_TAG))
        );
    }

    #[test]
    fn parses_and_validates_dng_profile_against_resolved_plane_count() {
        let mut tags = vec![
            tag(DNG_VERSION_TAG, RawDngTagValue::Byte(vec![1, 6, 0, 0])),
            tag(CFA_PLANE_COLOR_TAG, RawDngTagValue::Byte(vec![0, 1, 2, 3])),
            tag(CALIBRATION_ILLUMINANT_1, RawDngTagValue::Short(vec![17])),
        ];
        tags.push(tag(
            COLOR_MATRIX_1,
            RawDngTagValue::Rational(vec![
                RawRational {
                    numerator: 1,
                    denominator: 1
                };
                12
            ]),
        ));
        let (profile, count) = DngProfileMetadata::from_dng_tags(&tags, true)
            .unwrap()
            .unwrap();
        assert_eq!(count, 4);
        assert_eq!(profile.color_matrix_1.unwrap().len(), 12);
    }

    #[test]
    fn extracts_dual_illuminant_matrices_and_calibration_data() {
        let tags = vec![
            tag(
                COLOR_MATRIX_1,
                RawDngTagValue::SignedRational(
                    (0..9)
                        .map(|n| RawSignedRational {
                            numerator: n + 1,
                            denominator: 10,
                        })
                        .collect(),
                ),
            ),
            tag(
                COLOR_MATRIX_2,
                RawDngTagValue::Rational(
                    (0..9)
                        .map(|n| RawRational {
                            numerator: n + 2,
                            denominator: 10,
                        })
                        .collect(),
                ),
            ),
            tag(CALIBRATION_ILLUMINANT_1, RawDngTagValue::Short(vec![17])),
            tag(CALIBRATION_ILLUMINANT_2, RawDngTagValue::Short(vec![21])),
            tag(
                ANALOG_BALANCE,
                RawDngTagValue::Rational(vec![
                    RawRational {
                        numerator: 1,
                        denominator: 1,
                    },
                    RawRational {
                        numerator: 2,
                        denominator: 1,
                    },
                    RawRational {
                        numerator: 1,
                        denominator: 1,
                    },
                ]),
            ),
            tag(
                AS_SHOT_NEUTRAL,
                RawDngTagValue::Rational(vec![
                    RawRational {
                        numerator: 1,
                        denominator: 2,
                    },
                    RawRational {
                        numerator: 1,
                        denominator: 1,
                    },
                    RawRational {
                        numerator: 3,
                        denominator: 2,
                    },
                ]),
            ),
            tag(
                BASELINE_EXPOSURE,
                RawDngTagValue::SignedRational(vec![RawSignedRational {
                    numerator: -1,
                    denominator: 3,
                }]),
            ),
        ];
        let profile = DngProfileMetadata::from_tags(&tags).unwrap();
        assert_eq!(profile.calibration_illuminant_1, Some(17));
        assert_eq!(profile.calibration_illuminant_2, Some(21));
        assert_eq!(profile.color_matrix_1.as_ref().unwrap().len(), 9);
        assert_eq!(profile.color_matrix_2.as_ref().unwrap()[0], 0.2);
        assert_eq!(profile.analog_balance.as_ref().unwrap()[1], 2.0);
        assert_eq!(profile.as_shot_neutral.as_ref().unwrap()[2], 1.5);
        assert!((profile.baseline_exposure.unwrap() + 1.0 / 3.0).abs() < 1e-12);
    }

    #[test]
    fn rejects_matrix_without_required_illuminant() {
        let tags = vec![tag(
            COLOR_MATRIX_1,
            RawDngTagValue::Rational(vec![
                RawRational {
                    numerator: 1,
                    denominator: 1,
                };
                9
            ]),
        )];
        assert_eq!(
            DngProfileMetadata::from_tags(&tags),
            Err(DngProfileError::InvalidValue(CALIBRATION_ILLUMINANT_1))
        );
    }

    #[test]
    fn rejects_zero_rational_denominator_and_duplicate_tags() {
        let bad = vec![tag(
            BASELINE_EXPOSURE,
            RawDngTagValue::SignedRational(vec![RawSignedRational {
                numerator: 1,
                denominator: 0,
            }]),
        )];
        assert_eq!(
            DngProfileMetadata::from_tags(&bad),
            Err(DngProfileError::InvalidRationalDenominator(
                BASELINE_EXPOSURE
            ))
        );
        let duplicate = vec![
            tag(CALIBRATION_ILLUMINANT_1, RawDngTagValue::Short(vec![17])),
            tag(CALIBRATION_ILLUMINANT_1, RawDngTagValue::Short(vec![21])),
        ];
        assert_eq!(
            DngProfileMetadata::from_tags(&duplicate),
            Err(DngProfileError::DuplicateTag(CALIBRATION_ILLUMINANT_1))
        );
    }

    #[test]
    fn camera_calibration_uses_square_three_or_four_channel_matrix_shape() {
        let tags = vec![tag(
            CAMERA_CALIBRATION_1,
            RawDngTagValue::Rational(vec![
                RawRational {
                    numerator: 1,
                    denominator: 1,
                };
                16
            ]),
        )];
        let profile = DngProfileMetadata::from_tags(&tags).unwrap();
        assert_eq!(profile.camera_calibration_1.unwrap().len(), 16);

        let invalid = vec![tag(
            CAMERA_CALIBRATION_1,
            RawDngTagValue::Rational(vec![
                RawRational {
                    numerator: 1,
                    denominator: 1,
                };
                12
            ]),
        )];
        assert!(matches!(
            DngProfileMetadata::from_tags(&invalid),
            Err(DngProfileError::InvalidMatrixLength {
                tag: CAMERA_CALIBRATION_1,
                actual: 12
            })
        ));
    }

    #[test]
    fn validates_three_and_four_color_plane_dimensions_consistently() {
        let three_plane_tags = vec![
            tag(CALIBRATION_ILLUMINANT_1, RawDngTagValue::Short(vec![17])),
            tag(
                COLOR_MATRIX_1,
                RawDngTagValue::Rational(vec![
                    RawRational {
                        numerator: 1,
                        denominator: 1
                    };
                    9
                ]),
            ),
            tag(
                CAMERA_CALIBRATION_1,
                RawDngTagValue::Rational(vec![
                    RawRational {
                        numerator: 1,
                        denominator: 1
                    };
                    9
                ]),
            ),
            tag(
                ANALOG_BALANCE,
                RawDngTagValue::Rational(vec![
                    RawRational {
                        numerator: 1,
                        denominator: 1
                    };
                    3
                ]),
            ),
        ];
        let three_plane = DngProfileMetadata::from_tags(&three_plane_tags).unwrap();
        three_plane.validate_color_planes(3).unwrap();
        assert!(matches!(
            three_plane.validate_color_planes(4),
            Err(DngProfileError::InvalidMatrixLength {
                tag: COLOR_MATRIX_1,
                actual: 9
            })
        ));

        let four_plane_tags = vec![
            tag(CALIBRATION_ILLUMINANT_1, RawDngTagValue::Short(vec![17])),
            tag(
                COLOR_MATRIX_1,
                RawDngTagValue::Rational(vec![
                    RawRational {
                        numerator: 1,
                        denominator: 1
                    };
                    12
                ]),
            ),
            tag(
                CAMERA_CALIBRATION_1,
                RawDngTagValue::Rational(vec![
                    RawRational {
                        numerator: 1,
                        denominator: 1
                    };
                    16
                ]),
            ),
            tag(
                ANALOG_BALANCE,
                RawDngTagValue::Rational(vec![
                    RawRational {
                        numerator: 1,
                        denominator: 1
                    };
                    4
                ]),
            ),
            tag(
                AS_SHOT_NEUTRAL,
                RawDngTagValue::Rational(vec![
                    RawRational {
                        numerator: 1,
                        denominator: 1
                    };
                    4
                ]),
            ),
        ];
        let four_plane = DngProfileMetadata::from_tags(&four_plane_tags).unwrap();
        four_plane.validate_color_planes(4).unwrap();
    }

    #[test]
    fn rejects_inconsistent_profile_dimensions_and_invalid_color_plane_count() {
        let tags = vec![
            tag(
                CAMERA_CALIBRATION_1,
                RawDngTagValue::Rational(vec![
                    RawRational {
                        numerator: 1,
                        denominator: 1
                    };
                    9
                ]),
            ),
            tag(
                AS_SHOT_NEUTRAL,
                RawDngTagValue::Rational(vec![
                    RawRational {
                        numerator: 1,
                        denominator: 1
                    };
                    4
                ]),
            ),
        ];
        let profile = DngProfileMetadata::from_tags(&tags).unwrap();
        assert!(matches!(
            profile.validate_color_planes(3),
            Err(DngProfileError::InvalidVectorLength {
                tag: AS_SHOT_NEUTRAL,
                actual: 4
            })
        ));
        assert_eq!(
            profile.validate_color_planes(2),
            Err(DngProfileError::InvalidColorPlaneCount(2))
        );
    }

    #[test]
    fn rejects_non_positive_white_balance_vectors() {
        let tags = vec![tag(
            AS_SHOT_NEUTRAL,
            RawDngTagValue::Rational(vec![
                RawRational {
                    numerator: 1,
                    denominator: 1,
                },
                RawRational {
                    numerator: 0,
                    denominator: 1,
                },
                RawRational {
                    numerator: 1,
                    denominator: 1,
                },
            ]),
        )];
        assert!(matches!(
            DngProfileMetadata::from_tags(&tags),
            Err(DngProfileError::InvalidVectorLength {
                tag: AS_SHOT_NEUTRAL,
                ..
            })
        ));
    }
    #[test]
    fn resolves_default_crop_relative_to_active_area() {
        let tags = vec![
            tag(
                DEFAULT_CROP_ORIGIN,
                RawDngTagValue::Rational(vec![
                    RawRational {
                        numerator: 5,
                        denominator: 1,
                    },
                    RawRational {
                        numerator: 10,
                        denominator: 1,
                    },
                ]),
            ),
            tag(
                DEFAULT_CROP_SIZE,
                RawDngTagValue::Rational(vec![
                    RawRational {
                        numerator: 100,
                        denominator: 1,
                    },
                    RawRational {
                        numerator: 50,
                        denominator: 1,
                    },
                ]),
            ),
        ];
        let active = RawRect {
            x: 3,
            y: 4,
            width: 200,
            height: 150,
        };
        assert_eq!(
            default_crop_rect(&tags, Some(active), 400, 300).unwrap(),
            Some(RawRect {
                x: 8,
                y: 14,
                width: 100,
                height: 50
            })
        );
    }

    #[test]
    fn default_crop_without_tags_uses_none_and_partial_pair_is_rejected() {
        assert_eq!(default_crop_rect(&[], None, 100, 80).unwrap(), None);
        let partial = vec![tag(
            DEFAULT_CROP_ORIGIN,
            RawDngTagValue::Rational(vec![
                RawRational {
                    numerator: 1,
                    denominator: 1,
                },
                RawRational {
                    numerator: 2,
                    denominator: 1,
                },
            ]),
        )];
        assert_eq!(
            default_crop_rect(&partial, None, 100, 80),
            Err(DngProfileError::InvalidCropMetadata(DEFAULT_CROP_SIZE))
        );
    }

    #[test]
    fn default_crop_rejects_fractional_and_out_of_active_area_rectangles() {
        let fractional = vec![
            tag(
                DEFAULT_CROP_ORIGIN,
                RawDngTagValue::Rational(vec![
                    RawRational {
                        numerator: 1,
                        denominator: 2,
                    },
                    RawRational {
                        numerator: 0,
                        denominator: 1,
                    },
                ]),
            ),
            tag(
                DEFAULT_CROP_SIZE,
                RawDngTagValue::Rational(vec![
                    RawRational {
                        numerator: 10,
                        denominator: 1,
                    },
                    RawRational {
                        numerator: 10,
                        denominator: 1,
                    },
                ]),
            ),
        ];
        assert_eq!(
            default_crop_rect(&fractional, None, 100, 80),
            Err(DngProfileError::InvalidCropMetadata(DEFAULT_CROP_ORIGIN))
        );

        let outside = vec![
            tag(
                DEFAULT_CROP_ORIGIN,
                RawDngTagValue::Rational(vec![
                    RawRational {
                        numerator: 95,
                        denominator: 1,
                    },
                    RawRational {
                        numerator: 0,
                        denominator: 1,
                    },
                ]),
            ),
            tag(
                DEFAULT_CROP_SIZE,
                RawDngTagValue::Rational(vec![
                    RawRational {
                        numerator: 10,
                        denominator: 1,
                    },
                    RawRational {
                        numerator: 10,
                        denominator: 1,
                    },
                ]),
            ),
        ];
        let active = RawRect {
            x: 10,
            y: 10,
            width: 100,
            height: 60,
        };
        assert_eq!(
            default_crop_rect(&outside, Some(active), 200, 100),
            Err(DngProfileError::InvalidCropMetadata(DEFAULT_CROP_SIZE))
        );
    }

    #[test]
    fn default_crop_rejects_duplicate_tags() {
        let origin = tag(
            DEFAULT_CROP_ORIGIN,
            RawDngTagValue::Rational(vec![
                RawRational {
                    numerator: 0,
                    denominator: 1,
                },
                RawRational {
                    numerator: 0,
                    denominator: 1,
                },
            ]),
        );
        let size = tag(
            DEFAULT_CROP_SIZE,
            RawDngTagValue::Rational(vec![
                RawRational {
                    numerator: 20,
                    denominator: 1,
                },
                RawRational {
                    numerator: 20,
                    denominator: 1,
                },
            ]),
        );
        assert_eq!(
            default_crop_rect(&[origin.clone(), origin, size], None, 100, 80),
            Err(DngProfileError::DuplicateTag(DEFAULT_CROP_ORIGIN))
        );
    }
}
