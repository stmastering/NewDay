//! CPU RAW develop paths for embedded-DNG and validated native camera profiles.
//!
//! Both paths stop at unclipped scene-linear working-space RGB and then apply the
//! separate checked post-demosaic geometry stage. Display transforms, tone curves,
//! clipping and export encoding remain downstream responsibilities.

use std::{path::Path, sync::Arc};

use rawcolor::{cat::Cat, cct::TempTint, math::Vec3, rgb::RgbSpace, wb::WhiteBalance};

use crate::{
    demosaic::{self, DemosaicError, DemosaicMethod},
    dng_color_adapter::{self, DngColorAdapterError},
    dng_profile::{self, DngProfileError, DngProfileMetadata},
    engine::{EngineError, LinearRgbImage},
    raw::{RawDecoder, RawError, RawFrame},
    raw_geometry::{self, RawGeometryError, RawGeometryTransform},
    rawler_adapter::RawlerDecoder,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RawWorkingSpace {
    LinearSrgb,
    Rec2020,
    ProPhoto,
}

impl RawWorkingSpace {
    fn rawcolor(self) -> RgbSpace {
        match self {
            Self::LinearSrgb => RgbSpace::SRGB,
            Self::Rec2020 => RgbSpace::REC2020,
            Self::ProPhoto => RgbSpace::PROPHOTO,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum WhiteBalanceSetting {
    /// Use DNG AsShotNeutral when available, otherwise Rawler's validated RGB gains.
    AsShot,
    /// Explicit CCT in Kelvin and tint as Duv.
    TemperatureTint { kelvin: f64, duv: f64 },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RawDevelopSettings {
    pub demosaic: DemosaicMethod,
    pub white_balance: WhiteBalanceSetting,
    pub working_space: RawWorkingSpace,
    pub exposure_stops: f32,
}

impl Default for RawDevelopSettings {
    fn default() -> Self {
        Self {
            demosaic: DemosaicMethod::MalvarHeCutler,
            white_balance: WhiteBalanceSetting::AsShot,
            working_space: RawWorkingSpace::Rec2020,
            exposure_stops: 0.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum RawDevelopError {
    Raw(RawError),
    Demosaic(DemosaicError),
    DngProfile(DngProfileError),
    DngColor(DngColorAdapterError),
    #[cfg(feature = "native-raw-develop")]
    NativeCameraProfile(crate::native_camera_profile::NativeCameraProfileError),
    MissingDngProfile,
    MissingAsShotWhiteBalance,
    WhiteBalanceResolutionFailed,
    InvalidExposure,
    InvalidOutput(EngineError),
    Geometry(RawGeometryError),
}

impl std::fmt::Display for RawDevelopError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for RawDevelopError {}

impl From<RawError> for RawDevelopError {
    fn from(value: RawError) -> Self {
        Self::Raw(value)
    }
}
impl From<DemosaicError> for RawDevelopError {
    fn from(value: DemosaicError) -> Self {
        Self::Demosaic(value)
    }
}
#[cfg(feature = "native-raw-develop")]
impl From<crate::native_camera_profile::NativeCameraProfileError> for RawDevelopError {
    fn from(value: crate::native_camera_profile::NativeCameraProfileError) -> Self {
        Self::NativeCameraProfile(value)
    }
}

impl From<DngProfileError> for RawDevelopError {
    fn from(value: DngProfileError) -> Self {
        Self::DngProfile(value)
    }
}
impl From<DngColorAdapterError> for RawDevelopError {
    fn from(value: DngColorAdapterError) -> Self {
        Self::DngColor(value)
    }
}
impl From<RawGeometryError> for RawDevelopError {
    fn from(value: RawGeometryError) -> Self {
        Self::Geometry(value)
    }
}

impl From<EngineError> for RawDevelopError {
    fn from(value: EngineError) -> Self {
        Self::InvalidOutput(value)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DevelopedRawImage {
    /// Scene-linear pixels in the requested working RGB primaries. Values are not clipped.
    pub image: LinearRgbImage,
    /// Checked mapping from the displayed image back to decoded sensor coordinates.
    pub geometry: RawGeometryTransform,
    pub make: String,
    pub model: String,
    pub working_space: RawWorkingSpace,
    /// Green-normalized gains applied in camera RGB before the camera-to-working matrix.
    pub white_balance_coefficients: [f32; 3],
    /// Column-major camera-to-working matrix, matching rawcolor's GPU upload contract.
    pub camera_to_working: [[f32; 3]; 3],
    pub white_balance_temp_tint: (f64, f64),
}

impl DevelopedRawImage {
    /// Build a row-major validity plane for the developed output image.
    /// Returns None if image dimensions and resolved geometry disagree.
    pub fn output_validity_plane(&self) -> Option<Vec<u8>> {
        if self.image.width() != self.geometry.output_width
            || self.image.height() != self.geometry.output_height
        {
            return None;
        }
        let count = (self.geometry.output_width as usize)
            .checked_mul(self.geometry.output_height as usize)?;
        let mut validity = Vec::with_capacity(count);
        for y in 0..self.geometry.output_height {
            for x in 0..self.geometry.output_width {
                validity.push(u8::from(
                    self.geometry.is_output_pixel_valid(x, y) == Some(true),
                ));
            }
        }
        Some(validity)
    }
}

/// Full-resolution source adapter for developed RAW images.
///
/// The validity plane is computed once when the source is created and sliced with
/// each requested ROI. Pixels under sensor MaskedAreas remain present in the
/// developed RGB buffer, but are explicitly marked invalid in every emitted tile.
pub struct DevelopedRawTileSource {
    image: Arc<DevelopedRawImage>,
    validity: Arc<[u8]>,
}

impl DevelopedRawTileSource {
    pub fn new(
        image: Arc<DevelopedRawImage>,
    ) -> Result<Self, crate::graph_executor::TileExecutionError> {
        let validity = image.output_validity_plane().ok_or_else(|| {
            crate::graph_executor::TileExecutionError::Source(
                "developed RAW image dimensions do not match resolved geometry".into(),
            )
        })?;
        Ok(Self {
            image,
            validity: Arc::from(validity),
        })
    }

    pub fn image_dimensions(&self) -> (u32, u32) {
        (
            self.image.geometry.output_width,
            self.image.geometry.output_height,
        )
    }
}

impl crate::graph_executor::TileSource for DevelopedRawTileSource {
    fn load(
        &self,
        _node: &crate::graph::Node,
        roi: crate::graph::Roi,
        cancellation: &crate::scheduler::CancellationToken,
    ) -> Result<crate::graph_executor::TileRgba32f, crate::graph_executor::TileExecutionError> {
        use crate::graph_executor::{TileExecutionError, TileRgba32f};

        if roi.scale_milli != 1000 {
            return Err(TileExecutionError::Source(
                "developed RAW source currently accepts full-resolution ROIs only".into(),
            ));
        }
        let right = roi
            .x
            .checked_add(roi.width)
            .ok_or(TileExecutionError::SizeOverflow)?;
        let bottom = roi
            .y
            .checked_add(roi.height)
            .ok_or(TileExecutionError::SizeOverflow)?;
        let (width, height) = self.image_dimensions();
        if roi.width == 0 || roi.height == 0 || right > width || bottom > height {
            return Err(TileExecutionError::Source(
                "requested RAW tile ROI is outside the developed image".into(),
            ));
        }
        let count = (roi.width as usize)
            .checked_mul(roi.height as usize)
            .ok_or(TileExecutionError::SizeOverflow)?;
        let mut pixels = Vec::with_capacity(count);
        let mut validity = Vec::with_capacity(count);
        for y in roi.y..bottom {
            if cancellation.is_cancelled() {
                return Err(TileExecutionError::Cancelled);
            }
            for x in roi.x..right {
                let index = (y as usize)
                    .checked_mul(width as usize)
                    .and_then(|row| row.checked_add(x as usize))
                    .ok_or(TileExecutionError::SizeOverflow)?;
                let rgb = *self.image.image.pixels().get(index).ok_or_else(|| {
                    TileExecutionError::Source("developed RAW pixel buffer is incomplete".into())
                })?;
                let valid = *self.validity.get(index).ok_or_else(|| {
                    TileExecutionError::Source("developed RAW validity plane is incomplete".into())
                })?;
                pixels.push([rgb[0], rgb[1], rgb[2], 1.0]);
                validity.push(valid);
            }
        }
        TileRgba32f::new_with_validity(roi, pixels, validity)
    }
}

/// Decode and develop a DNG file using Rawler and the guarded three-plane DNG adapter.
pub fn develop_dng_path(
    path: impl AsRef<Path>,
    settings: RawDevelopSettings,
) -> Result<DevelopedRawImage, RawDevelopError> {
    let frame = RawlerDecoder.decode_sensor(path.as_ref())?;
    develop_dng_frame(&frame, settings)
}

/// Develop a native Canon/Nikon/Sony RAW frame using Rawler's validated
/// camera-database A/D65 matrices. This path is separate from embedded-DNG
/// profile handling and currently supports one-plane three-channel RGB Bayer.
#[cfg(feature = "native-raw-develop")]
pub fn develop_native_raw_frame(
    frame: &RawFrame,
    settings: RawDevelopSettings,
) -> Result<DevelopedRawImage, RawDevelopError> {
    frame.validate()?;
    if !settings.exposure_stops.is_finite() {
        return Err(RawDevelopError::InvalidExposure);
    }
    let profile = crate::native_camera_profile::build_native_camera_profile(&frame.metadata)?;
    let working = settings.working_space.rawcolor();
    let white_balance = match settings.white_balance {
        WhiteBalanceSetting::AsShot => {
            let gains = frame
                .metadata
                .camera_white_balance
                .filter(|_| frame.metadata.white_balance_rgb_applicable)
                .ok_or(RawDevelopError::MissingAsShotWhiteBalance)?;
            WhiteBalance::from_coefficients(
                &profile,
                Vec3::new(
                    f64::from(gains[0]),
                    f64::from(gains[1]),
                    f64::from(gains[2]),
                ),
                &working,
                Cat::Bradford,
            )
        }
        WhiteBalanceSetting::TemperatureTint { kelvin, duv } => WhiteBalance::from_temp_tint(
            &profile,
            TempTint::new(kelvin, duv),
            &working,
            Cat::Bradford,
        ),
    }
    .map_err(|_| RawDevelopError::WhiteBalanceResolutionFailed)?;

    let wb_gains = white_balance.coefficients_f32();
    let matrix = white_balance.matrix_f32();
    let mut image = demosaic::demosaic_with_white_balance(frame, settings.demosaic, wb_gains)?;
    for pixel in image.pixels_mut() {
        let input = *pixel;
        let converted = [
            matrix[0][0] * input[0] + matrix[1][0] * input[1] + matrix[2][0] * input[2],
            matrix[0][1] * input[0] + matrix[1][1] * input[1] + matrix[2][1] * input[2],
            matrix[0][2] * input[0] + matrix[1][2] * input[1] + matrix[2][2] * input[2],
        ];
        if converted.iter().any(|value| !value.is_finite()) {
            return Err(RawDevelopError::InvalidExposure);
        }
        *pixel = converted;
    }
    image.apply_exposure(settings.exposure_stops)?;
    let (image, geometry) = raw_geometry::apply_raw_geometry(image, &frame.metadata)?;

    Ok(DevelopedRawImage {
        image,
        geometry,
        make: frame.metadata.make.clone(),
        model: frame.metadata.model.clone(),
        working_space: settings.working_space,
        white_balance_coefficients: wb_gains,
        camera_to_working: matrix,
        white_balance_temp_tint: (white_balance.temp_tint.cct, white_balance.temp_tint.duv),
    })
}

/// Decode and develop a native RAW path through Rawler's sensor and camera-profile
/// adapters. No embedded DNG profile tags are synthesized or substituted.
#[cfg(feature = "native-raw-develop")]
pub fn develop_native_raw_path(
    path: impl AsRef<Path>,
    settings: RawDevelopSettings,
) -> Result<DevelopedRawImage, RawDevelopError> {
    let frame = RawlerDecoder.decode_sensor(path.as_ref())?;
    develop_native_raw_frame(&frame, settings)
}

/// Develop an embedded-DNG frame through normalization, Bayer demosaic,
/// camera white balance, DNG camera characterization, working-space conversion
/// and scene exposure. White balance is applied to normalized camera-native CFA
/// samples before demosaic; checked geometry is applied after demosaic.
pub fn develop_dng_frame(
    frame: &RawFrame,
    settings: RawDevelopSettings,
) -> Result<DevelopedRawImage, RawDevelopError> {
    frame.validate()?;
    if !settings.exposure_stops.is_finite() {
        return Err(RawDevelopError::InvalidExposure);
    }
    let has_cfa = frame.metadata.cfa.is_some();
    let color_planes = dng_profile::dng_color_plane_count(&frame.metadata.dng_tags, has_cfa)?
        .ok_or(RawDevelopError::MissingDngProfile)?;
    let metadata = DngProfileMetadata::from_tags(&frame.metadata.dng_tags)?;
    let profile = dng_color_adapter::build_rawcolor_profile(&metadata, color_planes)?;
    let working = settings.working_space.rawcolor();

    let white_balance = match settings.white_balance {
        WhiteBalanceSetting::AsShot => {
            if let Some(neutral) = metadata.as_shot_neutral.as_deref() {
                if neutral.len() != 3 || neutral.iter().any(|v| !v.is_finite() || *v <= 0.0) {
                    return Err(RawDevelopError::MissingAsShotWhiteBalance);
                }
                WhiteBalance::as_shot(
                    &profile,
                    Vec3::new(neutral[0], neutral[1], neutral[2]),
                    &working,
                    Cat::Bradford,
                )
            } else if let Some(gains) = frame
                .metadata
                .camera_white_balance
                .filter(|_| frame.metadata.white_balance_rgb_applicable)
            {
                WhiteBalance::from_coefficients(
                    &profile,
                    Vec3::new(
                        f64::from(gains[0]),
                        f64::from(gains[1]),
                        f64::from(gains[2]),
                    ),
                    &working,
                    Cat::Bradford,
                )
            } else {
                return Err(RawDevelopError::MissingAsShotWhiteBalance);
            }
        }
        WhiteBalanceSetting::TemperatureTint { kelvin, duv } => WhiteBalance::from_temp_tint(
            &profile,
            TempTint::new(kelvin, duv),
            &working,
            Cat::Bradford,
        ),
    }
    .map_err(|_| RawDevelopError::WhiteBalanceResolutionFailed)?;

    let gains = white_balance.coefficients_f32();
    let matrix = white_balance.matrix_f32();
    let mut image = demosaic::demosaic_with_white_balance(frame, settings.demosaic, gains)?;
    for pixel in image.pixels_mut() {
        // rawcolor returns a column-major matrix: each inner array is one input column.
        let input = *pixel;
        let converted = [
            matrix[0][0] * input[0] + matrix[1][0] * input[1] + matrix[2][0] * input[2],
            matrix[0][1] * input[0] + matrix[1][1] * input[1] + matrix[2][1] * input[2],
            matrix[0][2] * input[0] + matrix[1][2] * input[1] + matrix[2][2] * input[2],
        ];
        if converted.iter().any(|value| !value.is_finite()) {
            return Err(RawDevelopError::InvalidExposure);
        }
        *pixel = converted;
    }
    image.apply_exposure(settings.exposure_stops)?;
    let (image, geometry) = raw_geometry::apply_raw_geometry(image, &frame.metadata)?;

    Ok(DevelopedRawImage {
        image,
        geometry,
        make: frame.metadata.make.clone(),
        model: frame.metadata.model.clone(),
        working_space: settings.working_space,
        white_balance_coefficients: gains,
        camera_to_working: matrix,
        white_balance_temp_tint: (white_balance.temp_tint.cct, white_balance.temp_tint.duv),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::raw::{
        CfaColor, CfaPattern, LevelMap, Orientation, RawDngTag, RawDngTagValue, RawMetadata,
    };

    fn test_frame() -> RawFrame {
        let rational = |numerator, denominator| crate::raw::RawRational {
            numerator,
            denominator,
        };
        RawFrame {
            metadata: RawMetadata {
                make: "Test".into(),
                model: "DNG Bayer".into(),
                width: 8,
                height: 8,
                bits_per_sample: 12,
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
                    values: vec![4095.0],
                },
                camera_white_balance: None,
                white_balance_rgb_applicable: false,
                xyz_to_camera: [[0.0; 3]; 4],
                color_matrices: vec![],
                dng_tags: vec![
                    RawDngTag {
                        tag: 50706,
                        value: RawDngTagValue::Byte(vec![1, 4, 0, 0]),
                    },
                    RawDngTag {
                        tag: 50710,
                        value: RawDngTagValue::Byte(vec![0, 1, 2]),
                    },
                    RawDngTag {
                        tag: 50721,
                        value: RawDngTagValue::Rational(vec![
                            rational(1, 1),
                            rational(0, 1),
                            rational(0, 1),
                            rational(0, 1),
                            rational(1, 1),
                            rational(0, 1),
                            rational(0, 1),
                            rational(0, 1),
                            rational(1, 1),
                        ]),
                    },
                    RawDngTag {
                        tag: 50728,
                        value: RawDngTagValue::Rational(vec![
                            rational(1, 1),
                            rational(1, 1),
                            rational(1, 1),
                        ]),
                    },
                    RawDngTag {
                        tag: 50778,
                        value: RawDngTagValue::Short(vec![17]),
                    },
                ],
                active_area: None,
                recommended_crop: None,
                masked_areas: vec![],
                orientation: Orientation::Normal,
            },
            samples: (0..64).map(|i| 512 + (i % 16) as u16 * 128).collect(),
        }
    }

    #[test]
    fn developed_raw_tile_source_preserves_mask_validity_for_requested_roi() {
        use crate::{
            graph::{Node, NodeId, Roi},
            scheduler::CancellationToken,
        };
        use std::sync::Arc;

        let geometry = RawGeometryTransform {
            sensor_region: crate::raw::RawRect {
                x: 0,
                y: 0,
                width: 3,
                height: 2,
            },
            crop_source: crate::raw_geometry::RawGeometryCropSource::ActiveArea,
            orientation: Orientation::Normal,
            output_width: 3,
            output_height: 2,
            masked_regions: vec![crate::raw::RawRect {
                x: 1,
                y: 0,
                width: 1,
                height: 1,
            }],
        };
        let developed = Arc::new(DevelopedRawImage {
            image: LinearRgbImage::new(3, 2, vec![[0.1, 0.2, 0.3]; 6]).unwrap(),
            geometry,
            make: "Test".into(),
            model: "Test camera".into(),
            working_space: RawWorkingSpace::LinearSrgb,
            white_balance_coefficients: [1.0; 3],
            camera_to_working: [[1.0; 3]; 3],
            white_balance_temp_tint: (6500.0, 0.0),
        });
        let source = DevelopedRawTileSource::new(developed).unwrap();
        let roi = Roi {
            x: 1,
            y: 0,
            width: 2,
            height: 2,
            scale_milli: 1000,
        };
        let node = Node {
            id: NodeId(1),
            inputs: vec![],
            operation: "source".into(),
            parameter_fingerprint: [0; 32],
            algorithm_version: 1,
            enabled: true,
            input_halo: crate::graph::RoiHalo::default(),
        };
        let tile = crate::graph_executor::TileSource::load(
            &source,
            &node,
            roi,
            &CancellationToken::default(),
        )
        .unwrap();
        assert_eq!(tile.validity(), &[0, 1, 1, 1]);
        assert_eq!(tile.pixels()[0], [0.1, 0.2, 0.3, 1.0]);
    }

    #[test]
    fn developed_raw_tile_source_executes_through_graph_and_preserves_cached_validity() {
        use crate::{
            engine::cache::TileCache,
            graph::{Node, NodeId, ProcessingGraph, Quality, Roi, RoiHalo},
            graph_executor::{GraphTileExecutor, GraphTileRequest},
            scheduler::{CpuScheduler, TaskPriority},
        };
        use std::{collections::BTreeMap, sync::Mutex};

        let geometry = RawGeometryTransform {
            sensor_region: crate::raw::RawRect {
                x: 0,
                y: 0,
                width: 3,
                height: 2,
            },
            crop_source: crate::raw_geometry::RawGeometryCropSource::ActiveArea,
            orientation: Orientation::Normal,
            output_width: 3,
            output_height: 2,
            masked_regions: vec![crate::raw::RawRect {
                x: 1,
                y: 0,
                width: 1,
                height: 1,
            }],
        };
        let developed = Arc::new(DevelopedRawImage {
            image: LinearRgbImage::new(3, 2, vec![[0.1, 0.2, 0.3]; 6]).unwrap(),
            geometry,
            make: "Test".into(),
            model: "Test camera".into(),
            working_space: RawWorkingSpace::LinearSrgb,
            white_balance_coefficients: [1.0; 3],
            camera_to_working: [[1.0; 3]; 3],
            white_balance_temp_tint: (6500.0, 0.0),
        });
        let source = Arc::new(DevelopedRawTileSource::new(developed).unwrap());
        let mut graph = ProcessingGraph::default();
        graph
            .insert(Node {
                id: NodeId(1),
                inputs: vec![],
                operation: "source".into(),
                parameter_fingerprint: [1; 32],
                algorithm_version: 1,
                enabled: true,
                input_halo: RoiHalo::default(),
            })
            .unwrap();
        let graph = Arc::new(graph);
        let executor = GraphTileExecutor::new(
            Arc::new(CpuScheduler::new(1).unwrap()),
            Arc::new(Mutex::new(TileCache::new(1_000_000))),
            source,
            BTreeMap::new(),
        );
        let request = GraphTileRequest {
            output: NodeId(1),
            image_width: 3,
            image_height: 2,
            roi: Roi {
                x: 1,
                y: 0,
                width: 2,
                height: 2,
                scale_milli: 1000,
            },
            tile_width: 2,
            tile_height: 2,
            quality: Quality::Preview,
            priority: TaskPriority::Interactive,
            source_fingerprint: [31; 32],
            color_context_fingerprint: [32; 32],
            upstream_fingerprints: BTreeMap::from([(NodeId(1), [33; 32])]),
        };

        let first = executor
            .execute(Arc::clone(&graph), request.clone())
            .unwrap();
        assert_eq!(first.tiles.len(), 1);
        assert_eq!(first.tiles[0].validity(), &[0, 1, 1, 1]);
        assert_eq!(first.tiles[0].pixels()[0], [0.1, 0.2, 0.3, 1.0]);

        let second = executor.execute(graph, request).unwrap();
        assert_eq!(second.tiles, first.tiles);
        assert_eq!(second.cache_hits, 1);
        assert_eq!(second.computed_tiles, 0);
    }

    #[test]
    fn developed_raw_image_exposes_output_validity_plane() {
        let geometry = RawGeometryTransform {
            sensor_region: crate::raw::RawRect {
                x: 0,
                y: 0,
                width: 3,
                height: 2,
            },
            crop_source: crate::raw_geometry::RawGeometryCropSource::ActiveArea,
            orientation: Orientation::Normal,
            output_width: 3,
            output_height: 2,
            masked_regions: vec![crate::raw::RawRect {
                x: 1,
                y: 0,
                width: 1,
                height: 1,
            }],
        };
        let developed = DevelopedRawImage {
            image: LinearRgbImage::new(3, 2, vec![[0.0; 3]; 6]).unwrap(),
            geometry,
            make: "Test".into(),
            model: "Test camera".into(),
            working_space: RawWorkingSpace::LinearSrgb,
            white_balance_coefficients: [1.0; 3],
            camera_to_working: [[1.0; 3]; 3],
            white_balance_temp_tint: (6500.0, 0.0),
        };
        assert_eq!(
            developed.output_validity_plane().unwrap(),
            vec![1, 0, 1, 1, 1, 1]
        );
    }

    #[cfg(feature = "native-raw-develop")]
    #[test]
    fn native_raw_develop_uses_validated_camera_profile_and_unclipped_scene_values() {
        let mut frame = test_frame();
        frame.metadata.model = "EOS R".into();
        frame.metadata.dng_tags.clear();
        frame.metadata.camera_white_balance = Some([2.0, 1.0, 1.5, f32::NAN]);
        frame.metadata.white_balance_rgb_applicable = true;
        frame.metadata.color_matrices = vec![
            crate::raw::RawColorMatrix {
                illuminant: 17,
                provenance: crate::raw::RawMatrixProvenance::DecoderCameraDatabase,
                values: vec![
                    0.9605, -0.3678, -0.015, -0.4268, 1.2125, 0.2412, -0.0364, 0.1578, 0.6818,
                ],
            },
            crate::raw::RawColorMatrix {
                illuminant: 21,
                provenance: crate::raw::RawMatrixProvenance::DecoderCameraDatabase,
                values: vec![
                    0.8293, -0.1789, -0.1094, -0.5025, 1.2925, 0.2327, -0.1199, 0.2769, 0.6108,
                ],
            },
        ];
        let result = develop_native_raw_frame(&frame, RawDevelopSettings::default()).unwrap();
        assert_eq!(result.make, "Test");
        assert_eq!(result.model, "EOS R");
        assert!(result
            .image
            .pixels()
            .iter()
            .flatten()
            .all(|v| v.is_finite()));
        assert!(result
            .camera_to_working
            .iter()
            .flatten()
            .all(|v| v.is_finite()));
        assert!(result
            .white_balance_coefficients
            .iter()
            .all(|v| v.is_finite()));
    }

    #[cfg(feature = "native-raw-develop")]
    #[test]
    fn native_raw_manual_temperature_tint_does_not_require_as_shot_gains() {
        let mut frame = test_frame();
        frame.metadata.dng_tags.clear();
        frame.metadata.camera_white_balance = None;
        frame.metadata.white_balance_rgb_applicable = false;
        frame.metadata.color_matrices = vec![
            crate::raw::RawColorMatrix {
                illuminant: 17,
                provenance: crate::raw::RawMatrixProvenance::DecoderCameraDatabase,
                values: vec![
                    0.9605, -0.3678, -0.015, -0.4268, 1.2125, 0.2412, -0.0364, 0.1578, 0.6818,
                ],
            },
            crate::raw::RawColorMatrix {
                illuminant: 21,
                provenance: crate::raw::RawMatrixProvenance::DecoderCameraDatabase,
                values: vec![
                    0.8293, -0.1789, -0.1094, -0.5025, 1.2925, 0.2327, -0.1199, 0.2769, 0.6108,
                ],
            },
        ];
        let settings = RawDevelopSettings {
            white_balance: WhiteBalanceSetting::TemperatureTint {
                kelvin: 5200.0,
                duv: 0.001,
            },
            ..RawDevelopSettings::default()
        };
        let result = develop_native_raw_frame(&frame, settings).unwrap();
        assert!(result
            .white_balance_coefficients
            .iter()
            .all(|gain| gain.is_finite()));
        assert!(result
            .image
            .pixels()
            .iter()
            .flatten()
            .all(|value| value.is_finite()));
    }

    #[cfg(feature = "native-raw-develop")]
    #[test]
    fn native_raw_as_shot_requires_valid_camera_gains() {
        let mut frame = test_frame();
        frame.metadata.dng_tags.clear();
        frame.metadata.camera_white_balance = None;
        frame.metadata.white_balance_rgb_applicable = false;
        frame.metadata.color_matrices = vec![
            crate::raw::RawColorMatrix {
                illuminant: 17,
                provenance: crate::raw::RawMatrixProvenance::DecoderCameraDatabase,
                values: vec![
                    0.9605, -0.3678, -0.015, -0.4268, 1.2125, 0.2412, -0.0364, 0.1578, 0.6818,
                ],
            },
            crate::raw::RawColorMatrix {
                illuminant: 21,
                provenance: crate::raw::RawMatrixProvenance::DecoderCameraDatabase,
                values: vec![
                    0.8293, -0.1789, -0.1094, -0.5025, 1.2925, 0.2327, -0.1199, 0.2769, 0.6108,
                ],
            },
        ];
        assert_eq!(
            develop_native_raw_frame(&frame, RawDevelopSettings::default()),
            Err(RawDevelopError::MissingAsShotWhiteBalance)
        );
    }

    #[cfg(feature = "native-raw-develop")]
    #[test]
    fn native_raw_develop_rejects_embedded_dng_matrix_provenance() {
        let mut frame = test_frame();
        frame.metadata.dng_tags.clear();
        frame.metadata.camera_white_balance = Some([2.0, 1.0, 1.5, f32::NAN]);
        frame.metadata.white_balance_rgb_applicable = true;
        frame.metadata.color_matrices = vec![
            crate::raw::RawColorMatrix {
                illuminant: 17,
                provenance: crate::raw::RawMatrixProvenance::EmbeddedDng,
                values: vec![1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
            },
            crate::raw::RawColorMatrix {
                illuminant: 21,
                provenance: crate::raw::RawMatrixProvenance::EmbeddedDng,
                values: vec![1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
            },
        ];
        assert_eq!(
            develop_native_raw_frame(&frame, RawDevelopSettings::default()),
            Err(RawDevelopError::NativeCameraProfile(
                crate::native_camera_profile::NativeCameraProfileError::UnsupportedMatrixProvenance
            ))
        );
    }

    #[test]
    fn as_shot_white_balance_uses_rgb_coefficients_when_e_slot_is_nan() {
        let mut frame = test_frame();
        // Exercise the decoder-WB fallback: a valid DNG AsShotNeutral takes priority.
        frame.metadata.dng_tags.retain(|tag| tag.tag != 50_728);
        frame.metadata.camera_white_balance = Some([2.0, 1.0, 1.5, f32::NAN]);
        frame.metadata.white_balance_rgb_applicable = true;
        let result = develop_dng_frame(&frame, RawDevelopSettings::default()).unwrap();
        assert_eq!(result.white_balance_coefficients, [2.0, 1.0, 1.5]);
        assert!(result
            .image
            .pixels()
            .iter()
            .flatten()
            .all(|value| value.is_finite()));
    }

    #[test]
    fn as_shot_white_balance_fails_closed_when_rgb_coefficients_are_not_valid() {
        let mut frame = test_frame();
        frame.metadata.camera_white_balance = Some([2.0, f32::NAN, 1.5, f32::NAN]);
        frame.metadata.white_balance_rgb_applicable = true;
        assert_eq!(
            develop_dng_frame(&frame, RawDevelopSettings::default()),
            Err(RawDevelopError::Raw(RawError::InvalidWhiteBalance))
        );
    }

    #[test]
    fn dng_as_shot_wb_uses_raw_rgb_coefficients_when_e_slot_is_nan() {
        let mut frame = test_frame();
        // Exercise the decoder-WB fallback: a valid DNG AsShotNeutral takes priority.
        frame.metadata.dng_tags.retain(|tag| tag.tag != 50_728);
        frame.metadata.camera_white_balance = Some([2.0, 1.0, 1.5, f32::NAN]);
        frame.metadata.white_balance_rgb_applicable = true;
        let result = develop_dng_frame(&frame, RawDevelopSettings::default()).unwrap();
        assert_eq!(result.white_balance_coefficients, [2.0, 1.0, 1.5]);
        assert!(result
            .image
            .pixels()
            .iter()
            .flatten()
            .all(|value| value.is_finite()));
    }

    #[test]
    fn dng_as_shot_wb_rejects_bad_rgb_coefficients() {
        let mut frame = test_frame();
        frame.metadata.camera_white_balance = Some([2.0, f32::NAN, 1.5, f32::NAN]);
        frame.metadata.white_balance_rgb_applicable = true;
        assert_eq!(
            develop_dng_frame(&frame, RawDevelopSettings::default()),
            Err(RawDevelopError::Raw(RawError::InvalidWhiteBalance))
        );
    }

    #[test]
    fn dng_develop_connects_existing_stages_without_display_clipping() {
        let result = develop_dng_frame(&test_frame(), RawDevelopSettings::default()).unwrap();
        assert_eq!((result.image.width(), result.image.height()), (8, 8));
        assert_eq!(result.make, "Test");
        assert_eq!(result.model, "DNG Bayer");
        assert_eq!(result.working_space, RawWorkingSpace::Rec2020);
        assert!(result
            .image
            .pixels()
            .iter()
            .flatten()
            .all(|v| v.is_finite()));
        assert!(result.image.pixels().iter().flatten().any(|v| *v > 0.0));
    }

    #[test]
    fn temperature_tint_override_is_applied_and_exposure_is_scene_linear() {
        let settings = RawDevelopSettings {
            white_balance: WhiteBalanceSetting::TemperatureTint {
                kelvin: 5200.0,
                duv: 0.0,
            },
            exposure_stops: 1.0,
            ..RawDevelopSettings::default()
        };
        let result = develop_dng_frame(&test_frame(), settings).unwrap();
        assert!((result.white_balance_temp_tint.0 - 5200.0).abs() < 1.0);
        assert!(result.image.pixels().iter().flatten().any(|v| *v > 1.0));
    }

    #[test]
    fn rejects_non_dng_frames_instead_of_guessing_camera_color() {
        let mut frame = test_frame();
        frame.metadata.dng_tags.retain(|tag| tag.tag != 50706);
        assert_eq!(
            develop_dng_frame(&frame, RawDevelopSettings::default()),
            Err(RawDevelopError::MissingDngProfile)
        );
    }

    #[cfg(feature = "rawtherapee-rcd")]
    #[test]
    fn rcd_uses_the_pre_demosaic_white_balance_path() {
        let settings = RawDevelopSettings {
            demosaic: DemosaicMethod::Rcd,
            ..RawDevelopSettings::default()
        };
        let result = develop_dng_frame(&test_frame(), settings).unwrap();
        assert_eq!((result.image.width(), result.image.height()), (8, 8));
        assert!(result
            .image
            .pixels()
            .iter()
            .flatten()
            .all(|v| v.is_finite()));
    }
}
