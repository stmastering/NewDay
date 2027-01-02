//! Guarded camera-profile adapter for Rawler's bundled native camera matrices.
//!
//! This is separate from embedded-DNG profile handling. It accepts only the
//! explicit Standard A + D65 pair for validated RGB Bayer sensor mosaics.
//! It never calls Rawler's legacy `develop_params()` selection heuristic.

use rawcolor::camera::{Calibration, CameraProfile};

use crate::{
    dng_color_adapter::{illuminant, normalize_dng_sdk_color_matrix, DngColorAdapterError},
    raw::{CfaColor, RawColorMatrix, RawMatrixProvenance, RawMetadata},
};

const STANDARD_A: u16 = 17;
const D65: u16 = 21;
const CAMERA_COLOR_MATRIX_1: u16 = 50_721;
const CAMERA_COLOR_MATRIX_2: u16 = 50_722;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NativeCameraProfileError {
    UnsupportedMatrixProvenance,
    EmbeddedDngProfile,
    MissingStandardA,
    MissingD65,
    DuplicateIlluminant(u16),
    UnsupportedIlluminant(u16),
    UnsupportedMatrixSet,
    InvalidCfa,
    Matrix(DngColorAdapterError),
}

impl std::fmt::Display for NativeCameraProfileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for NativeCameraProfileError {}

impl From<DngColorAdapterError> for NativeCameraProfileError {
    fn from(value: DngColorAdapterError) -> Self {
        Self::Matrix(value)
    }
}

fn matrix_values(
    matrices: &[RawColorMatrix],
    code: u16,
) -> Result<&[f32], NativeCameraProfileError> {
    let mut matching = matrices.iter().filter(|matrix| matrix.illuminant == code);
    let first = matching.next().ok_or(match code {
        STANDARD_A => NativeCameraProfileError::MissingStandardA,
        D65 => NativeCameraProfileError::MissingD65,
        other => NativeCameraProfileError::UnsupportedIlluminant(other),
    })?;
    if matching.next().is_some() {
        return Err(NativeCameraProfileError::DuplicateIlluminant(code));
    }
    if first.provenance != RawMatrixProvenance::DecoderCameraDatabase {
        return Err(NativeCameraProfileError::UnsupportedMatrixProvenance);
    }
    Ok(&first.values)
}

fn validate_sensor_contract(metadata: &RawMetadata) -> Result<(), NativeCameraProfileError> {
    if metadata.components_per_pixel != 1 {
        return Err(NativeCameraProfileError::InvalidCfa);
    }
    let cfa = metadata
        .cfa
        .as_ref()
        .ok_or(NativeCameraProfileError::InvalidCfa)?;
    let red = cfa.cells.iter().filter(|c| **c == CfaColor::Red).count();
    let green = cfa.cells.iter().filter(|c| **c == CfaColor::Green).count();
    let blue = cfa.cells.iter().filter(|c| **c == CfaColor::Blue).count();
    if cfa.width != 2
        || cfa.height != 2
        || red != 1
        || green != 2
        || blue != 1
        || cfa.cells.len() != 4
        || cfa
            .cells
            .iter()
            .any(|c| !matches!(c, CfaColor::Red | CfaColor::Green | CfaColor::Blue))
    {
        return Err(NativeCameraProfileError::InvalidCfa);
    }
    Ok(())
}

fn normalize_matrix(
    code: u16,
    values: &[f32],
) -> Result<rawcolor::math::Mat3, NativeCameraProfileError> {
    let as_f64 = values
        .iter()
        .map(|value| f64::from(*value))
        .collect::<Vec<_>>();
    Ok(normalize_dng_sdk_color_matrix(code, &as_f64)?)
}

