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
