//! NewDay's CPU-side image-engine contracts.
//!
//! The default build stays lightweight; the optional `rawler-decoder` feature
//! provides a sensor-only RAW adapter. CPU contracts remain deterministic and
//! testable independently of the desktop shell and GPU backend.

#[cfg(feature = "dng-color")]
pub mod dng_color_adapter;
pub mod dng_profile;
pub mod gpu_allocation_budget;
pub mod gpu_budget;
pub mod gpu_cache;
pub mod gpu_runtime;
#[cfg(feature = "native-raw-develop")]
pub mod native_camera_profile;

pub mod color {
    /// Linear-light RGB in the sRGB primaries. Values are not clamped: scene data
    /// may legitimately contain values below zero or above one during processing.
    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct LinearSrgb(pub [f32; 3]);

    /// Display-encoded sRGB values. This type is for interchange/display only.
    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct EncodedSrgb(pub [f32; 3]);

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub struct IccProfileId(pub [u8; 32]);

    pub fn srgb_decode(v: f32) -> f32 {
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    }

    pub fn srgb_encode(v: f32) -> f32 {
        if v <= 0.0031308 {
            12.92 * v
        } else {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        }
    }

    impl From<EncodedSrgb> for LinearSrgb {
        fn from(value: EncodedSrgb) -> Self {
            Self(value.0.map(srgb_decode))
        }
    }

    impl From<LinearSrgb> for EncodedSrgb {
        fn from(value: LinearSrgb) -> Self {
            Self(value.0.map(srgb_encode))
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn srgb_transfer_round_trips_representative_values() {
            for v in [0.0, 0.001, 0.04045, 0.18, 0.5, 1.0] {
                let out = srgb_encode(srgb_decode(v));
                assert!((out - v).abs() < 1e-6, "{v} -> {out}");
            }
        }

        #[test]
        fn transfer_functions_do_not_clamp_scene_values() {
            assert!(srgb_decode(1.5) > 1.0);
            assert!(srgb_encode(-0.1) < 0.0);
        }
    }
}

pub mod raw {
    use std::fmt;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum CfaColor {
        Red,
        Green,
        Blue,
        Extra,
        Monochrome,
    }

    /// Repeating sensor mosaic. The pattern is stored in row-major order and may
    /// represent Bayer, X-Trans or other repeating mosaics without special cases.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct CfaPattern {
        pub width: u8,
        pub height: u8,
        pub cells: Vec<CfaColor>,
    }

    impl CfaPattern {
        pub fn color_at(&self, x: u32, y: u32) -> Option<CfaColor> {
            if self.width == 0
                || self.height == 0
                || self.cells.len() != usize::from(self.width) * usize::from(self.height)
            {
                return None;
            }
            let index = (y as usize % usize::from(self.height)) * usize::from(self.width)
                + (x as usize % usize::from(self.width));
            self.cells.get(index).copied()
        }

        pub fn shifted(&self, x: u32, y: u32) -> Option<Self> {
            self.color_at(0, 0)?;
            let mut cells = Vec::with_capacity(self.cells.len());
            for row in 0..u32::from(self.height) {
                for col in 0..u32::from(self.width) {
                    cells.push(self.color_at(col + x, row + y)?);
                }
            }
            Some(Self {
                width: self.width,
                height: self.height,
                cells,
            })
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct RawRect {
        pub x: u32,
        pub y: u32,
        pub width: u32,
        pub height: u32,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Orientation {
        Normal,
        MirrorHorizontal,
        Rotate180,
        MirrorVertical,
        Transpose,
        Rotate90,
        Transverse,
        Rotate270,
        Unknown,
    }

    /// A repeating level grid. width × height describes its spatial period;
    /// components describes values stored at each grid position.
    #[derive(Debug, Clone, PartialEq)]
    pub struct LevelMap {
        pub width: u8,
        pub height: u8,
        pub components: u8,
        pub values: Vec<f32>,
    }

    impl LevelMap {
        pub fn value_at(&self, x: u32, y: u32, component: u8) -> Option<f32> {
            if self.width == 0
                || self.height == 0
                || self.components == 0
                || component >= self.components
                || self.values.len()
                    != usize::from(self.width)
                        * usize::from(self.height)
                        * usize::from(self.components)
            {
                return None;
            }
            let i = ((y as usize % usize::from(self.height)) * usize::from(self.width)
                + (x as usize % usize::from(self.width)))
                * usize::from(self.components)
                + usize::from(component);
            self.values.get(i).copied()
        }

        fn validate(&self) -> bool {
            self.width > 0
                && self.height > 0
                && self.components > 0
                && self.values.len()
                    == usize::from(self.width)
                        * usize::from(self.height)
                        * usize::from(self.components)
                && self.values.iter().all(|v| v.is_finite())
        }
    }

    /// How a camera matrix entered the metadata contract.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum RawMatrixProvenance {
        /// Matrix declared by a DNG file's ColorMatrix tags.
        EmbeddedDng,
        /// Matrix supplied by the decoder's bundled camera database.
        DecoderCameraDatabase,
    }

    /// One camera color matrix, associated with a DNG calibration illuminant code.
    /// The flattened coefficients are preserved without assuming a fixed matrix shape.
    #[derive(Debug, Clone, PartialEq)]
    pub struct RawColorMatrix {
        pub illuminant: u16,
        pub provenance: RawMatrixProvenance,
        pub values: Vec<f32>,
    }

    /// An exact unsigned TIFF/DNG rational pair. A zero denominator is retained
    /// because the RAW metadata layer preserves source values, not interpretations.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct RawRational {
        pub numerator: u32,
        pub denominator: u32,
    }

