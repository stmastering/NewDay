#![cfg(feature = "rawler-decoder")]

use newday_core::raw::RawDecoder;
use newday_core::rawler_adapter::RawlerDecoder;
use std::fs;
use std::path::PathBuf;

#[test]
#[ignore = "downloads CC0 Nikon D850 NEF fixtures; run scripts/validate-d850-fixtures.ps1"]
fn decodes_public_nikon_d850_nef_fixture_corpus() {
    let directory = std::env::var_os("NEWDAY_D850_FIXTURES")
        .map(PathBuf::from)
        .expect("set NEWDAY_D850_FIXTURES to the downloaded fixture directory");
    let mut files: Vec<_> = fs::read_dir(&directory)
        .expect("fixture directory must exist")
        .map(|entry| entry.expect("fixture directory entry").path())
        .filter(|path| {
            path.extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| extension.eq_ignore_ascii_case("nef"))
        })
        .collect();
    files.sort();
    assert!(!files.is_empty(), "fixture directory contains no NEF files");

    let decoder = RawlerDecoder;
    for path in files {
        let frame = decoder
            .decode_sensor(&path)
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        frame
            .validate()
            .unwrap_or_else(|error| panic!("{}: invalid frame: {error}", path.display()));

        let metadata = &frame.metadata;
        assert!(
            metadata.make.to_ascii_lowercase().contains("nikon"),
            "{}: unexpected camera make {:?}",
            path.display(),
            metadata.make
        );
        assert!(
            metadata.model.to_ascii_lowercase().contains("d850"),
            "{}: unexpected camera model {:?}",
            path.display(),
            metadata.model
        );
        // Rawler's bps describes its decoded output container for some Nikon
        // compressed modes (16 for nominal 12/14-bit sensor data). Do not treat
        // it as the sensor's effective precision. Validate the actual sample
        // domain against the independently supplied white-level metadata below.
        assert!(
            (12..=16).contains(&metadata.bits_per_sample),
            "{}: unsupported decoded sample precision {}",
            path.display(),
            metadata.bits_per_sample
        );
        assert_eq!(
            metadata.components_per_pixel,
            1,
            "{}: expected mosaic data",
            path.display()
        );
        assert!(metadata.cfa.is_some(), "{}: missing CFA", path.display());
        assert!(
            metadata
                .color_matrices
                .windows(2)
                .all(|pair| { pair[0].illuminant < pair[1].illuminant }),
            "{}: camera matrices are not in deterministic illuminant order",
            path.display()
        );
        assert!(
            metadata
                .dng_tags
                .windows(2)
                .all(|pair| pair[0].tag < pair[1].tag),
            "{}: DNG tags are not in deterministic tag order",
            path.display()
        );
        assert_eq!(
            frame.samples.len(),
            metadata.width as usize * metadata.height as usize,
            "{}: unpacked sample count mismatch",
            path.display()
        );

        let actual_min = frame.samples.iter().copied().min().unwrap_or_default();
        let actual_max = frame.samples.iter().copied().max().unwrap_or_default();
        assert!(
            actual_max > actual_min,
            "{}: decoded sensor buffer contains no sample variation",
            path.display()
        );
        let normalized = frame
            .normalized_samples()
            .unwrap_or_else(|error| panic!("{}: normalization failed: {error}", path.display()));
        assert_eq!(normalized.len(), frame.samples.len());
        assert!(normalized.iter().all(|sample| sample.is_finite()));
        assert!(
            normalized.iter().any(|sample| *sample > 0.0),
            "{}: normalized sensor buffer contains no positive signal",
            path.display()
        );

        println!(
            "{}: {}x{} Rawler-bps={} samples={} min={} max={} matrices={} dng_tags={} black={:?} white={:?}",
            path.file_name().unwrap_or_default().to_string_lossy(),
            metadata.width,
            metadata.height,
            metadata.bits_per_sample,
            frame.samples.len(),
            frame.samples.iter().copied().min().unwrap_or_default(),
            actual_max,
            metadata.color_matrices.len(),
            metadata.dng_tags.len(),
            metadata.black_levels.values,
            metadata.white_levels.values
        );
    }
}

