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
    math::{Mat3, Vec3},
};

const COLOR_MATRIX_1: u16 = 50_721;
const COLOR_MATRIX_2: u16 = 50_722;
const ANALOG_BALANCE: u16 = 50_727;
const CALIBRATION_ILLUMINANT_1: u16 = 50_778;
const CALIBRATION_ILLUMINANT_2: u16 = 50_779;
const FORWARD_MATRIX_1: u16 = 50_964;
const FORWARD_MATRIX_2: u16 = 50_965;

/// Why a DNG profile cannot yet be represented by the three-plane adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DngColorAdapterError {
    Metadata(DngProfileError),
    UnsupportedColorPlanes(usize),
    MissingField(u16),
    UnsupportedIlluminant(u16),
    InvalidMatrixLength { tag: u16, actual: usize },
    InvalidNumericValue(u16),
    CameraCalibrationSignatureNotValidated,
    InconsistentDualIlluminantFields,
}

impl std::fmt::Display for DngColorAdapterError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for DngColorAdapterError {}

impl From<DngProfileError> for DngColorAdapterError {
    fn from(value: DngProfileError) -> Self {
        Self::Metadata(value)
    }
}

fn matrix3(tag: u16, values: &[f64]) -> Result<Mat3, DngColorAdapterError> {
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

fn illuminant(code: Option<u16>, tag: u16) -> Result<CalibrationIlluminant, DngColorAdapterError> {
    let code = code.ok_or(DngColorAdapterError::MissingField(tag))?;
    CalibrationIlluminant::from_exif_code(code)
        .ok_or(DngColorAdapterError::UnsupportedIlluminant(code))
}

/// Build a three-channel `rawcolor` profile from validated DNG metadata.
///
/// The caller must pass the authoritative ColorPlanes count from DNG metadata.
/// Only 3-plane profiles are accepted. If exactly one ForwardMatrix is present,
/// it is used for either illuminant endpoint, matching the Adobe DNG SDK's
/// single-available-matrix behavior rather than dropping it during interpolation.
///
/// CameraCalibration is rejected for now because applying it safely requires
/// checking CameraCalibrationSignature against the camera identity. ReductionMatrix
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

    let color_matrix_1 = metadata
        .color_matrix_1
        .as_deref()
        .ok_or(DngColorAdapterError::MissingField(COLOR_MATRIX_1))?;
    let illuminant_1 = illuminant(
        metadata.calibration_illuminant_1,
        CALIBRATION_ILLUMINANT_1,
    )?;
    let matrix_1 = matrix3(COLOR_MATRIX_1, color_matrix_1)?;

    let forward_1 = metadata
        .forward_matrix_1
        .as_deref()
        .map(|values| matrix3(FORWARD_MATRIX_1, values))
        .transpose()?;
    let forward_2 = metadata
        .forward_matrix_2
        .as_deref()
        .map(|values| matrix3(FORWARD_MATRIX_2, values))
        .transpose()?;

    let forward_for_1 = forward_1.or(forward_2);
    let forward_for_2 = forward_2.or(forward_1);
    let calibration_1 = {
        let calibration = Calibration::new(illuminant_1, matrix_1);
        match forward_for_1 {
            Some(forward) => calibration.with_forward_matrix(forward),
            None => calibration,
        }
    };

    let mut profile = if let Some(color_matrix_2) = metadata.color_matrix_2.as_deref() {
        let illuminant_2 = illuminant(
            metadata.calibration_illuminant_2,
            CALIBRATION_ILLUMINANT_2,
        )?;
        let matrix_2 = matrix3(COLOR_MATRIX_2, color_matrix_2)?;
        let calibration_2 = {
            let calibration = Calibration::new(illuminant_2, matrix_2);
            match forward_for_2 {
                Some(forward) => calibration.with_forward_matrix(forward),
                None => calibration,
            }
        };
        CameraProfile::dual(calibration_1, calibration_2)
    } else {
        if metadata.calibration_illuminant_2.is_some() || forward_2.is_some() {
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
        if balance.iter().any(|value| !value.is_finite() || *value <= 0.0) {
            return Err(DngColorAdapterError::InvalidNumericValue(ANALOG_BALANCE));
        }
        profile = profile.with_analog_balance(Vec3::new(balance[0], balance[1], balance[2]));
    }

    Ok(profile)
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(
            result.primary.illuminant,
            CalibrationIlluminant::StandardA
        );
        assert_eq!(
            result.secondary.map(|calibration| calibration.illuminant),
            Some(CalibrationIlluminant::D65)
        );
        assert_eq!(result.analog_balance.0, [1.1, 1.0, 0.95]);
    }

    #[test]
    fn uses_a_single_forward_matrix_for_both_illuminant_endpoints() {
        let mut metadata = profile();
        metadata.forward_matrix_1 = Some(vec![
            0.4, 0.3, 0.2, 0.2, 0.7, 0.1, 0.1, 0.2, 0.7,
        ]);
        let result = build_rawcolor_profile(&metadata, 3).unwrap();
        let forward = result.primary.forward_matrix.unwrap();
        assert_eq!(
            result.secondary.unwrap().forward_matrix,
            Some(forward)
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
    fn interpolated_xyz_to_camera_matches_dng_reciprocal_cct_and_analog_balance_formula() {
        // Independent DNG-spec reference: XYZtoCamera = AB * CC * CM.
        // CameraCalibration is absent here, so CC is identity. The midpoint is
        // selected in reciprocal temperature (mired), making the matrix blend 50/50.
        let mut metadata = profile();
        metadata.analog_balance = Some(vec![1.2, 0.9, 1.1]);
        let result = build_rawcolor_profile(&metadata, 3).unwrap();

        let t1 = CalibrationIlluminant::StandardA.cct();
        let t2 = CalibrationIlluminant::D65.cct();
        let midpoint_cct = 2.0 / (1.0 / t1 + 1.0 / t2);
        let weight_1 = ((1.0 / midpoint_cct) - (1.0 / t2))
            / ((1.0 / t1) - (1.0 / t2));
        assert!((weight_1 - 0.5).abs() < 1e-12);

        let cm1 = matrix3(COLOR_MATRIX_1, metadata.color_matrix_1.as_deref().unwrap()).unwrap();
        let cm2 = matrix3(COLOR_MATRIX_2, metadata.color_matrix_2.as_deref().unwrap()).unwrap();
        let expected = Mat3::from_diagonal(Vec3::new(1.2, 0.9, 1.1))
            * cm2.lerp(&cm1, weight_1);
        let actual = result.xyz_to_camera_at_cct(midpoint_cct);
        for row in 0..3 {
            for column in 0..3 {
                assert!(
                    (actual.rows[row][column] - expected.rows[row][column]).abs() < 1e-12,
                    "matrix mismatch at [{row}][{column}]: {} vs {}",
                    actual.rows[row][column],
                    expected.rows[row][column]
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