    /// An exact signed TIFF/DNG rational pair.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct RawSignedRational {
        pub numerator: i32,
        pub denominator: i32,
    }

    /// Typed TIFF field payload from Rawler. Numeric values remain typed rather than
    /// being serialized to host-endian bytes; opaque and unknown payloads stay bytes.
    #[derive(Debug, Clone, PartialEq)]
    pub enum RawDngTagValue {
        Byte(Vec<u8>),
        Ascii {
            strings: Vec<String>,
            raw_bytes: Vec<u8>,
        },
        Short(Vec<u16>),
        Long(Vec<u32>),
        Rational(Vec<RawRational>),
        SignedByte(Vec<i8>),
        Undefined(Vec<u8>),
        SignedShort(Vec<i16>),
        SignedLong(Vec<i32>),
        SignedRational(Vec<RawSignedRational>),
        Float(Vec<f32>),
        Double(Vec<f64>),
        Unknown {
            type_id: u16,
            raw_bytes: Vec<u8>,
        },
    }

    /// DNG/TIFF tag keyed by its on-disk numeric identifier.
    #[derive(Debug, Clone, PartialEq)]
    pub struct RawDngTag {
        pub tag: u16,
        pub value: RawDngTagValue,
    }

    #[derive(Debug, Clone, PartialEq)]
    pub struct RawMetadata {
        pub make: String,
        pub model: String,
        pub width: u32,
        pub height: u32,
        pub bits_per_sample: u8,
        pub components_per_pixel: u8,
        pub cfa: Option<CfaPattern>,
        pub black_levels: LevelMap,
        pub white_levels: LevelMap,
        /// Positive RGB gains in Rawler's RGBE layout; the E slot is absent for ordinary Bayer RGB.
        pub camera_white_balance: Option<[f32; 4]>,
        /// True only when the CFA/decoder plane mapping supports RGB gain application.
        pub white_balance_rgb_applicable: bool,
        /// Decoder-provided XYZ-to-camera matrix; not yet a complete camera profile.
        pub xyz_to_camera: [[f32; 3]; 4],
        /// Per-illuminant camera matrices retained for dual-illuminant profiling.
        pub color_matrices: Vec<RawColorMatrix>,
        /// All DNG tag values exposed by the decoder, sorted by tag number.
        pub dng_tags: Vec<RawDngTag>,
        pub active_area: Option<RawRect>,
        pub recommended_crop: Option<RawRect>,
        /// DNG DefaultCrop resolved to the full sensor coordinate system.
        pub dng_default_crop: Option<RawRect>,
        /// Masked/optical-black regions; deliberately distinct from visible crop.
        pub masked_areas: Vec<RawRect>,
        pub orientation: Orientation,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum RawError {
        InvalidDimensions,
        InvalidBitDepth(u8),
        InvalidComponentCount(u8),
        InvalidLevels,
        InvalidLevelMap,
        InvalidCfa,
        InvalidArea,
        InvalidWhiteBalance,
        InvalidColorMatrix,
        InvalidDngTag,
        InvalidBufferLength { expected: usize, actual: usize },
        Decoder(String),
        UnsupportedSampleFormat,
    }

    impl fmt::Display for RawError {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(f, "{self:?}")
        }
    }
    impl std::error::Error for RawError {}

    #[derive(Debug, Clone)]
    pub struct RawFrame {
        pub metadata: RawMetadata,
        /// Unmodified unpacked sensor samples. No WB, demosaic, gamma or RGB transform
        /// is permitted at this boundary.
        pub samples: Vec<u16>,
    }