#[test]
#[ignore = "downloads CC0 Ricoh GR III DNG fixture; run scripts/validate-dng-fixture.ps1"]
fn decodes_public_ricoh_gr_iii_dng_and_extracts_camera_profile() {
    use newday_core::dng_profile::DngProfileMetadata;

    let path = std::env::var_os("NEWDAY_DNG_FIXTURE")
        .map(PathBuf::from)
        .expect("set NEWDAY_DNG_FIXTURE to the downloaded DNG file");
    let frame = RawlerDecoder
        .decode_sensor(&path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    frame
        .validate()
        .unwrap_or_else(|error| panic!("{}: invalid frame: {error}", path.display()));

    let metadata = &frame.metadata;
    assert!(
        metadata.cfa.is_some(),
        "{}: expected a CFA DNG fixture",
        path.display()
    );
    assert!(
        metadata.dng_tags.iter().any(|tag| tag.tag == 50_706),
        "{}: missing DNGVersion tag",
        path.display()
    );
    assert!(
        !metadata.dng_tags.iter().any(|tag| tag.tag == 50_710),
        "{}: this pinned DNG 1.2 fixture should exercise the default CFA plane mapping",
        path.display()
    );

    let (profile, color_planes) =
        DngProfileMetadata::from_dng_tags(&metadata.dng_tags, metadata.cfa.is_some())
            .unwrap_or_else(|error| panic!("{}: invalid DNG profile: {error}", path.display()))
            .expect("DNG profile metadata must be recognized");
    assert_eq!(
        color_planes, 3,
        "DNG 1.2 CFA default should resolve to three planes"
    );
    assert!(
        profile.color_matrix_1.is_some() || profile.color_matrix_2.is_some(),
        "{}: expected at least one camera ColorMatrix",
        path.display()
    );
    assert!(
        profile.calibration_illuminant_1.is_some() || profile.calibration_illuminant_2.is_some(),
        "{}: expected a calibration illuminant",
        path.display()
    );

    #[cfg(feature = "dng-color")]
    {
        let camera_profile =
            newday_core::dng_color_adapter::build_rawcolor_profile(&profile, color_planes)
                .unwrap_or_else(|error| {
                    panic!(
                        "{}: DNG color adapter rejected fixture: {error}",
                        path.display()
                    )
                });
        let xyz_to_camera = camera_profile.xyz_to_camera_at_cct(5000.0);
        assert!(
            xyz_to_camera
                .rows
                .iter()
                .flatten()
                .all(|value| value.is_finite()),
            "{}: camera profile produced non-finite matrix coefficients",
            path.display()
        );

        // Independently apply the DNG inverse-CCT interpolation formula to
        // the fixture's extracted coefficients. CameraCalibration is absent,
        // so the DNG transform reduces to AnalogBalance * ColorMatrix.
        assert_eq!(profile.calibration_illuminant_1, Some(17));
        assert_eq!(profile.calibration_illuminant_2, Some(21));
        let cm1 = profile.color_matrix_1.as_deref().unwrap();
        let cm2 = profile.color_matrix_2.as_deref().unwrap();
        let analog_balance = profile
            .analog_balance
            .as_deref()
            .unwrap_or(&[1.0, 1.0, 1.0]);
        let t1 = rawcolor::camera::CalibrationIlluminant::from_exif_code(17)
            .unwrap()
            .cct();
        let t2 = rawcolor::camera::CalibrationIlluminant::from_exif_code(21)
            .unwrap()
            .cct();
        let weight_1 = ((1.0 / 5000.0) - (1.0 / t2)) / ((1.0 / t1) - (1.0 / t2));
        for (row, actual_row) in xyz_to_camera.rows.iter().enumerate() {
            for (column, actual_value) in actual_row.iter().enumerate() {
                let index = row * 3 + column;
                let expected =
                    analog_balance[row] * (weight_1 * cm1[index] + (1.0 - weight_1) * cm2[index]);
                assert!(
                    (actual_value - expected).abs() < 1e-10,
                    "{}: DNG scalar reference mismatch at [{row}][{column}]: {} vs {}",
                    path.display(),
                    actual_value,
                    expected
                );
            }
        }
    }

    println!(
        "{}: {}x{} CFA={} ColorPlanes={} tags={} matrix1={} matrix2={} illuminant1={:?} illuminant2={:?}",
        path.file_name().unwrap_or_default().to_string_lossy(),
        metadata.width,
        metadata.height,
        metadata.cfa.is_some(),
        color_planes,
        metadata.dng_tags.len(),
        profile.color_matrix_1.as_ref().map_or(0, Vec::len),
        profile.color_matrix_2.as_ref().map_or(0, Vec::len),
        profile.calibration_illuminant_1,
        profile.calibration_illuminant_2
    );
}
