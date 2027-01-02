//! Guarded adapter from typed DNG metadata to the upstream `rawcolor`
//! three-channel camera-color implementation.
//!
//! Four-plane profiles and DNG ReductionMatrix are deliberately not accepted.
//! CameraCalibration is also rejected until NewDay can validate the DNG camera
//! calibration signature against the camera identity; applying an unmatched
//! body calibration would silently produce incorrect color.

use crate::dng_profile::{DngProfileError, DngProfileMetadata};

use rawcolor::{
    camera::{Calibration, CalibrationIlluminant, CameraProfile},
    cct::planckian_locus,
    math::{Mat3, Vec3},
};

const COLOR_MATRIX_1: u16 = 50_721;
const COLOR_MATRIX_2: u16 = 50_722;
const ANALOG_BALANCE: u16 = 50_727;
const CALIBRATION_ILLUMINANT_1: u16 = 50_778;
const CALIBRATION_ILLUMINANT_2: u16 = 50_779;

/// Why a DNG profile cannot yet be represented by the three-plane adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DngColorAdapterError {
    Metadata(DngProfileError),
    UnsupportedColorPlanes(usize),
    MissingField(u16),
    UnsupportedIlluminant(u16),
    InvalidMatrixLength { tag: u16, actual: usize },
    InvalidNumericValue(u16),
    ForwardMatrixNotValidated,
    CameraCalibrationSignatureNotValidated,
    InconsistentDualIlluminantFields,
}

impl std::fmt::Display for DngColorAdapterError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Metadata(error) => write!(f, "DNG metadata validation failed: {error:?}"),
            Self::UnsupportedColorPlanes(planes) => {
                write!(f, "unsupported DNG ColorPlanes count: {planes}; expected 3")
            }
            Self::MissingField(tag) => write!(f, "required DNG tag {tag} is missing"),
            Self::UnsupportedIlluminant(code) => {
                write!(f, "unsupported DNG CalibrationIlluminant code: {code}")
            }
            Self::InvalidMatrixLength { tag, actual } => {
                write!(f, "DNG tag {tag} has {actual} values; expected 9")
            }
            Self::InvalidNumericValue(tag) => {
                write!(
                    f,
                    "DNG tag {tag} contains a non-finite or non-positive value"
                )
            }
            Self::ForwardMatrixNotValidated => {
                f.write_str("DNG ForwardMatrix is gated pending full transform parity validation")
            }
            Self::CameraCalibrationSignatureNotValidated => f.write_str(
                "DNG CameraCalibration is gated pending camera/profile signature matching",
            ),
            Self::InconsistentDualIlluminantFields => {
                f.write_str("DNG secondary illuminant fields are incomplete")
            }
        }
    }
}

impl std::error::Error for DngColorAdapterError {}

impl From<DngProfileError> for DngColorAdapterError {
    fn from(value: DngProfileError) -> Self {
        Self::Metadata(value)
    }
}

pub(crate) fn matrix3(tag: u16, values: &[f64]) -> Result<Mat3, DngColorAdapterError> {
    if values.len() != 9 {
        return Err(DngColorAdapterError::InvalidMatrixLength {
            tag,
            actual: values.len(),
        });
    }
    if values.iter().any(|value| !value.is_finite()) {
        return Err(DngColorAdapterError::InvalidNumericValue(tag));
    }
    Ok(Mat3::new([
        [values[0], values[1], values[2]],
        [values[3], values[4], values[5]],
        [values[6], values[7], values[8]],
    ]))
}

/// Adobe DNG SDK's `IlluminantToTemperature` mapping for
/// `CalibrationIlluminant` codes. rawcolor derives CCT from illuminant
/// chromaticity; Adobe's DNG profile interpolation uses nominal temperatures.
pub(crate) fn dng_sdk_illuminant_temperature(code: u16) -> Option<f64> {
    Some(match code {
        1 | 4 | 9 | 18 | 20 => 5500.0,
        2 | 14 => 4150.0,
        3 | 17 => 2850.0,
        10 | 19 | 21 => 6500.0,
        11 | 22 => 7500.0,
        12 => 6400.0,
        13 => 5050.0,
        15 => 3525.0,
        23 => 5000.0,
        24 => 3200.0,
        _ => return None,
    })
}

/// Match Adobe DNG SDK's NormalizeColorMatrix: scale to PCS D50 only
/// when the maximum neutral coordinate falls outside [0.99, 1.01], then
/// round every coefficient to four decimal places.
pub(crate) fn normalize_dng_sdk_color_matrix(
    tag: u16,
    values: &[f64],
) -> Result<Mat3, DngColorAdapterError> {
    let matrix = matrix3(tag, values)?;
    // Adobe's PCStoXYZ() expands the D50 PCS xy white point at Y = 1.
    let d50_xyz = Vec3::new(0.3457 / 0.3585, 1.0, (1.0 - 0.3457 - 0.3585) / 0.3585);
    let max_coord = (matrix * d50_xyz).max_component();
    let scale = if max_coord > 0.0 && !(0.99..=1.01).contains(&max_coord) {
        1.0 / max_coord
    } else {
        1.0
    };
    let mut rows = matrix.rows;
    for row in &mut rows {
        for value in row {
            *value = (*value * scale * 10_000.0).round() / 10_000.0;
        }
    }
    Ok(Mat3::new(rows))
}