    impl RawFrame {
        pub fn validate(&self) -> Result<(), RawError> {
            let m = &self.metadata;
            if m.width == 0 || m.height == 0 {
                return Err(RawError::InvalidDimensions);
            }
            if !(1..=16).contains(&m.bits_per_sample) {
                return Err(RawError::InvalidBitDepth(m.bits_per_sample));
            }
            if m.components_per_pixel == 0 {
                return Err(RawError::InvalidComponentCount(0));
            }
            let expected = (m.width as usize)
                .checked_mul(m.height as usize)
                .and_then(|n| n.checked_mul(usize::from(m.components_per_pixel)))
                .ok_or(RawError::InvalidDimensions)?;
            if self.samples.len() != expected {
                return Err(RawError::InvalidBufferLength {
                    expected,
                    actual: self.samples.len(),
                });
            }
            if !m.black_levels.validate() || !m.white_levels.validate() {
                return Err(RawError::InvalidLevelMap);
            }
            for y in 0..u32::from(m.black_levels.height.max(m.white_levels.height)) {
                for x in 0..u32::from(m.black_levels.width.max(m.white_levels.width)) {
                    for component in 0..m.components_per_pixel {
                        let black_component = if m.black_levels.components == 1 {
                            0
                        } else {
                            component
                        };
                        let white_component = if m.white_levels.components == 1 {
                            0
                        } else {
                            component
                        };
                        if (m.black_levels.components != 1
                            && m.black_levels.components != m.components_per_pixel)
                            || (m.white_levels.components != 1
                                && m.white_levels.components != m.components_per_pixel)
                        {
                            return Err(RawError::InvalidLevelMap);
                        }
                        let black = m
                            .black_levels
                            .value_at(x, y, black_component)
                            .ok_or(RawError::InvalidLevelMap)?;
                        let white = m
                            .white_levels
                            .value_at(x, y, white_component)
                            .ok_or(RawError::InvalidLevelMap)?;
                        if white <= black {
                            return Err(RawError::InvalidLevels);
                        }
                    }
                }
            }
            if let Some(cfa) = &m.cfa {
                if cfa.width == 0
                    || cfa.height == 0
                    || cfa.cells.len() != usize::from(cfa.width) * usize::from(cfa.height)
                {
                    return Err(RawError::InvalidCfa);
                }
            }
            if let Some(wb) = m.camera_white_balance {
                if wb[..3].iter().any(|v| !v.is_finite() || *v <= 0.0) {
                    return Err(RawError::InvalidWhiteBalance);
                }
            }
            if m.white_balance_rgb_applicable
                && (m.camera_white_balance.is_none()
                    || m.components_per_pixel != 1
                    || !m.cfa.as_ref().is_some_and(|cfa| {
                        let red = cfa.cells.iter().filter(|c| **c == CfaColor::Red).count();
                        let green = cfa.cells.iter().filter(|c| **c == CfaColor::Green).count();
                        let blue = cfa.cells.iter().filter(|c| **c == CfaColor::Blue).count();
                        red == 1
                            && green == 2
                            && blue == 1
                            && cfa.cells.iter().all(|color| {
                                matches!(color, CfaColor::Red | CfaColor::Green | CfaColor::Blue)
                            })
                    }))
            {
                return Err(RawError::InvalidWhiteBalance);
            }
            if m.xyz_to_camera
                .iter()
                .flatten()
                .any(|value| !value.is_finite())
            {
                return Err(RawError::InvalidColorMatrix);
            }
            let mut illuminants = std::collections::BTreeSet::new();
            for matrix in &m.color_matrices {
                if matrix.values.is_empty()
                    || matrix.values.iter().any(|value| !value.is_finite())
                    || !illuminants.insert(matrix.illuminant)
                {
                    return Err(RawError::InvalidColorMatrix);
                }
            }
            let mut tag_ids = std::collections::BTreeSet::new();
            for tag in &m.dng_tags {
                if !tag_ids.insert(tag.tag) {
                    return Err(RawError::InvalidDngTag);
                }
            }
            let valid_area = |a: RawRect| {
                a.width > 0
                    && a.height > 0
                    && u64::from(a.x) + u64::from(a.width) <= u64::from(m.width)
                    && u64::from(a.y) + u64::from(a.height) <= u64::from(m.height)
            };
            if m.active_area.is_some_and(|a| !valid_area(a))
                || m.recommended_crop.is_some_and(|a| !valid_area(a))
                || m.dng_default_crop.is_some_and(|a| !valid_area(a))
                || m.masked_areas.iter().any(|&a| !valid_area(a))
            {
                return Err(RawError::InvalidArea);
            }
            Ok(())
        }
    }

