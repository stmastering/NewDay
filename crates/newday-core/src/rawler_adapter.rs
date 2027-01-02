//! Optional adapter from rawler's decoded sensor buffer into NewDay's RAW contract.
//!
//! The adapter deliberately avoids rawler's `apply_scaling` and `develop` helpers.
//! Sensor integers and black/white metadata cross the boundary independently.

use crate::raw::{
    CfaColor, CfaPattern, LevelMap, Orientation, RawColorMatrix, RawDecoder, RawDngTag,
    RawDngTagValue, RawError, RawFrame, RawMetadata, RawRational, RawRect, RawSignedRational,
};
use rawler::formats::tiff::reader::{GenericTiffReader, TiffReader};
use rawler::formats::tiff::value::Value as TiffValue;
use rawler::rawimage::{RawImageData, RawPhotometricInterpretation};

const DNG_VERSION_TAG: u16 = 50_706;
const DNG_PROFILE_TAGS: [u16; 14] = [
    50_710, // CFAPlaneColor
    50_719, // DefaultCropOrigin
    50_720, // DefaultCropSize
    50_721, // ColorMatrix1
    50_722, // ColorMatrix2
    50_723, // CameraCalibration1
    50_724, // CameraCalibration2
    50_727, // AnalogBalance
    50_728, // AsShotNeutral
    50_730, // BaselineExposure
    50_778, // CalibrationIlluminant1
    50_779, // CalibrationIlluminant2
    50_964, // ForwardMatrix1
    50_965, // ForwardMatrix2
];

fn gcd(mut a: usize, mut b: usize) -> usize {
    while b != 0 {
        let remainder = a % b;
        a = b;
        b = remainder;
    }
    a
}

/// Expand Rawler's RGBE plane levels into a repeating single-sample mosaic map.
/// The LCM combines the decoder's spatial repeat with the CFA repeat, so neither
/// spatial variation nor per-color black/white differences are discarded.
fn expand_mosaic_levels(levels: &LevelMap, cfa: &CfaPattern) -> Result<LevelMap, RawError> {
    if levels.width == 0
        || levels.height == 0
        || levels.components == 0
        || cfa.width == 0
        || cfa.height == 0
    {
        return Err(RawError::InvalidLevelMap);
    }
    if levels.components == 1 {
        return Ok(levels.clone());
    }
    if levels.components != 3 && levels.components != 4 {
        return Err(RawError::InvalidLevelMap);
    }

    let width = usize::from(levels.width);
    let height = usize::from(levels.height);
    let cfa_width = usize::from(cfa.width);
    let cfa_height = usize::from(cfa.height);
    let period_width = width / gcd(width, cfa_width) * cfa_width;
    let period_height = height / gcd(height, cfa_height) * cfa_height;
    let output_width = u8::try_from(period_width).map_err(|_| RawError::InvalidLevelMap)?;
    let output_height = u8::try_from(period_height).map_err(|_| RawError::InvalidLevelMap)?;

    let mut values = Vec::with_capacity(period_width * period_height);
    for y in 0..period_height {
        for x in 0..period_width {
            let plane = match cfa
                .color_at(x as u32, y as u32)
                .ok_or(RawError::InvalidCfa)?
            {
                CfaColor::Red => 0,
                CfaColor::Green => 1,
                CfaColor::Blue => 2,
                CfaColor::Extra => 3,
                CfaColor::Monochrome => 0,
            };
            if plane >= usize::from(levels.components) {
                return Err(RawError::InvalidLevelMap);
            }
            values.push(
                levels
                    .value_at(x as u32, y as u32, plane as u8)
                    .ok_or(RawError::InvalidLevelMap)?,
            );
        }
    }
    Ok(LevelMap {
        width: output_width,
        height: output_height,
        components: 1,
        values,
    })
}

#[derive(Debug, Default, Clone, Copy)]
pub struct RawlerDecoder;

impl RawlerDecoder {
    /// Rawler 0.8.0 currently constructs DNG RawImage values with an empty
    /// dng_tags map. Read the small set of profile/plane tags directly from
    /// the same TIFF container so the typed metadata contract is populated.
    fn dng_tags_from_tiff(tiff: &GenericTiffReader) -> Option<Vec<RawDngTag>> {
        let version = tiff.root_ifd().get_entry(DNG_VERSION_TAG)?;
        let mut tags = vec![RawDngTag {
            tag: DNG_VERSION_TAG,
            value: Self::dng_tag_value(&version.value),
        }];

        for tag in DNG_PROFILE_TAGS {
            if let Some(entry) = tiff
                .find_ifds_with_tag(tag)
                .into_iter()
                .find_map(|ifd| ifd.get_entry(tag))
            {
                tags.push(RawDngTag {
                    tag,
                    value: Self::dng_tag_value(&entry.value),
                });
            }
        }

        tags.sort_by_key(|entry| entry.tag);
        Some(tags)
    }