pub(crate) fn illuminant(
    code: Option<u16>,
    tag: u16,
) -> Result<CalibrationIlluminant, DngColorAdapterError> {
    let code = code.ok_or(DngColorAdapterError::MissingField(tag))?;
    CalibrationIlluminant::from_exif_code(code)
        .ok_or(DngColorAdapterError::UnsupportedIlluminant(code))?;
    let cct = dng_sdk_illuminant_temperature(code)
        .ok_or(DngColorAdapterError::UnsupportedIlluminant(code))?;
    // rawcolor derives interpolation CCT from the supplied chromaticity.
    // Use the Planckian point at Adobe's nominal calibration temperature so
    // rawcolor's dual-profile interpolation follows the DNG SDK temperature
    // table without changing the upstream crate.
    Ok(CalibrationIlluminant::Custom(planckian_locus(cct)))
}

/// Build a three-channel `rawcolor` profile from validated DNG metadata.
///
/// The caller must pass the authoritative ColorPlanes count from DNG metadata.
/// Only 3-plane profiles without ForwardMatrix or CameraCalibration are accepted.
/// The current upstream ForwardMatrix path has not yet been shown numerically
/// equivalent to the full DNG transform (including white-balance normalization).
/// CameraCalibration also requires CameraCalibrationSignature matching. ReductionMatrix
/// is not represented by this adapter and remains a separate future path.
pub fn build_rawcolor_profile(
    metadata: &DngProfileMetadata,
    color_planes: usize,
) -> Result<CameraProfile, DngColorAdapterError> {
    if color_planes != 3 {
        return Err(DngColorAdapterError::UnsupportedColorPlanes(color_planes));
    }
    metadata.validate_color_planes(color_planes)?;

    if metadata.camera_calibration_1.is_some() || metadata.camera_calibration_2.is_some() {
        return Err(DngColorAdapterError::CameraCalibrationSignatureNotValidated);
    }
    if metadata.forward_matrix_1.is_some() || metadata.forward_matrix_2.is_some() {
        return Err(DngColorAdapterError::ForwardMatrixNotValidated);
    }

    let color_matrix_1 = metadata
        .color_matrix_1
        .as_deref()
        .ok_or(DngColorAdapterError::MissingField(COLOR_MATRIX_1))?;
    let illuminant_1 = illuminant(metadata.calibration_illuminant_1, CALIBRATION_ILLUMINANT_1)?;
    let matrix_1 = normalize_dng_sdk_color_matrix(COLOR_MATRIX_1, color_matrix_1)?;

    let calibration_1 = Calibration::new(illuminant_1, matrix_1);

    let mut profile = if let Some(color_matrix_2) = metadata.color_matrix_2.as_deref() {
        let illuminant_2 = illuminant(metadata.calibration_illuminant_2, CALIBRATION_ILLUMINANT_2)?;
        let matrix_2 = normalize_dng_sdk_color_matrix(COLOR_MATRIX_2, color_matrix_2)?;
        let calibration_2 = Calibration::new(illuminant_2, matrix_2);
        CameraProfile::dual(calibration_1, calibration_2)
    } else {
        if metadata.calibration_illuminant_2.is_some() {
            return Err(DngColorAdapterError::InconsistentDualIlluminantFields);
        }
        CameraProfile::single(calibration_1)
    };

    if let Some(balance) = metadata.analog_balance.as_deref() {
        if balance.len() != 3 {
            return Err(DngColorAdapterError::InvalidMatrixLength {
                tag: ANALOG_BALANCE,
                actual: balance.len(),
            });
        }
        if balance
            .iter()
            .any(|value| !value.is_finite() || *value <= 0.0)
        {
            return Err(DngColorAdapterError::InvalidNumericValue(ANALOG_BALANCE));
        }
        profile = profile.with_analog_balance(Vec3::new(balance[0], balance[1], balance[2]));
    }

    Ok(profile)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sdk_normalize_matrix(values: &[f64]) -> Vec<f64> {
        let d50_xyz = [0.3457 / 0.3585, 1.0, (1.0 - 0.3457 - 0.3585) / 0.3585];
        let max_coord = (0..3)
            .map(|row| {
                values[row * 3] * d50_xyz[0]
                    + values[row * 3 + 1] * d50_xyz[1]
                    + values[row * 3 + 2] * d50_xyz[2]
            })
            .fold(f64::NEG_INFINITY, f64::max);
        let scale = if max_coord > 0.0 && !(0.99..=1.01).contains(&max_coord) {
            1.0 / max_coord
        } else {
            1.0
        };
        values
            .iter()
            .map(|value| (value * scale * 10_000.0).round() / 10_000.0)
            .collect()
    }

    fn profile() -> DngProfileMetadata {
        DngProfileMetadata {
            color_matrix_1: Some(vec![1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]),
            color_matrix_2: Some(vec![0.9, 0.0, 0.0, 0.0, 1.1, 0.0, 0.0, 0.0, 1.0]),
            calibration_illuminant_1: Some(17),
            calibration_illuminant_2: Some(21),
            ..DngProfileMetadata::default()
        }
    }

    #[test]
    fn builds_dual_illuminant_profile_and_preserves_analog_balance() {
        let mut metadata = profile();
        metadata.analog_balance = Some(vec![1.1, 1.0, 0.95]);
        let result = build_rawcolor_profile(&metadata, 3).unwrap();
        assert!((result.primary.illuminant.cct() - 2850.0).abs() < 1e-6);
        assert!((result.secondary.unwrap().illuminant.cct() - 6500.0).abs() < 1e-6);
        assert_eq!(result.analog_balance.0, [1.1, 1.0, 0.95]);
    }

    #[test]
    fn reports_why_forward_matrix_profiles_are_gated() {
        let error = DngColorAdapterError::ForwardMatrixNotValidated;
        assert!(error
            .to_string()
            .contains("full transform parity validation"));
    }

    #[test]
    fn rejects_forward_matrix_until_full_dng_transform_parity_is_verified() {
        let mut metadata = profile();
        metadata.forward_matrix_1 = Some(vec![0.4, 0.3, 0.2, 0.2, 0.7, 0.1, 0.1, 0.2, 0.7]);
        assert_eq!(
            build_rawcolor_profile(&metadata, 3),
            Err(DngColorAdapterError::ForwardMatrixNotValidated)
        );
    }

    #[test]
    fn accepts_a_single_illuminant_profile() {
        let mut metadata = profile();
        metadata.color_matrix_2 = None;
        metadata.calibration_illuminant_2 = None;
        let result = build_rawcolor_profile(&metadata, 3).unwrap();
        assert!(result.secondary.is_none());
    }

    #[test]
    fn rejects_four_plane_profiles_instead_of_truncating_them() {
        assert_eq!(
            build_rawcolor_profile(&profile(), 4),
            Err(DngColorAdapterError::UnsupportedColorPlanes(4))
        );
    }

    #[test]
    fn rejects_unknown_illuminant_codes() {
        let mut metadata = profile();
        metadata.calibration_illuminant_1 = Some(255);
        assert_eq!(
            build_rawcolor_profile(&metadata, 3),
            Err(DngColorAdapterError::UnsupportedIlluminant(255))
        );
    }

    #[test]
    fn interpolated_xyz_to_camera_matches_scalar_dng_formula_at_reciprocal_cct_midpoint() {
        // DNG defines XYZtoCamera = AB * CC * CM. CameraCalibration is absent,
        // so CC is identity. Calculate the expected result coefficient-by-
        // coefficient instead of using rawcolor's matrix interpolation helpers.
        let mut metadata = profile();
        let analog_balance = [1.2, 0.9, 1.1];
        metadata.analog_balance = Some(analog_balance.to_vec());
        let result = build_rawcolor_profile(&metadata, 3).unwrap();

        let t1 = result.primary.illuminant.cct();
        let t2 = result.secondary.unwrap().illuminant.cct();
        let midpoint_cct = 2.0 / (1.0 / t1 + 1.0 / t2);
        let weight_1 = ((1.0 / midpoint_cct) - (1.0 / t2)) / ((1.0 / t1) - (1.0 / t2));
        assert!((weight_1 - 0.5).abs() < 1e-12);

        let cm1 = sdk_normalize_matrix(metadata.color_matrix_1.as_deref().unwrap());
        let cm2 = sdk_normalize_matrix(metadata.color_matrix_2.as_deref().unwrap());
        let actual = result.xyz_to_camera_at_cct(midpoint_cct);
        for (row, actual_row) in actual.rows.iter().enumerate() {
            for (column, actual_value) in actual_row.iter().enumerate() {
                let index = row * 3 + column;
                let interpolated = weight_1 * cm1[index] + (1.0 - weight_1) * cm2[index];
                let expected = analog_balance[row] * interpolated;
                assert!(
                    (actual_value - expected).abs() < 1e-12,
                    "matrix mismatch at [{row}][{column}]: {} vs {}",
                    actual_value,
                    expected
                );
            }
        }
    }

    #[test]
    fn rejects_camera_calibration_until_signature_matching_is_supported() {
        let mut metadata = profile();
        metadata.camera_calibration_1 = Some(vec![1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);
        assert_eq!(
            build_rawcolor_profile(&metadata, 3),
            Err(DngColorAdapterError::CameraCalibrationSignatureNotValidated)
        );
    }
}