    impl RawFrame {
        /// Convert unpacked sensor integers to black-subtracted, white-normalized
        /// floating-point samples. Values are deliberately not clipped, so negative
        /// offsets and highlight headroom remain available to later processing.
        pub fn normalized_samples(&self) -> Result<Vec<f32>, RawError> {
            self.validate()?;
            let level_components = usize::from(self.metadata.black_levels.components);
            let pixel_components = usize::from(self.metadata.components_per_pixel);
            if level_components != 1 && level_components != pixel_components {
                return Err(RawError::InvalidLevelMap);
            }

            let width = self.metadata.width as usize;
            let height = self.metadata.height as usize;
            let mut normalized = Vec::with_capacity(self.samples.len());
            for y in 0..height {
                for x in 0..width {
                    for component in 0..pixel_components {
                        let black_component = if level_components == 1 {
                            0
                        } else {
                            component as u8
                        };
                        let white_components = usize::from(self.metadata.white_levels.components);
                        let white_component = if white_components == 1 {
                            0
                        } else {
                            component as u8
                        };
                        let black = self
                            .metadata
                            .black_levels
                            .value_at(x as u32, y as u32, black_component)
                            .ok_or(RawError::InvalidLevelMap)?;
                        let white = self
                            .metadata
                            .white_levels
                            .value_at(x as u32, y as u32, white_component)
                            .ok_or(RawError::InvalidLevelMap)?;
                        let sample = self.samples[(y * width + x) * pixel_components + component];
                        normalized.push((f32::from(sample) - black) / (white - black));
                    }
                }
            }
            Ok(normalized)
        }
    }

    /// Adapter boundary for LibRaw, rawler or another independently evaluated decoder.
    /// Implementations must document unpacking, orientation, CFA and level semantics.
    pub trait RawDecoder: Send + Sync {
        fn name(&self) -> &'static str;
        fn decode_sensor(&self, path: &std::path::Path) -> Result<RawFrame, RawError>;
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn frame() -> RawFrame {
            RawFrame {
                metadata: RawMetadata {
                    make: "Nikon".into(),
                    model: "NIKON D850".into(),
                    width: 2,
                    height: 2,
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
                        width: 2,
                        height: 2,
                        components: 1,
                        values: vec![256.0, 256.0, 256.0, 256.0],
                    },
                    white_levels: LevelMap {
                        width: 2,
                        height: 2,
                        components: 1,
                        values: vec![16383.0, 16383.0, 16383.0, 16383.0],
                    },
                    camera_white_balance: None,
                    white_balance_rgb_applicable: false,
                    xyz_to_camera: [
                        [1.0, 0.0, 0.0],
                        [0.0, 1.0, 0.0],
                        [0.0, 0.0, 1.0],
                        [0.0, 0.0, 0.0],
                    ],
                    color_matrices: vec![],
                    dng_tags: vec![],
                    active_area: None,
                    recommended_crop: None,
                    dng_default_crop: None,
                    masked_areas: vec![],
                    orientation: Orientation::Normal,
                },
                samples: vec![256, 1024, 4096, 16000],
            }
        }

        #[test]
        fn validates_spatially_varying_levels_and_cfa() {
            let mut f = frame();
            f.metadata.black_levels.values = vec![250.0, 251.0, 252.0, 253.0];
            assert!(f.validate().is_ok());
            assert_eq!(f.metadata.black_levels.value_at(1, 0, 0), Some(251.0));
            assert_eq!(
                f.metadata
                    .cfa
                    .as_ref()
                    .unwrap()
                    .shifted(1, 1)
                    .unwrap()
                    .cells,
                vec![
                    CfaColor::Blue,
                    CfaColor::Green,
                    CfaColor::Green,
                    CfaColor::Red
                ]
            );
        }

        #[test]
        fn sample_count_includes_components_per_pixel() {
            let mut f = frame();
            f.metadata.components_per_pixel = 3;
            assert!(matches!(
                f.validate(),
                Err(RawError::InvalidBufferLength {
                    expected: 12,
                    actual: 4
                })
            ));
        }

        #[test]
        fn rejects_mismatched_level_map_and_invalid_crop() {
            let mut f = frame();
            f.metadata.white_levels.width = 1;
            assert_eq!(f.validate(), Err(RawError::InvalidLevelMap));
            let mut f = frame();
            f.metadata.active_area = Some(RawRect {
                x: 1,
                y: 1,
                width: 2,
                height: 2,
            });
            assert_eq!(f.validate(), Err(RawError::InvalidArea));
        }

        #[test]
        fn rejects_invalid_levels_and_white_balance() {
            let mut f = frame();
            f.metadata.white_levels.values[0] = 100.0;
            assert_eq!(f.validate(), Err(RawError::InvalidLevels));
            let mut f = frame();
            f.metadata.camera_white_balance = Some([1.0, 0.0, 1.0, 1.0]);
            assert_eq!(f.validate(), Err(RawError::InvalidWhiteBalance));
        }