    fn read_dng_tags(path: &std::path::Path) -> Result<Vec<RawDngTag>, RawError> {
        let is_dng_extension = path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("dng"));
        if !is_dng_extension {
            return Ok(Vec::new());
        }

        let mut file = std::fs::File::open(path)
            .map_err(|error| RawError::Decoder(format!("DNG metadata open failed: {error}")))?;
        let tiff = GenericTiffReader::new(&mut file, 0, 0, None, &[])
            .map_err(|error| RawError::Decoder(format!("DNG metadata parse failed: {error}")))?;
        Self::dng_tags_from_tiff(&tiff).ok_or_else(|| {
            RawError::Decoder("DNG container is missing root DNGVersion tag 50706".to_owned())
        })
    }

    fn dng_tag_value(value: &TiffValue) -> RawDngTagValue {
        match value {
            TiffValue::Byte(values) => RawDngTagValue::Byte(values.clone()),
            TiffValue::Ascii(value) => RawDngTagValue::Ascii {
                strings: value.strings().clone(),
                raw_bytes: value.as_bytes().clone(),
            },
            TiffValue::Short(values) => RawDngTagValue::Short(values.clone()),
            TiffValue::Long(values) => RawDngTagValue::Long(values.clone()),
            TiffValue::Rational(values) => RawDngTagValue::Rational(
                values
                    .iter()
                    .map(|value| RawRational {
                        numerator: value.n,
                        denominator: value.d,
                    })
                    .collect(),
            ),
            TiffValue::SByte(values) => RawDngTagValue::SignedByte(values.clone()),
            TiffValue::Undefined(values) => RawDngTagValue::Undefined(values.clone()),
            TiffValue::SShort(values) => RawDngTagValue::SignedShort(values.clone()),
            TiffValue::SLong(values) => RawDngTagValue::SignedLong(values.clone()),
            TiffValue::SRational(values) => RawDngTagValue::SignedRational(
                values
                    .iter()
                    .map(|value| RawSignedRational {
                        numerator: value.n,
                        denominator: value.d,
                    })
                    .collect(),
            ),
            TiffValue::Float(values) => RawDngTagValue::Float(values.clone()),
            TiffValue::Double(values) => RawDngTagValue::Double(values.clone()),
            TiffValue::Unknown(type_id, bytes) => RawDngTagValue::Unknown {
                type_id: *type_id,
                raw_bytes: bytes.clone(),
            },
        }
    }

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

    fn level_maps(
        image: &rawler::RawImage,
        cfa: Option<&CfaPattern>,
    ) -> Result<(LevelMap, LevelMap), RawError> {
        let black = LevelMap {
            width: u8::try_from(image.blacklevel.width).map_err(|_| RawError::InvalidLevelMap)?,
            height: u8::try_from(image.blacklevel.height).map_err(|_| RawError::InvalidLevelMap)?,
            components: u8::try_from(image.blacklevel.cpp)
                .map_err(|_| RawError::InvalidLevelMap)?,
            values: image.blacklevel.as_vec(),
        };
        let mut white_values = image.whitelevel.as_vec();
        if image.cpp == 1 {
            if let Some(cfa) = cfa {
                let white = LevelMap {
                    width: 1,
                    height: 1,
                    components: u8::try_from(white_values.len())
                        .map_err(|_| RawError::InvalidLevelMap)?,
                    values: white_values,
                };
                return Ok((
                    expand_mosaic_levels(&black, cfa)?,
                    expand_mosaic_levels(&white, cfa)?,
                ));
            }
            let first = *white_values.first().ok_or(RawError::InvalidLevelMap)?;
            if white_values.iter().any(|value| *value != first) {
                return Err(RawError::InvalidLevelMap);
            }
            white_values.truncate(1);
        } else {
            if white_values.len() < image.cpp {
                return Err(RawError::InvalidLevelMap);
            }
            white_values.truncate(image.cpp);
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
        let (black_levels, white_levels) = Self::level_maps(&image, cfa.as_ref())?;
        let mut color_matrices = image
            .color_matrix
            .iter()
            .map(|(illuminant, values)| RawColorMatrix {
                illuminant: u16::from(*illuminant),
                provenance: crate::raw::RawMatrixProvenance::DecoderCameraDatabase,
                values: values.clone(),
            })
            .collect::<Vec<_>>();
        color_matrices.sort_by_key(|matrix| matrix.illuminant);
        // On-disk TIFF values are authoritative for modeled DNG tags; retain
        // any additional decoder-provided tags outside the bounded extraction set.
        let mut dng_tags = Self::read_dng_tags(path)?;
        for (tag, value) in &image.dng_tags {
            if !dng_tags.iter().any(|entry| entry.tag == *tag) {
                dng_tags.push(RawDngTag {
                    tag: *tag,
                    value: Self::dng_tag_value(value),
                });
            }
        }
        dng_tags.sort_by_key(|entry| entry.tag);
        let samples = match image.data {
            RawImageData::Integer(data) => data,
            RawImageData::Float(_) => return Err(RawError::UnsupportedSampleFormat),
        };
        // Rawler uses RGBE storage for every Bayer decoder; ordinary RGB Bayer
        // samples intentionally carry NaN in the unused fourth ("E") slot.
        let camera_white_balance_rgb_valid = image.wb_coeffs[..3]
            .iter()
            .all(|value| value.is_finite() && *value > 0.0);
        let rgb_bayer_plane_layout = matches!(
            &image.photometric,
            RawPhotometricInterpretation::Cfa(config)
                if image.cpp == 1
                    && config.colors.colors.as_slice()
                        == [
                            rawler::cfa::CFAColor::RED,
                            rawler::cfa::CFAColor::GREEN,
                            rawler::cfa::CFAColor::BLUE
                        ]
                    && config.cfa.unique_colors() == 3
                    && config.cfa.is_rgb()
        );
        let camera_white_balance_rgb_applicable =
            camera_white_balance_rgb_valid && rgb_bayer_plane_layout;
        let camera_white_balance = camera_white_balance_rgb_applicable.then_some(image.wb_coeffs);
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
            white_balance_rgb_applicable: camera_white_balance_rgb_applicable,
            xyz_to_camera: image.xyz_to_cam,
            color_matrices,
            dng_tags,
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
    fn mosaic_levels_expand_rgb_planes_over_cfa_sites() {
        let cfa = CfaPattern {
            width: 2,
            height: 2,
            cells: vec![
                CfaColor::Red,
                CfaColor::Green,
                CfaColor::Green,
                CfaColor::Blue,
            ],
        };
        let planes = LevelMap {
            width: 1,
            height: 1,
            components: 4,
            values: vec![10.0, 20.0, 30.0, 40.0],
        };
        let expanded = expand_mosaic_levels(&planes, &cfa).unwrap();
        assert_eq!(expanded.width, 2);
        assert_eq!(expanded.height, 2);
        assert_eq!(expanded.components, 1);
        assert_eq!(expanded.values, vec![10.0, 20.0, 20.0, 30.0]);
    }

    #[test]
    fn mosaic_level_expansion_preserves_spatial_repeat() {
        let cfa = CfaPattern {
            width: 2,
            height: 2,
            cells: vec![
                CfaColor::Red,
                CfaColor::Green,
                CfaColor::Green,
                CfaColor::Blue,
            ],
        };
        let levels = LevelMap {
            width: 2,
            height: 1,
            components: 4,
            values: vec![10.0, 20.0, 30.0, 40.0, 11.0, 21.0, 31.0, 41.0],
        };
        let expanded = expand_mosaic_levels(&levels, &cfa).unwrap();
        assert_eq!((expanded.width, expanded.height), (2, 2));
        assert_eq!(expanded.values, vec![10.0, 21.0, 20.0, 31.0]);
    }

    #[test]
    fn pinned_rawler_rational_to_usize_truncates_fractional_crop_values() {
        use rawler::formats::tiff::value::Rational;

        // Rawler 0.8.0's TryFrom<Rational> implementation converts through f32
        // and casts to usize, so 3/2 becomes 1 instead of preserving the fraction.
        assert_eq!(usize::try_from(Rational::new(3, 2)).unwrap(), 1);
        assert_eq!(usize::try_from(Rational::new(0, 0)).unwrap(), 0);
        assert_eq!(usize::try_from(Rational::new(1, 0)).unwrap(), usize::MAX);
    }

    #[test]
    fn dng_tag_conversion_preserves_typed_payloads() {
        let rational = TiffValue::Rational(vec![
            rawler::formats::tiff::value::Rational::new(1, 0),
            rawler::formats::tiff::value::Rational::new(3, 2),
        ]);
        assert_eq!(
            RawlerDecoder::dng_tag_value(&rational),
            RawDngTagValue::Rational(vec![
                RawRational {
                    numerator: 1,
                    denominator: 0,
                },
                RawRational {
                    numerator: 3,
                    denominator: 2,
                },
            ])
        );

        let signed =
            TiffValue::SRational(vec![rawler::formats::tiff::value::SRational::new(-1, 3)]);
        assert_eq!(
            RawlerDecoder::dng_tag_value(&signed),
            RawDngTagValue::SignedRational(vec![RawSignedRational {
                numerator: -1,
                denominator: 3,
            }])
        );

        let ascii = TiffValue::from("DNG profile");
        assert_eq!(
            RawlerDecoder::dng_tag_value(&ascii),
            RawDngTagValue::Ascii {
                strings: vec!["DNG profile".to_owned()],
                raw_bytes: Vec::new(),
            }
        );

        let unknown = TiffValue::Unknown(65000, vec![0, 1, 2, 255]);
        assert_eq!(
            RawlerDecoder::dng_tag_value(&unknown),
            RawDngTagValue::Unknown {
                type_id: 65000,
                raw_bytes: vec![0, 1, 2, 255],
            }
        );
    }

    #[test]
    fn dng_tiff_profile_tags_reach_the_typed_metadata_parser() {
        use crate::dng_profile::DngProfileMetadata;

        let mut bytes = vec![b'I', b'I', 42, 0, 8, 0, 0, 0];
        bytes.extend_from_slice(&6_u16.to_le_bytes());
        fn append_entry(
            bytes: &mut Vec<u8>,
            tag: u16,
            field_type: u16,
            count: u32,
            value: [u8; 4],
        ) {
            bytes.extend_from_slice(&tag.to_le_bytes());
            bytes.extend_from_slice(&field_type.to_le_bytes());
            bytes.extend_from_slice(&count.to_le_bytes());
            bytes.extend_from_slice(&value);
        }
        append_entry(&mut bytes, DNG_VERSION_TAG, 1, 4, [1, 4, 0, 0]);
        append_entry(&mut bytes, 50_710, 1, 3, [0, 1, 2, 0]);
        append_entry(&mut bytes, 50_719, 3, 2, [1, 0, 1, 0]);
        append_entry(&mut bytes, 50_720, 3, 2, [4, 0, 3, 0]);
        append_entry(&mut bytes, 50_721, 5, 9, 86_u32.to_le_bytes());
        append_entry(&mut bytes, 50_778, 3, 1, [17, 0, 0, 0]);
        bytes.extend_from_slice(&0_u32.to_le_bytes());
        for _ in 0..9 {
            bytes.extend_from_slice(&1_u32.to_le_bytes());
            bytes.extend_from_slice(&1_u32.to_le_bytes());
        }

        let tiff = GenericTiffReader::new_with_buffer(bytes, 0, 0, None).unwrap();
        let tags = RawlerDecoder::dng_tags_from_tiff(&tiff).unwrap();
        let (profile, color_planes) = DngProfileMetadata::from_dng_tags(&tags, true)
            .unwrap()
            .unwrap();

        assert_eq!(color_planes, 3);
        assert_eq!(profile.calibration_illuminant_1, Some(17));
        assert_eq!(profile.color_matrix_1.unwrap(), vec![1.0; 9]);
        assert_eq!(
            tags.iter().find(|entry| entry.tag == 50_719).unwrap().value,
            RawDngTagValue::Short(vec![1, 1])
        );
        assert_eq!(
            tags.iter().find(|entry| entry.tag == 50_720).unwrap().value,
            RawDngTagValue::Short(vec![4, 3])
        );
        assert!(tags.windows(2).all(|pair| pair[0].tag < pair[1].tag));
    }

    #[test]
    fn non_dng_tiff_without_dng_version_does_not_emit_profile_tags() {
        let mut bytes = vec![b'I', b'I', 42, 0, 8, 0, 0, 0];
        bytes.extend_from_slice(&1_u16.to_le_bytes());
        bytes.extend_from_slice(&50_710_u16.to_le_bytes());
        bytes.extend_from_slice(&1_u16.to_le_bytes());
        bytes.extend_from_slice(&3_u32.to_le_bytes());
        bytes.extend_from_slice(&[0, 1, 2, 0]);
        bytes.extend_from_slice(&0_u32.to_le_bytes());

        let tiff = GenericTiffReader::new_with_buffer(bytes, 0, 0, None).unwrap();
        assert!(RawlerDecoder::dng_tags_from_tiff(&tiff).is_none());
    }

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
