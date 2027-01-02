#![cfg(feature = "rawler-decoder")]

use newday_core::raw::RawDecoder;
use newday_core::raw_geometry::resolve_raw_geometry;
use newday_core::rawler_adapter::RawlerDecoder;
use std::fs;
use std::path::PathBuf;

fn dng_sdk_normalize_matrix(values: &[f64]) -> Vec<f64> {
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
        let geometry = resolve_raw_geometry(metadata).unwrap_or_else(|error| {
            panic!(
                "{}: full-resolution geometry metadata is invalid: {error}",
                path.display()
            )
        });
        assert!(geometry.output_width > 0 && geometry.output_height > 0);
        let first_sensor_pixel = geometry
            .output_to_sensor(0, 0)
            .expect("resolved geometry must map its first output pixel");
        let last_sensor_pixel = geometry
            .output_to_sensor(geometry.output_width - 1, geometry.output_height - 1)
            .expect("resolved geometry must map its last output pixel");
        assert!(first_sensor_pixel.0 < metadata.width && first_sensor_pixel.1 < metadata.height);
        assert!(last_sensor_pixel.0 < metadata.width && last_sensor_pixel.1 < metadata.height);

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
            "{}: {}x{} geometry={}x{} {:?} sensor_region={:?} orientation={:?} Rawler-bps={} samples={} min={} max={} matrices={} dng_tags={} black={:?} white={:?}",
            path.file_name().unwrap_or_default().to_string_lossy(),
            metadata.width,
            metadata.height,
            geometry.output_width,
            geometry.output_height,
            geometry.crop_source,
            geometry.sensor_region,
            geometry.orientation,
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
#[ignore = "downloads CC0 Canon/Nikon/Sony native RAW fixtures; run scripts/validate-target-camera-fixtures.ps1"]
fn decodes_public_canon_nikon_sony_native_raw_fixtures() {
    struct ExpectedCamera {
        file: &'static str,
        make: &'static str,
        model: &'static str,
    }

    const EXPECTED: &[ExpectedCamera] = &[
        ExpectedCamera {
            file: "Canon-EOS-R.CR3",
            make: "canon",
            model: "eos r",
        },
        ExpectedCamera {
            file: "Canon-5D-Mark-IV.CR2",
            make: "canon",
            model: "5d mark iv",
        },
        ExpectedCamera {
            file: "Canon-EOS-D60.CRW",
            make: "canon",
            model: "d60",
        },
        ExpectedCamera {
            file: "Nikon-Z6III.NEF",
            make: "nikon",
            model: "z63",
        },
        ExpectedCamera {
            file: "Sony-a7III.ARW",
            make: "sony",
            model: "ilce-7m3",
        },
    ];

    let directory = std::env::var_os("NEWDAY_TARGET_RAW_FIXTURES")
        .map(PathBuf::from)
        .expect("set NEWDAY_TARGET_RAW_FIXTURES to the downloaded fixture directory");
    let decoder = RawlerDecoder;

    for expected in EXPECTED {
        let path = directory.join(expected.file);
        assert!(
            path.is_file(),
            "missing target-camera fixture: {}",
            path.display()
        );
        let frame = decoder
            .decode_sensor(&path)
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        frame
            .validate()
            .unwrap_or_else(|error| panic!("{}: invalid frame: {error}", path.display()));

        let metadata = &frame.metadata;
        let geometry = resolve_raw_geometry(metadata).unwrap_or_else(|error| {
            panic!(
                "{}: full-resolution geometry metadata is invalid: {error}",
                path.display()
            )
        });
        assert!(geometry.output_width > 0 && geometry.output_height > 0);
        let first_sensor_pixel = geometry
            .output_to_sensor(0, 0)
            .expect("resolved geometry must map its first output pixel");
        let last_sensor_pixel = geometry
            .output_to_sensor(geometry.output_width - 1, geometry.output_height - 1)
            .expect("resolved geometry must map its last output pixel");
        assert!(first_sensor_pixel.0 < metadata.width && first_sensor_pixel.1 < metadata.height);
        assert!(last_sensor_pixel.0 < metadata.width && last_sensor_pixel.1 < metadata.height);
        assert!(
            metadata.make.to_ascii_lowercase().contains(expected.make),
            "{}: expected make containing {:?}, got {:?}",
            path.display(),
            expected.make,
            metadata.make
        );
        let normalized_model: String = metadata
            .model
            .to_ascii_lowercase()
            .chars()
            .filter(|character| !matches!(character, ' ' | '-' | '_'))
            .collect();
        let expected_model: String = expected
            .model
            .chars()
            .filter(|character| !matches!(character, ' ' | '-' | '_'))
            .collect();
        assert!(
            normalized_model.contains(&expected_model),
            "{}: expected model containing {:?}, got {:?}",
            path.display(),
            expected.model,
            metadata.model
        );
        assert!(
            metadata.width > 0 && metadata.height > 0,
            "{}: invalid dimensions",
            path.display()
        );
        assert_eq!(
            metadata.components_per_pixel,
            1,
            "{}: expected single-channel sensor mosaic",
            path.display()
        );
        assert!(
            metadata.cfa.is_some(),
            "{}: missing CFA metadata",
            path.display()
        );
        assert_eq!(
            frame.samples.len(),
            metadata.width as usize * metadata.height as usize,
            "{}: unpacked sample count mismatch",
            path.display()
        );

        let min = frame.samples.iter().copied().min().unwrap_or_default();
        let max = frame.samples.iter().copied().max().unwrap_or_default();
        assert!(
            max > min,
            "{}: decoded sensor buffer has no sample variation",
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

        // Inspect Rawler's source fields directly as well as NewDay's filtered contract.
        // This distinguishes missing WB in the source from a lossy adapter filter.
        let raw_image = rawler::decode_file(&path).unwrap_or_else(|error| {
            panic!(
                "{}: direct Rawler metadata decode failed: {error}",
                path.display()
            )
        });
        #[cfg(feature = "native-raw-develop")]
        {
            // Run the native pipeline on a bounded top-left sensor window. The
            // full-size file is still decoded and metadata-validated above; this
            // smoke stage avoids turning the manual camera audit into a huge render.
            let tile_width = 128u32;
            let tile_height = 128u32;
            let source_width = metadata.width as usize;
            let source_height = metadata.height as usize;
            assert!(
                source_width >= tile_width as usize && source_height >= tile_height as usize,
                "{}: decoded sensor dimensions are smaller than the native smoke tile",
                path.display()
            );
            let mut tile_samples = Vec::with_capacity((tile_width * tile_height) as usize);
            for row in 0..tile_height as usize {
                let row_start = row * source_width;
                tile_samples
                    .extend_from_slice(&frame.samples[row_start..row_start + tile_width as usize]);
            }
            let mut tile_metadata = metadata.clone();
            tile_metadata.width = tile_width;
            tile_metadata.height = tile_height;
            tile_metadata.active_area = None;
            tile_metadata.recommended_crop = None;
            tile_metadata.masked_areas.clear();
            let tile_frame = newday_core::raw::RawFrame {
                metadata: tile_metadata,
                samples: tile_samples,
            };
            let native_result = newday_core::raw_develop::develop_native_raw_frame(
                &tile_frame,
                newday_core::raw_develop::RawDevelopSettings::default(),
            )
            .unwrap_or_else(|error| {
                panic!("{}: native profile develop failed: {error}", path.display())
            });

            #[cfg(feature = "native-raw-develop")]
            assert!(
                native_result
                    .image
                    .pixels()
                    .iter()
                    .flatten()
                    .all(|value| value.is_finite())
                    && native_result
                        .camera_to_working
                        .iter()
                        .flatten()
                        .all(|value| value.is_finite())
                    && native_result
                        .white_balance_coefficients
                        .iter()
                        .all(|value| value.is_finite()),
                "{}: native develop returned non-finite output",
                path.display()
            );
        }

        let source_wb = raw_image.wb_coeffs;
        let source_wb_valid_rgb = source_wb[..3]
            .iter()
            .all(|value| value.is_finite() && *value > 0.0);
        let source_wb_valid_rgbe = source_wb
            .iter()
            .all(|value| value.is_finite() && *value > 0.0);
        let source_wb_extra_unused = !source_wb[3].is_finite();
        let camera_real_bps = raw_image.camera.real_bps;
        let camera_declared_bps = raw_image.camera.bps;
        let camera_mode = raw_image.camera.mode.clone();
        let plane_color = format!("{:?}", raw_image.camera.plane_color);
        let camera_model_key = raw_image.camera.clean_model.clone();
        let source_matrix_illuminants = raw_image
            .color_matrix
            .keys()
            .map(|illuminant| format!("{:?}", illuminant))
            .collect::<Vec<_>>();
        let cfa = metadata
            .cfa
            .as_ref()
            .map(|pattern| format!("{}x{} {:?}", pattern.width, pattern.height, pattern.cells));
        let matrix_shapes = metadata
            .color_matrices
            .iter()
            .map(|matrix| {
                format!(
                    "illuminant={} len={}",
                    matrix.illuminant,
                    matrix.values.len()
                )
            })
            .collect::<Vec<_>>()
            .join("; ");
        let matrix_health = metadata
            .color_matrices
            .iter()
            .map(|matrix| {
                let finite = matrix.values.iter().all(|value| value.is_finite());
                let nonzero = matrix.values.iter().any(|value| value.abs() > f32::EPSILON);
                let min = matrix.values.iter().copied().fold(f32::INFINITY, f32::min);
                let max = matrix
                    .values
                    .iter()
                    .copied()
                    .fold(f32::NEG_INFINITY, f32::max);
                format!(
                    "illuminant={} finite={} nonzero={} min={} max={}",
                    matrix.illuminant, finite, nonzero, min, max
                )
            })
            .collect::<Vec<_>>()
            .join("; ");
        let xyz_to_camera_nonzero = metadata
            .xyz_to_camera
            .iter()
            .flatten()
            .any(|value| value.abs() > f32::EPSILON);
        let wb_status = if metadata.camera_white_balance.is_some() {
            "present"
        } else {
            "absent_or_invalid"
        };
        #[cfg(feature = "native-raw-develop")]
        let native_profile_status = "developed_scene_linear";
        #[cfg(not(feature = "native-raw-develop"))]
        let native_profile_status = "feature_not_enabled";
        let matrix_report = metadata
            .color_matrices
            .iter()
            .map(|matrix| {
                format!(
                    "illuminant={} values={:?}",
                    matrix.illuminant, matrix.values
                )
            })
            .collect::<Vec<_>>()
            .join("; ");
        let audit_record = format!(
            "FILE={}\nMAKE={:?}\nMODEL={:?}\nDIMENSIONS={}x{}\nRAWLER_REPORTED_REAL_BPS={}\nCAMERA_DECLARED_BPS={:?}\nCAMERA_MODE={:?}\nPLANE_COLOR={}\nCAMERA_MODEL_KEY={:?}\nCOMPONENTS_PER_PIXEL={}\nSAMPLES={}\nSAMPLE_MIN={}\nSAMPLE_MAX={}\nCFA={:?}\nWB_SOURCE_RGBE={:?}\nWB_SOURCE_RGB_VALID={}\nWB_SOURCE_RGBE_VALID={}\nWB_SOURCE_EXTRA_UNUSED={}\nWB_NEW_DAY_FIELD={:?}\nWB_NEW_DAY_WB_RGB_APPLICABLE={}\nWB_STATUS={}\nNATIVE_PROFILE_STATUS={}\nXYZ_TO_CAMERA_RGBE={:?}\nXYZ_TO_CAMERA_NONZERO={}\nCOLOR_MATRIX_SOURCE_KEYS={:?}\nCOLOR_MATRICES=[{}]\nCOLOR_MATRIX_SHAPES=[{}]\nCOLOR_MATRIX_HEALTH=[{}]\nBLACK_LEVEL_MAP={}x{} components={} values={:?}\nWHITE_LEVEL_MAP={}x{} components={} values={:?}\nACTIVE_AREA={:?}\nRECOMMENDED_CROP={:?}\nMASKED_AREAS={:?}\nORIENTATION={:?}\nDNG_TAG_IDS={:?}\nNOTE=Rawler camera real_bps is a camera-config field copied to RawImage.bps, not a sensor precision measurement; matrices and plane metadata may originate from the Rawler camera database. This report records observations only.\n\n",
            expected.file, metadata.make, metadata.model, metadata.width, metadata.height,
            camera_real_bps, camera_declared_bps, camera_mode, plane_color, camera_model_key,
            metadata.components_per_pixel, frame.samples.len(), min, max, cfa, source_wb,
            source_wb_valid_rgb, source_wb_valid_rgbe, source_wb_extra_unused,
            metadata.camera_white_balance, metadata.white_balance_rgb_applicable, wb_status, native_profile_status,
            metadata.xyz_to_camera, xyz_to_camera_nonzero, source_matrix_illuminants, matrix_report, matrix_shapes, matrix_health,
            metadata.black_levels.width, metadata.black_levels.height, metadata.black_levels.components, metadata.black_levels.values,
            metadata.white_levels.width, metadata.white_levels.height, metadata.white_levels.components, metadata.white_levels.values,
            metadata.active_area, metadata.recommended_crop, metadata.masked_areas, metadata.orientation,
            metadata.dng_tags.iter().map(|tag| tag.tag).collect::<Vec<_>>()
        );
        println!("{audit_record}");
        if let Some(output) = std::env::var_os("NEWDAY_TARGET_RAW_AUDIT_OUTPUT") {
            use std::io::Write;
            let mut file = fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(output)
                .expect("target-camera metadata audit output should be writable");
            file.write_all(audit_record.as_bytes())
                .expect("target-camera metadata audit record should be written");
        }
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

        // Independently apply Adobe DNG SDK's reciprocal-CCT interpolation
        // using its nominal CalibrationIlluminant temperatures. The adapter
        // maps DNG illuminant codes to those temperatures before calling
        // rawcolor. CameraCalibration is absent, so XYZtoCamera reduces to
        // AB * CM for this fixture.
        assert_eq!(profile.calibration_illuminant_1, Some(17));
        assert_eq!(profile.calibration_illuminant_2, Some(21));
        let cm1 = profile.color_matrix_1.as_deref().unwrap();
        let cm2 = profile.color_matrix_2.as_deref().unwrap();
        let sdk_cm1 = dng_sdk_normalize_matrix(cm1);
        let sdk_cm2 = dng_sdk_normalize_matrix(cm2);
        let analog_balance = profile
            .analog_balance
            .as_deref()
            .unwrap_or(&[1.0, 1.0, 1.0]);
        let t1 = camera_profile.primary.illuminant.cct();
        let t2 = camera_profile
            .secondary
            .expect("dual-illuminant DNG profile")
            .illuminant
            .cct();
        assert!((t1 - 2850.0).abs() < 1e-6);
        assert!((t2 - 6500.0).abs() < 1e-6);
        let weight_1 = ((1.0 / 5000.0) - (1.0 / t2)) / ((1.0 / t1) - (1.0 / t2));
        for (row, actual_row) in xyz_to_camera.rows.iter().enumerate() {
            for (column, actual_value) in actual_row.iter().enumerate() {
                let index = row * 3 + column;
                let expected = analog_balance[row]
                    * (weight_1 * sdk_cm1[index] + (1.0 - weight_1) * sdk_cm2[index]);
                assert!(
                    (actual_value - expected).abs() < 1e-10,
                    "{}: rawcolor scalar interpolation mismatch at [{row}][{column}]: actual={} expected={} delta={} primary={:?} secondary={:?} t1={} t2={} weight1={} analog_balance={:?} matrix1={:?} matrix2={:?}",
                    path.display(),
                    actual_value,
                    expected,
                    (actual_value - expected).abs(),
                    camera_profile.primary.illuminant,
                    camera_profile.secondary.map(|calibration| calibration.illuminant),
                    t1,
                    t2,
                    weight_1,
                    analog_balance,
                    cm1,
                    cm2
                );
            }
        }

        // Adobe DNG SDK's published source maps Standard A and D65 to
        // nominal calibration temperatures 2850 K and 6500 K. Compare the
        // exact same decoded matrices/AnalogBalance at the requested 5000 K.
        let sdk_t1 = 2850.0_f64;
        let sdk_t2 = 6500.0_f64;
        let sdk_weight_1 = ((1.0 / 5000.0) - (1.0 / sdk_t2)) / ((1.0 / sdk_t1) - (1.0 / sdk_t2));
        println!(
            "DNG SDK reference temperatures: t1={} t2={} weight1={}; rawcolor illuminant CCTs: t1={} t2={} weight1={}",
            sdk_t1, sdk_t2, sdk_weight_1, t1, t2, weight_1
        );
        println!(
            "DNG SDK source inputs: ColorMatrix1={:?} ColorMatrix2={:?} normalized1={:?} normalized2={:?} AnalogBalance={:?}",
            cm1, cm2, sdk_cm1, sdk_cm2, analog_balance
        );
        for (row, actual_row) in xyz_to_camera.rows.iter().enumerate() {
            for (column, actual_value) in actual_row.iter().enumerate() {
                let index = row * 3 + column;
                let sdk_expected = analog_balance[row]
                    * (sdk_weight_1 * sdk_cm1[index] + (1.0 - sdk_weight_1) * sdk_cm2[index]);
                println!(
                    "DNG SDK scalar comparison [{row}][{column}]: rawcolor_actual={} sdk_expected={} delta={}",
                    actual_value,
                    sdk_expected,
                    actual_value - sdk_expected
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