        #[test]
        fn normalizes_sensor_samples_without_clipping() {
            let mut f = frame();
            f.samples = vec![0, 256, 16383, 20000];
            let normalized = f.normalized_samples().unwrap();
            assert!(normalized[0] < 0.0);
            assert_eq!(normalized[1], 0.0);
            assert_eq!(normalized[2], 1.0);
            assert!(normalized[3] > 1.0);
        }

        #[test]
        fn normalization_supports_component_specific_levels() {
            let mut f = frame();
            f.metadata.components_per_pixel = 3;
            f.samples = vec![
                256, 512, 768, 16383, 8192, 4096, 256, 512, 768, 16383, 8192, 4096,
            ];
            f.metadata.black_levels = LevelMap {
                width: 1,
                height: 1,
                components: 3,
                values: vec![256.0, 512.0, 768.0],
            };
            f.metadata.white_levels = LevelMap {
                width: 1,
                height: 1,
                components: 3,
                values: vec![16383.0, 8192.0, 4096.0],
            };
            let normalized = f.normalized_samples().unwrap();
            assert_eq!(&normalized[..3], &[0.0, 0.0, 0.0]);
            assert_eq!(&normalized[3..6], &[1.0, 1.0, 1.0]);
        }

        #[test]
        fn validates_illuminant_specific_camera_matrices() {
            let mut f = frame();
            f.metadata.color_matrices = vec![
                RawColorMatrix {
                    illuminant: 1,
                    provenance: RawMatrixProvenance::EmbeddedDng,
                    values: vec![1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
                },
                RawColorMatrix {
                    illuminant: 21,
                    provenance: RawMatrixProvenance::EmbeddedDng,
                    values: vec![0.9, 0.0, 0.1, 0.0, 1.0, 0.0, 0.1, 0.0, 0.9],
                },
            ];
            assert!(f.validate().is_ok());

            f.metadata.color_matrices.push(RawColorMatrix {
                illuminant: 1,
                provenance: RawMatrixProvenance::EmbeddedDng,
                values: vec![1.0],
            });
            assert_eq!(f.validate(), Err(RawError::InvalidColorMatrix));
        }

        #[test]
        fn rejects_non_finite_illuminant_camera_matrix_coefficients() {
            let mut f = frame();
            f.metadata.color_matrices = vec![RawColorMatrix {
                illuminant: 1,
                provenance: RawMatrixProvenance::EmbeddedDng,
                values: vec![1.0, f32::NAN],
            }];
            assert_eq!(f.validate(), Err(RawError::InvalidColorMatrix));
        }

        #[test]
        fn rejects_non_finite_camera_matrix() {
            let mut f = frame();
            f.metadata.xyz_to_camera[0][0] = f32::NAN;
            assert_eq!(f.validate(), Err(RawError::InvalidColorMatrix));
        }

        #[test]
        fn preserves_typed_dng_tags_and_exact_rationals() {
            let mut f = frame();
            f.metadata.dng_tags = vec![
                RawDngTag {
                    tag: 50708,
                    value: RawDngTagValue::Float(vec![0.1, 0.2, 0.3]),
                },
                RawDngTag {
                    tag: 50709,
                    value: RawDngTagValue::Rational(vec![
                        RawRational {
                            numerator: 1,
                            denominator: 0,
                        },
                        RawRational {
                            numerator: 3,
                            denominator: 2,
                        },
                    ]),
                },
                RawDngTag {
                    tag: 50964,
                    value: RawDngTagValue::Undefined(vec![0, 1, 2, 255]),
                },
            ];
            assert!(f.validate().is_ok());
            assert_eq!(
                f.metadata.dng_tags[1].value,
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
            assert_eq!(
                f.metadata.dng_tags[2].value,
                RawDngTagValue::Undefined(vec![0, 1, 2, 255])
            );
        }

        #[test]
        fn rejects_duplicate_dng_tag_ids() {
            let mut f = frame();
            f.metadata.dng_tags = vec![
                RawDngTag {
                    tag: 50708,
                    value: RawDngTagValue::Byte(vec![1]),
                },
                RawDngTag {
                    tag: 50708,
                    value: RawDngTagValue::Byte(vec![2]),
                },
            ];
            assert_eq!(f.validate(), Err(RawError::InvalidDngTag));
        }

        #[test]
        fn accepts_rgb_white_balance_with_unused_nan_extra_plane() {
            let mut f = frame();
            f.metadata.camera_white_balance = Some([2.0, 1.0, 1.5, f32::NAN]);
            f.metadata.white_balance_rgb_applicable = true;
            assert!(f.validate().is_ok());
        }

        #[test]
        fn rejects_invalid_rgb_white_balance_even_when_extra_is_unused() {
            let mut f = frame();
            f.metadata.camera_white_balance = Some([2.0, f32::NAN, 1.5, f32::NAN]);
            f.metadata.white_balance_rgb_applicable = true;
            assert_eq!(f.validate(), Err(RawError::InvalidWhiteBalance));
        }

        #[test]
        fn rejects_rgb_white_balance_application_for_non_rgb_cfa() {
            let mut f = frame();
            f.metadata.cfa.as_mut().unwrap().cells[3] = CfaColor::Extra;
            f.metadata.camera_white_balance = Some([2.0, 1.0, 1.5, f32::NAN]);
            f.metadata.white_balance_rgb_applicable = true;
            assert_eq!(f.validate(), Err(RawError::InvalidWhiteBalance));
        }

        #[test]
        fn rejects_mismatched_sensor_buffer() {
            let mut f = frame();
            f.samples.pop();
            assert!(matches!(
                f.validate(),
                Err(RawError::InvalidBufferLength { .. })
            ));
        }
    }
}

pub mod graph {
    use std::collections::{BTreeMap, BTreeSet, VecDeque};

    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub struct NodeId(pub u64);

    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub enum Quality {
        Thumbnail,
        Preview,
        Interactive,
        Viewport,
        Full,
        Export,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub struct Roi {
        pub x: u32,
        pub y: u32,
        pub width: u32,
        pub height: u32,
        pub scale_milli: u32,
    }

    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub struct RoiHalo {
        pub left: u32,
        pub top: u32,
        pub right: u32,
        pub bottom: u32,
    }

    impl Roi {
        fn expanded(self, halo: RoiHalo) -> Self {
            let x = self.x.saturating_sub(halo.left);
            let y = self.y.saturating_sub(halo.top);
            let right = (u64::from(self.x) + u64::from(self.width) + u64::from(halo.right))
                .min(u64::from(u32::MAX));
            let bottom = (u64::from(self.y) + u64::from(self.height) + u64::from(halo.bottom))
                .min(u64::from(u32::MAX));
            Self {
                x,
                y,
                width: (right.saturating_sub(u64::from(x))) as u32,
                height: (bottom.saturating_sub(u64::from(y))) as u32,
                scale_milli: self.scale_milli,
            }
        }

        fn union(self, other: Self) -> Option<Self> {
            if self.scale_milli != other.scale_milli {
                return None;
            }
            let x = self.x.min(other.x);
            let y = self.y.min(other.y);
            let right = (u64::from(self.x) + u64::from(self.width))
                .max(u64::from(other.x) + u64::from(other.width));
            let bottom = (u64::from(self.y) + u64::from(self.height))
                .max(u64::from(other.y) + u64::from(other.height));
            Some(Self {
                x,
                y,
                width: (right - u64::from(x)).min(u64::from(u32::MAX)) as u32,
                height: (bottom - u64::from(y)).min(u64::from(u32::MAX)) as u32,
                scale_milli: self.scale_milli,
            })
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Node {
        pub id: NodeId,
        pub inputs: Vec<NodeId>,
        /// Stable operation identifier, not a display label.
        pub operation: String,
        /// Canonically serialized parameters must be hashed by the caller.
        pub parameter_fingerprint: [u8; 32],
        pub algorithm_version: u32,
        pub enabled: bool,
        /// Extra source pixels required around each requested output region.
        pub input_halo: RoiHalo,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum GraphError {
        DuplicateNode(NodeId),
        MissingInput { node: NodeId, input: NodeId },
        UnknownNode(NodeId),
        InvalidRoi,
        IncompatibleRoiScale,
        Cycle,
    }

    #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
    pub struct CacheKey {
        pub source_fingerprint: [u8; 32],
        pub node: NodeId,
        pub upstream_fingerprint: [u8; 32],
        pub parameter_fingerprint: [u8; 32],
        pub algorithm_version: u32,
        pub roi: Roi,
        pub quality: Quality,
        pub color_context_fingerprint: [u8; 32],
    }

    #[derive(Debug, Default, Clone)]
    pub struct ProcessingGraph {
        nodes: BTreeMap<NodeId, Node>,
    }

    impl ProcessingGraph {
        pub fn insert(&mut self, node: Node) -> Result<(), GraphError> {
            if self.nodes.contains_key(&node.id) {
                return Err(GraphError::DuplicateNode(node.id));
            }
            for input in &node.inputs {
                if !self.nodes.contains_key(input) {
                    return Err(GraphError::MissingInput {
                        node: node.id,
                        input: *input,
                    });
                }
            }
            let id = node.id;
            self.nodes.insert(id, node);
            if let Err(error) = self.topological_order() {
                self.nodes.remove(&id);
                return Err(error);
            }
            Ok(())
        }

        pub fn topological_order(&self) -> Result<Vec<NodeId>, GraphError> {
            let mut indegree: BTreeMap<NodeId, usize> =
                self.nodes.keys().map(|id| (*id, 0)).collect();
            let mut outgoing: BTreeMap<NodeId, Vec<NodeId>> = BTreeMap::new();
            for node in self.nodes.values() {
                for input in &node.inputs {
                    if !self.nodes.contains_key(input) {
                        return Err(GraphError::MissingInput {
                            node: node.id,
                            input: *input,
                        });
                    }
                    *indegree.get_mut(&node.id).expect("node exists") += 1;
                    outgoing.entry(*input).or_default().push(node.id);
                }
            }
            let mut ready: BTreeSet<NodeId> = indegree
                .iter()
                .filter_map(|(id, degree)| (*degree == 0).then_some(*id))
                .collect();
            let mut order = Vec::with_capacity(self.nodes.len());
            while let Some(id) = ready.pop_first() {
                order.push(id);
                if let Some(children) = outgoing.get(&id) {
                    for child in children {
                        let degree = indegree.get_mut(child).expect("child exists");
                        *degree -= 1;
                        if *degree == 0 {
                            ready.insert(*child);
                        }
                    }
                }
            }
            if order.len() != self.nodes.len() {
                return Err(GraphError::Cycle);
            }
            Ok(order)
        }

        /// Return the changed node and all transitive dependents. Cache entries for
        /// unrelated branches remain valid.
        pub fn invalidation_set(&self, changed: NodeId) -> BTreeSet<NodeId> {
            let mut invalid = BTreeSet::from([changed]);
            let mut queue = VecDeque::from([changed]);
            while let Some(parent) = queue.pop_front() {
                for node in self.nodes.values() {
                    if node.inputs.contains(&parent) && invalid.insert(node.id) {
                        queue.push_back(node.id);
                    }
                }
            }
            invalid
        }

        /// Propagate a same-scale, spatially aligned output ROI backwards through
        /// the graph. Branches that converge on one node are merged into one source
        /// rectangle. Image-bound clipping is performed later by the tile planner.
        pub fn required_rois(
            &self,
            output: NodeId,
            requested: Roi,
        ) -> Result<BTreeMap<NodeId, Roi>, GraphError> {
            if !self.nodes.contains_key(&output) {
                return Err(GraphError::UnknownNode(output));
            }
            if requested.width == 0
                || requested.height == 0
                || requested.scale_milli == 0
                || u64::from(requested.x) + u64::from(requested.width) > u64::from(u32::MAX)
                || u64::from(requested.y) + u64::from(requested.height) > u64::from(u32::MAX)
            {
                return Err(GraphError::InvalidRoi);
            }

            let order = self.topological_order()?;
            let mut required = BTreeMap::from([(output, requested)]);
            for id in order.into_iter().rev() {
                let Some(node) = self.nodes.get(&id) else {
                    continue;
                };
                let Some(output_roi) = required.get(&id).copied() else {
                    continue;
                };
                let input_roi = output_roi.expanded(node.input_halo);
                for input in &node.inputs {
                    if let Some(existing) = required.get(input).copied() {
                        let merged = existing
                            .union(input_roi)
                            .ok_or(GraphError::IncompatibleRoiScale)?;
                        required.insert(*input, merged);
                    } else {
                        required.insert(*input, input_roi);
                    }
                }
            }
            Ok(required)
        }

        pub fn node(&self, id: NodeId) -> Option<&Node> {
            self.nodes.get(&id)
        }
    }

    /// Small deterministic FNV-1a helper for tests and non-authoritative labels only.
    /// Cache identity fields use 256-bit digests supplied by canonical serializers.
    pub fn stable_fingerprint(bytes: &[u8]) -> u64 {
        bytes.iter().fold(0xcbf29ce484222325_u64, |hash, byte| {
            (hash ^ u64::from(*byte)).wrapping_mul(0x100000001b3)
        })
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn node(id: u64, inputs: &[u64]) -> Node {
            Node {
                id: NodeId(id),
                inputs: inputs.iter().copied().map(NodeId).collect(),
                operation: "test".into(),
                parameter_fingerprint: [id as u8; 32],
                algorithm_version: 1,
                enabled: true,
                input_halo: RoiHalo::default(),
            }
        }

        #[test]
        fn topological_order_is_deterministic() {
            let mut g = ProcessingGraph::default();
            g.insert(node(1, &[])).unwrap();
            g.insert(node(2, &[])).unwrap();
            g.insert(node(3, &[1, 2])).unwrap();
            assert_eq!(
                g.topological_order().unwrap(),
                vec![NodeId(1), NodeId(2), NodeId(3)]
            );
        }

        #[test]
        fn invalidation_is_limited_to_descendants() {
            let mut g = ProcessingGraph::default();
            g.insert(node(1, &[])).unwrap();
            g.insert(node(2, &[1])).unwrap();
            g.insert(node(3, &[2])).unwrap();
            g.insert(node(4, &[])).unwrap();
            assert_eq!(
                g.invalidation_set(NodeId(1)),
                BTreeSet::from([NodeId(1), NodeId(2), NodeId(3)])
            );
        }

        #[test]
        fn rejects_missing_inputs_without_mutating_graph() {
            let mut g = ProcessingGraph::default();
            assert_eq!(
                g.insert(node(1, &[2])),
                Err(GraphError::MissingInput {
                    node: NodeId(1),
                    input: NodeId(2)
                })
            );
            assert!(g.topological_order().unwrap().is_empty());
        }

        #[test]
        fn roi_requirements_propagate_halos_backwards() {
            let mut g = ProcessingGraph::default();
            let mut source = node(1, &[]);
            source.input_halo = RoiHalo::default();
            g.insert(source).unwrap();
            let mut blur = node(2, &[1]);
            blur.input_halo = RoiHalo {
                left: 2,
                top: 3,
                right: 4,
                bottom: 5,
            };
            g.insert(blur).unwrap();
            g.insert(node(3, &[2])).unwrap();

            let required = g
                .required_rois(
                    NodeId(3),
                    Roi {
                        x: 10,
                        y: 20,
                        width: 30,
                        height: 40,
                        scale_milli: 1000,
                    },
                )
                .unwrap();
            assert_eq!(
                required[&NodeId(3)],
                Roi {
                    x: 10,
                    y: 20,
                    width: 30,
                    height: 40,
                    scale_milli: 1000,
                }
            );
            assert_eq!(required[&NodeId(2)], required[&NodeId(3)]);
            assert_eq!(
                required[&NodeId(1)],
                Roi {
                    x: 8,
                    y: 17,
                    width: 36,
                    height: 48,
                    scale_milli: 1000,
                }
            );
        }

        #[test]
        fn roi_branches_merge_and_reject_mixed_scales() {
            let mut g = ProcessingGraph::default();
            g.insert(node(1, &[])).unwrap();
            g.insert(node(2, &[1])).unwrap();
            g.insert(node(3, &[1])).unwrap();
            g.insert(node(4, &[2, 3])).unwrap();
            let required = g
                .required_rois(
                    NodeId(4),
                    Roi {
                        x: 5,
                        y: 5,
                        width: 10,
                        height: 10,
                        scale_milli: 1000,
                    },
                )
                .unwrap();
            assert_eq!(required[&NodeId(1)].width, 10);

            assert_eq!(
                g.required_rois(
                    NodeId(4),
                    Roi {
                        x: 5,
                        y: 5,
                        width: 10,
                        height: 10,
                        scale_milli: 0,
                    }
                ),
                Err(GraphError::InvalidRoi)
            );
            assert_eq!(
                g.required_rois(
                    NodeId(99),
                    Roi {
                        x: 0,
                        y: 0,
                        width: 1,
                        height: 1,
                        scale_milli: 1000,
                    }
                ),
                Err(GraphError::UnknownNode(NodeId(99)))
            );
        }

        #[test]
        fn fingerprint_is_stable() {
            assert_eq!(stable_fingerprint(b"newday"), stable_fingerprint(b"newday"));
            assert_ne!(stable_fingerprint(b"newday"), stable_fingerprint(b"NewDay"));
        }
    }
}
#[cfg(feature = "rawler-decoder")]
pub mod rawler_adapter;

#[cfg(feature = "icc-lcms2")]
pub mod color_pipeline;

#[cfg(feature = "icc-lcms2")]
pub mod icc;

#[cfg(feature = "raster-image")]
pub mod raster;

pub mod demosaic;
pub mod engine;
pub mod executor;
pub mod gpu;
pub mod gpu_graph;
pub mod gpu_residency;
pub mod gpu_retirement;
pub use gpu_graph::{
    GpuGraphParameters, GpuNodeParameters, GpuOperationRegistry, GpuRegistryError,
};
pub use gpu_retirement::{
    GpuDeviceGeneration, GpuDeviceOwner, RetirementPoll, RetirementQueueError, RetirementTicket,
};
#[cfg(feature = "gpu-wgpu")]
pub mod gpu_wgpu;
pub mod graph_executor;
#[cfg(feature = "raw-develop")]
pub mod raw_develop;
pub mod raw_geometry;
pub mod scheduler;