/// Builds a dual-illuminant A/D65 profile using Rawler camera-database matrices.
/// No ForwardMatrix or CameraCalibration is synthesized. The color transform
/// uses the DNG ColorMatrix-only inverse plus chromatic adaptation pathway.
pub fn build_native_camera_profile(
    metadata: &RawMetadata,
) -> Result<CameraProfile, NativeCameraProfileError> {
    // Embedded DNG files must use the dedicated DNG develop path, which honours
    // file-specific profile tags rather than substituting camera-database data.
    if metadata.dng_tags.iter().any(|tag| tag.tag == 50_706) {
        return Err(NativeCameraProfileError::EmbeddedDngProfile);
    }
    if metadata
        .color_matrices
        .iter()
        .any(|matrix| matrix.illuminant != STANDARD_A && matrix.illuminant != D65)
    {
        return Err(NativeCameraProfileError::UnsupportedMatrixSet);
    }
    validate_sensor_contract(metadata)?;
    let matrix_a = normalize_matrix(
        CAMERA_COLOR_MATRIX_1,
        matrix_values(&metadata.color_matrices, STANDARD_A)?,
    )?;
    let matrix_d65 = normalize_matrix(
        CAMERA_COLOR_MATRIX_2,
        matrix_values(&metadata.color_matrices, D65)?,
    )?;
    let cal_a = Calibration::new(
        illuminant(Some(STANDARD_A), CAMERA_COLOR_MATRIX_1)?,
        matrix_a,
    );
    let cal_d65 = Calibration::new(illuminant(Some(D65), CAMERA_COLOR_MATRIX_2)?, matrix_d65);
    Ok(CameraProfile::dual(cal_a, cal_d65))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::raw::{CfaPattern, LevelMap, Orientation};

    fn metadata() -> RawMetadata {
        RawMetadata {
            make: "Canon".into(),
            model: "EOS R".into(),
            width: 8,
            height: 8,
            bits_per_sample: 14,
            components_per_pixel: 1,
            cfa: Some(CfaPattern {
                width: 2,
                height: 2,
                cells: vec![
                    CfaColor::Red,
                    CfaColor::Green,
                    CfaColor::Green,
                    CfaColor::Blue,
                ],
            }),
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
                values: vec![16383.0],
            },
            camera_white_balance: Some([2.0, 1.0, 1.5, f32::NAN]),
            white_balance_rgb_applicable: true,
            xyz_to_camera: [[0.0; 3]; 4],
            color_matrices: vec![
                RawColorMatrix {
                    illuminant: STANDARD_A,
                    provenance: RawMatrixProvenance::DecoderCameraDatabase,
                    values: vec![
                        0.9605, -0.3678, -0.015, -0.4268, 1.2125, 0.2412, -0.0364, 0.1578, 0.6818,
                    ],
                },
                RawColorMatrix {
                    illuminant: D65,
                    provenance: RawMatrixProvenance::DecoderCameraDatabase,
                    values: vec![
                        0.8293, -0.1789, -0.1094, -0.5025, 1.2925, 0.2327, -0.1199, 0.2769, 0.6108,
                    ],
                },
            ],
            dng_tags: vec![],
            active_area: None,
            recommended_crop: None,
            dng_default_crop: None,
            masked_areas: vec![],
            orientation: Orientation::Normal,
        }
    }

    #[test]
    fn normalizes_observed_d65_matrix_to_same_values_as_libraw_camera_table() {
        let m = metadata();
        let profile = build_native_camera_profile(&m).unwrap();
        let expected = [
            [0.8293, -0.1789, -0.1094],
            [-0.5025, 1.2925, 0.2327],
            [-0.1199, 0.2769, 0.6108],
        ];
        let actual = profile.xyz_to_camera_at_cct(6500.0);
        for row in 0..3 {
            for column in 0..3 {
                assert!(
                    (actual.rows[row][column] - expected[row][column]).abs() < 0.00011,
                    "matrix mismatch at [{row}][{column}]: {} vs {}",
                    actual.rows[row][column],
                    expected[row][column]
                );
            }
        }
    }

    #[test]
    fn builds_profile_from_explicit_illuminant_keys() {
        let profile = build_native_camera_profile(&metadata()).unwrap();
        let secondary = profile.secondary.as_ref().unwrap();
        // DNG code 17/21 are represented by distinct Planckian chromaticities
        // at their nominal temperatures. Verify through the public matrix API.
        assert_ne!(profile.primary.illuminant, secondary.illuminant);
        let at_a = profile.xyz_to_camera_at_cct(2850.0);
        let at_d65 = profile.xyz_to_camera_at_cct(6500.0);
        assert!(at_a.rows.iter().flatten().all(|value| value.is_finite()));
        assert!(at_d65.rows.iter().flatten().all(|value| value.is_finite()));
    }

    #[test]
    fn rejects_embedded_dng_version_and_requires_dng_pipeline() {
        let mut m = metadata();
        m.dng_tags.push(crate::raw::RawDngTag {
            tag: 50_706,
            value: crate::raw::RawDngTagValue::Byte(vec![1, 4, 0, 0]),
        });
        assert_eq!(
            build_native_camera_profile(&m),
            Err(NativeCameraProfileError::EmbeddedDngProfile)
        );
    }

    #[test]
    fn rejects_wrong_provenance_and_missing_or_duplicate_illuminants() {
        let mut m = metadata();
        m.color_matrices[0].provenance = RawMatrixProvenance::EmbeddedDng;
        assert_eq!(
            build_native_camera_profile(&m),
            Err(NativeCameraProfileError::UnsupportedMatrixProvenance)
        );
        let mut m = metadata();
        m.color_matrices.retain(|v| v.illuminant != D65);
        assert_eq!(
            build_native_camera_profile(&m),
            Err(NativeCameraProfileError::MissingD65)
        );
        let mut m = metadata();
        m.color_matrices.push(m.color_matrices[0].clone());
        assert_eq!(
            build_native_camera_profile(&m),
            Err(NativeCameraProfileError::DuplicateIlluminant(STANDARD_A))
        );
    }

    #[test]
    fn rejects_additional_unknown_illuminant_matrices() {
        let mut m = metadata();
        m.color_matrices.push(RawColorMatrix {
            illuminant: 23,
            provenance: RawMatrixProvenance::DecoderCameraDatabase,
            values: vec![1.0; 9],
        });
        assert_eq!(
            build_native_camera_profile(&m),
            Err(NativeCameraProfileError::UnsupportedMatrixSet)
        );
    }

    #[test]
    fn rejects_non_bayer_sensor_contract() {
        let mut m = metadata();
        m.components_per_pixel = 3;
        assert_eq!(
            build_native_camera_profile(&m),
            Err(NativeCameraProfileError::InvalidCfa)
        );
    }

    #[test]
    fn rejects_non_three_by_three_matrix() {
        let mut m = metadata();
        m.color_matrices[1].values.pop();
        assert_eq!(
            build_native_camera_profile(&m),
            Err(NativeCameraProfileError::Matrix(
                DngColorAdapterError::InvalidMatrixLength {
                    tag: CAMERA_COLOR_MATRIX_2,
                    actual: 8
                }
            ))
        );
    }

    #[test]
    fn camera_profile_and_as_shot_balance_resolve_to_finite_values() {
        let p = build_native_camera_profile(&metadata()).unwrap();
        let gains = metadata().camera_white_balance.unwrap();
        let white_balance = rawcolor::wb::WhiteBalance::from_coefficients(
            &p,
            rawcolor::math::Vec3::new(
                f64::from(gains[0]),
                f64::from(gains[1]),
                f64::from(gains[2]),
            ),
            &rawcolor::rgb::RgbSpace::REC2020,
            rawcolor::cat::Cat::Bradford,
        )
        .unwrap();
        assert!(white_balance
            .coefficients_f32()
            .iter()
            .all(|v| v.is_finite()));
        assert!(white_balance
            .matrix_f32()
            .iter()
            .flatten()
            .all(|v| v.is_finite()));
    }
}
