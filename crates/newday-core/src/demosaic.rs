//! Conservative CPU bilinear demosaicing for standard 2×2 Bayer mosaics.
//!
//! The implementation is a reference-quality baseline, not an edge-aware quality
//! demosaicer. It preserves normalized sensor values without display transforms/clamps.

use crate::engine::{EngineError, LinearRgbImage};
use crate::raw::{CfaColor, RawError, RawFrame};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DemosaicError {
    MissingCfa,
    UnsupportedCfa,
    InvalidFrame(RawError),
    MissingNeighbor {
        x: u32,
        y: u32,
        channel: usize,
    },
    Image(EngineError),
    #[cfg(feature = "rawtherapee-rcd")]
    Rcd(newday_rcd::RcdError),
}

impl std::fmt::Display for DemosaicError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for DemosaicError {}

fn is_bayer(frame: &RawFrame) -> bool {
    let Some(cfa) = &frame.metadata.cfa else {
        return false;
    };
    if cfa.width != 2 || cfa.height != 2 || cfa.cells.len() != 4 {
        return false;
    }
    let mut red = 0;
    let mut green = 0;
    let mut blue = 0;
    for color in &cfa.cells {
        match color {
            CfaColor::Red => red += 1,
            CfaColor::Green => green += 1,
            CfaColor::Blue => blue += 1,
            CfaColor::Extra | CfaColor::Monochrome => return false,
        }
    }
    let diagonal_rb = matches!(
        (cfa.cells[0], cfa.cells[3]),
        (CfaColor::Red, CfaColor::Blue) | (CfaColor::Blue, CfaColor::Red)
    ) && cfa.cells[1] == CfaColor::Green
        && cfa.cells[2] == CfaColor::Green;
    let off_diagonal_rb = cfa.cells[0] == CfaColor::Green
        && cfa.cells[3] == CfaColor::Green
        && matches!(
            (cfa.cells[1], cfa.cells[2]),
            (CfaColor::Red, CfaColor::Blue) | (CfaColor::Blue, CfaColor::Red)
        );
    red == 1 && green == 2 && blue == 1 && (diagonal_rb || off_diagonal_rb)
}

fn channel(color: CfaColor) -> usize {
    match color {
        CfaColor::Red => 0,
        CfaColor::Green => 1,
        CfaColor::Blue => 2,
        _ => 0,
    }
}

struct MosaicView<'a> {
    samples: &'a [f32],
    width: u32,
    height: u32,
    cfa: &'a crate::raw::CfaPattern,
}

impl MosaicView<'_> {
    fn filter_mhc(&self, x: u32, y: u32, kernel: &[i32; 25]) -> f32 {
        debug_assert!(x >= 2 && y >= 2 && x + 2 < self.width && y + 2 < self.height);
        let mut sum = 0.0_f64;
        for ky in 0..5 {
            for kx in 0..5 {
                let weight = kernel[ky * 5 + kx];
                if weight == 0 {
                    continue;
                }
                let sx = (x as usize) + kx - 2;
                let sy = (y as usize) + ky - 2;
                sum += f64::from(self.samples[sy * self.width as usize + sx]) * f64::from(weight);
            }
        }
        (sum / 16.0) as f32
    }

    fn nearest_color(&self, x: u32, y: u32, target: CfaColor) -> Result<f32, DemosaicError> {
        let mut nearest: Option<(u64, f32)> = None;
        for sy in 0..self.height {
            for sx in 0..self.width {
                if self.cfa.color_at(sx, sy) != Some(target) {
                    continue;
                }
                let dx = i64::from(sx) - i64::from(x);
                let dy = i64::from(sy) - i64::from(y);
                let distance = (dx * dx + dy * dy) as u64;
                let value = self.samples[sy as usize * self.width as usize + sx as usize];
                if nearest.is_none_or(|(best, _)| distance < best) {
                    nearest = Some((distance, value));
                }
            }
        }
        nearest
            .map(|(_, value)| value)
            .ok_or(DemosaicError::MissingNeighbor {
                x,
                y,
                channel: channel(target),
            })
    }

    fn average_neighbors(
        &self,
        x: u32,
        y: u32,
        target: CfaColor,
        offsets: &[(i32, i32)],
    ) -> Result<f32, DemosaicError> {
        let mut sum = 0.0_f64;
        let mut count = 0_u32;
        let mut nearest: Option<(u64, f32)> = None;
        for &(dx, dy) in offsets {
            let nx = i64::from(x) + i64::from(dx);
            let ny = i64::from(y) + i64::from(dy);
            if nx < 0 || ny < 0 || nx >= i64::from(self.width) || ny >= i64::from(self.height) {
                continue;
            }
            let nx = nx as u32;
            let ny = ny as u32;
            if self.cfa.color_at(nx, ny) != Some(target) {
                continue;
            }
            let value = self.samples[ny as usize * self.width as usize + nx as usize];
            sum += f64::from(value);
            count += 1;
        }

        // Tiny images may have no neighbor in a direction required by bilinear
        // interpolation. Select the nearest available site of the requested CFA
        // color across the full sensor rather than rejecting a valid 1–4 px image.
        if count == 0 {
            for sy in 0..self.height {
                for sx in 0..self.width {
                    if self.cfa.color_at(sx, sy) != Some(target) {
                        continue;
                    }
                    let dx = i64::from(sx) - i64::from(x);
                    let dy = i64::from(sy) - i64::from(y);
                    let distance = (dx * dx + dy * dy) as u64;
                    let value = self.samples[sy as usize * self.width as usize + sx as usize];
                    if nearest.is_none_or(|(best, _)| distance < best) {
                        nearest = Some((distance, value));
                    }
                }
            }
            return nearest
                .map(|(_, value)| value)
                .ok_or(DemosaicError::MissingNeighbor {
                    x,
                    y,
                    channel: channel(target),
                });
        }
        if count == 0 {
            return Err(DemosaicError::MissingNeighbor {
                x,
                y,
                channel: channel(target),
            });
        }
        Ok((sum / f64::from(count)) as f32)
    }
}

const AXIAL: [(i32, i32); 4] = [(0, -1), (-1, 0), (1, 0), (0, 1)];
const DIAGONAL: [(i32, i32); 4] = [(-1, -1), (1, -1), (-1, 1), (1, 1)];
const HORIZONTAL: [(i32, i32); 2] = [(-1, 0), (1, 0)];
const VERTICAL: [(i32, i32); 2] = [(0, -1), (0, 1)];

/// Malvar-He-Cutler 5x5 kernels. Coefficients are doubled integer weights;
/// every kernel sums to 16, so the filtered value is divided by 16.
const MHC_GREEN: [i32; 25] = [
    0, 0, -2, 0, 0, 0, 0, 4, 0, 0, -2, 4, 8, 4, -2, 0, 0, 4, 0, 0, 0, 0, -2, 0, 0,
];
const MHC_HORIZONTAL: [i32; 25] = [
    0, 0, 1, 0, 0, 0, -2, 0, -2, 0, -2, 8, 10, 8, -2, 0, -2, 0, -2, 0, 0, 0, 1, 0, 0,
];
const MHC_DIAGONAL: [i32; 25] = [
    0, 0, -3, 0, 0, 0, 4, 0, 4, 0, -3, 0, 12, 0, -3, 0, 4, 0, 4, 0, 0, 0, -3, 0, 0,
];

fn transpose_kernel(kernel: &[i32; 25]) -> [i32; 25] {
    let mut transposed = [0; 25];
    for y in 0..5 {
        for x in 0..5 {
            transposed[y * 5 + x] = kernel[x * 5 + y];
        }
    }
    transposed
}

fn bilinear_pixel(view: &MosaicView<'_>, x: u32, y: u32) -> Result<[f32; 3], DemosaicError> {
    let site = view
        .cfa
        .color_at(x, y)
        .ok_or(DemosaicError::UnsupportedCfa)?;
    let own = view.samples[y as usize * view.width as usize + x as usize];
    let interpolate = |target, offsets| {
        view.average_neighbors(x, y, target, offsets)
            .or_else(|_| view.nearest_color(x, y, target))
    };
    let mut rgb = [0.0; 3];
    match site {
        CfaColor::Red => {
            rgb[0] = own;
            rgb[1] = interpolate(CfaColor::Green, &AXIAL)?;
            rgb[2] = interpolate(CfaColor::Blue, &DIAGONAL)?;
        }
        CfaColor::Blue => {
            rgb[2] = own;
            rgb[1] = interpolate(CfaColor::Green, &AXIAL)?;
            rgb[0] = interpolate(CfaColor::Red, &DIAGONAL)?;
        }
        CfaColor::Green => {
            rgb[1] = own;
            let left = view.cfa.color_at(x.saturating_sub(1), y);
            let right = view.cfa.color_at(x.saturating_add(1), y);
            let red_offsets = if left == Some(CfaColor::Red) || right == Some(CfaColor::Red) {
                &HORIZONTAL
            } else {
                &VERTICAL
            };
            let blue_offsets = if left == Some(CfaColor::Blue) || right == Some(CfaColor::Blue) {
                &HORIZONTAL
            } else {
                &VERTICAL
            };
            rgb[0] = interpolate(CfaColor::Red, red_offsets)?;
            rgb[2] = interpolate(CfaColor::Blue, blue_offsets)?;
        }
        CfaColor::Extra | CfaColor::Monochrome => return Err(DemosaicError::UnsupportedCfa),
    }
    Ok(rgb)
}

/// Selectable CPU Bayer demosaic methods.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DemosaicMethod {
    /// Fast reference interpolation for previews and edge fallback.
    Bilinear,
    /// Malvar-He-Cutler 5x5 linear reconstruction for detail-oriented previews.
    MalvarHeCutler,
    #[cfg(feature = "rawtherapee-rcd")]
    Rcd,
}

/// Common entry point for callers that store the demosaic method in a develop
/// profile or processing-graph node.
pub fn demosaic(frame: &RawFrame, method: DemosaicMethod) -> Result<LinearRgbImage, DemosaicError> {
    match method {
        DemosaicMethod::Bilinear => demosaic_bilinear(frame),
        DemosaicMethod::MalvarHeCutler => demosaic_malvar_he_cutler(frame),
        #[cfg(feature = "rawtherapee-rcd")]
        DemosaicMethod::Rcd => demosaic_rcd(frame),
    }
}

/// Demosaic a normalized Bayer sensor frame using Ratio-Corrected Demosaicing.
#[cfg(feature = "rawtherapee-rcd")]
fn demosaic_rcd_normalized(
    frame: &RawFrame,
    normalized: &[f32],
) -> Result<LinearRgbImage, DemosaicError> {
    let cfa = frame
        .metadata
        .cfa
        .as_ref()
        .ok_or(DemosaicError::MissingCfa)?;
    if !is_bayer(frame) || frame.metadata.components_per_pixel != 1 {
        return Err(DemosaicError::UnsupportedCfa);
    }
    if cfa.cells
        != [
            CfaColor::Red,
            CfaColor::Green,
            CfaColor::Green,
            CfaColor::Blue,
        ]
    {
        return demosaic_bilinear_normalized(frame, normalized);
    }
    let mut image = demosaic_bilinear_normalized(frame, normalized)?;
    let pattern = [0, 1, 1, 2];
    newday_rcd::demosaic_in_place(
        normalized,
        image.pixels_mut(),
        frame.metadata.width,
        frame.metadata.height,
        &pattern,
    )
    .map_err(DemosaicError::Rcd)?;
    Ok(image)
}

fn demosaic_bilinear_normalized(
    frame: &RawFrame,
    normalized: &[f32],
) -> Result<LinearRgbImage, DemosaicError> {
    let cfa = frame
        .metadata
        .cfa
        .as_ref()
        .ok_or(DemosaicError::MissingCfa)?;
    if !is_bayer(frame) || frame.metadata.components_per_pixel != 1 {
        return Err(DemosaicError::UnsupportedCfa);
    }
    let width = frame.metadata.width;
    let height = frame.metadata.height;
    if normalized.len() != (width as usize).saturating_mul(height as usize) {
        return Err(DemosaicError::InvalidFrame(RawError::InvalidBufferLength {
            expected: (width as usize).saturating_mul(height as usize),
            actual: normalized.len(),
        }));
    }
    let view = MosaicView {
        samples: normalized,
        width,
        height,
        cfa,
    };
    let mut pixels = Vec::with_capacity(normalized.len());
    for y in 0..height {
        for x in 0..width {
            pixels.push(bilinear_pixel(&view, x, y)?);
        }
    }
    LinearRgbImage::new(width, height, pixels).map_err(DemosaicError::Image)
}

fn demosaic_mhc_normalized(
    frame: &RawFrame,
    normalized: &[f32],
) -> Result<LinearRgbImage, DemosaicError> {
    let cfa = frame
        .metadata
        .cfa
        .as_ref()
        .ok_or(DemosaicError::MissingCfa)?;
    if !is_bayer(frame) || frame.metadata.components_per_pixel != 1 {
        return Err(DemosaicError::UnsupportedCfa);
    }
    let width = frame.metadata.width;
    let height = frame.metadata.height;
    if normalized.len() != (width as usize).saturating_mul(height as usize) {
        return Err(DemosaicError::InvalidFrame(RawError::InvalidBufferLength {
            expected: (width as usize).saturating_mul(height as usize),
            actual: normalized.len(),
        }));
    }
    let view = MosaicView {
        samples: normalized,
        width,
        height,
        cfa,
    };
    let vertical_kernel = transpose_kernel(&MHC_HORIZONTAL);
    let mut pixels = Vec::with_capacity(normalized.len());

    if width < 5 || height < 5 {
        for y in 0..height {
            for x in 0..width {
                pixels.push(bilinear_pixel(&view, x, y)?);
            }
        }
        return LinearRgbImage::new(width, height, pixels).map_err(DemosaicError::Image);
    }

    for y in 0..height {
        for x in 0..width {
            if x < 2 || y < 2 || x.saturating_add(2) >= width || y.saturating_add(2) >= height {
                pixels.push(bilinear_pixel(&view, x, y)?);
                continue;
            }
            let own = normalized[y as usize * width as usize + x as usize];
            let pixel = match cfa.color_at(x, y).ok_or(DemosaicError::UnsupportedCfa)? {
                CfaColor::Red => [
                    own,
                    view.filter_mhc(x, y, &MHC_GREEN),
                    view.filter_mhc(x, y, &MHC_DIAGONAL),
                ],
                CfaColor::Blue => [
                    view.filter_mhc(x, y, &MHC_DIAGONAL),
                    view.filter_mhc(x, y, &MHC_GREEN),
                    own,
                ],
                CfaColor::Green => {
                    let horizontal_color = cfa
                        .color_at(x - 1, y)
                        .ok_or(DemosaicError::UnsupportedCfa)?;
                    if horizontal_color == CfaColor::Red {
                        [
                            view.filter_mhc(x, y, &MHC_HORIZONTAL),
                            own,
                            view.filter_mhc(x, y, &vertical_kernel),
                        ]
                    } else if horizontal_color == CfaColor::Blue {
                        [
                            view.filter_mhc(x, y, &vertical_kernel),
                            own,
                            view.filter_mhc(x, y, &MHC_HORIZONTAL),
                        ]
                    } else {
                        return Err(DemosaicError::UnsupportedCfa);
                    }
                }
                CfaColor::Extra | CfaColor::Monochrome => {
                    return Err(DemosaicError::UnsupportedCfa)
                }
            };
            pixels.push(pixel);
        }
    }
    LinearRgbImage::new(width, height, pixels).map_err(DemosaicError::Image)
}

/// Apply camera-native RGB gains to the normalized CFA mosaic before demosaicing.
/// This ordering is required for MHC and nonlinear RCD; it also avoids relying on
/// post-demosaic channel scaling to emulate sensor-space white balance.
pub fn demosaic_with_white_balance(
    frame: &RawFrame,
    method: DemosaicMethod,
    gains: [f32; 3],
) -> Result<LinearRgbImage, DemosaicError> {
    frame.validate().map_err(DemosaicError::InvalidFrame)?;
    if gains.iter().any(|gain| !gain.is_finite() || *gain <= 0.0) {
        return Err(DemosaicError::InvalidFrame(RawError::InvalidWhiteBalance));
    }
    let cfa = frame
        .metadata
        .cfa
        .as_ref()
        .ok_or(DemosaicError::MissingCfa)?;
    if !is_bayer(frame) || frame.metadata.components_per_pixel != 1 {
        return Err(DemosaicError::UnsupportedCfa);
    }
    let width = frame.metadata.width;
    let mut normalized = frame
        .normalized_samples()
        .map_err(DemosaicError::InvalidFrame)?;
    for (index, sample) in normalized.iter_mut().enumerate() {
        let x = (index % width as usize) as u32;
        let y = (index / width as usize) as u32;
        let gain = match cfa.color_at(x, y).ok_or(DemosaicError::UnsupportedCfa)? {
            CfaColor::Red => gains[0],
            CfaColor::Green => gains[1],
            CfaColor::Blue => gains[2],
            CfaColor::Extra | CfaColor::Monochrome => return Err(DemosaicError::UnsupportedCfa),
        };
        *sample *= gain;
    }
    match method {
        DemosaicMethod::Bilinear => demosaic_bilinear_normalized(frame, &normalized),
        DemosaicMethod::MalvarHeCutler => demosaic_mhc_normalized(frame, &normalized),
        #[cfg(feature = "rawtherapee-rcd")]
        DemosaicMethod::Rcd => demosaic_rcd_normalized(frame, &normalized),
    }
}

/// Demosaic a normalized Bayer sensor frame using Ratio-Corrected Demosaicing.
#[cfg(feature = "rawtherapee-rcd")]
pub fn demosaic_rcd(frame: &RawFrame) -> Result<LinearRgbImage, DemosaicError> {
    frame.validate().map_err(DemosaicError::InvalidFrame)?;
    let normalized = frame
        .normalized_samples()
        .map_err(DemosaicError::InvalidFrame)?;
    demosaic_rcd_normalized(frame, &normalized)
}

/// Demosaic a normalized Bayer sensor frame with bilinear interpolation.
pub fn demosaic_bilinear(frame: &RawFrame) -> Result<LinearRgbImage, DemosaicError> {
    frame.validate().map_err(DemosaicError::InvalidFrame)?;
    let normalized = frame
        .normalized_samples()
        .map_err(DemosaicError::InvalidFrame)?;
    demosaic_bilinear_normalized(frame, &normalized)
}

/// Demosaic a normalized Bayer sensor frame with Malvar-He-Cutler 5x5 filters.
pub fn demosaic_malvar_he_cutler(frame: &RawFrame) -> Result<LinearRgbImage, DemosaicError> {
    frame.validate().map_err(DemosaicError::InvalidFrame)?;
    let normalized = frame
        .normalized_samples()
        .map_err(DemosaicError::InvalidFrame)?;
    demosaic_mhc_normalized(frame, &normalized)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::raw::{CfaPattern, LevelMap, Orientation, RawMetadata};

    fn frame(cfa: CfaPattern, width: u32, height: u32) -> RawFrame {
        let mut samples = Vec::with_capacity((width * height) as usize);
        for y in 0..height {
            for x in 0..width {
                samples.push(match cfa.color_at(x, y).unwrap() {
                    CfaColor::Red => 800,
                    CfaColor::Green => 400,
                    CfaColor::Blue => 200,
                    _ => 0,
                });
            }
        }
        RawFrame {
            metadata: RawMetadata {
                make: "Test".into(),
                model: "Bayer".into(),
                width,
                height,
                bits_per_sample: 12,
                components_per_pixel: 1,
                cfa: Some(cfa),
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
                    values: vec![1000.0],
                },
                camera_white_balance: None,
                white_balance_rgb_applicable: false,
                xyz_to_camera: [[1.0, 0.0, 0.0]; 4],
                color_matrices: vec![],
                dng_tags: vec![],
                active_area: None,
                recommended_crop: None,
                dng_default_crop: None,
                masked_areas: vec![],
                orientation: Orientation::Normal,
            },
            samples,
        }
    }

    fn rggb() -> CfaPattern {
        CfaPattern {
            width: 2,
            height: 2,
            cells: vec![
                CfaColor::Red,
                CfaColor::Green,
                CfaColor::Green,
                CfaColor::Blue,
            ],
        }
    }

    #[cfg(feature = "rawtherapee-rcd")]
    #[test]
    fn rcd_reconstructs_constant_color_for_all_bayer_phases() {
        let patterns = [
            rggb(),
            CfaPattern {
                width: 2,
                height: 2,
                cells: vec![
                    CfaColor::Blue,
                    CfaColor::Green,
                    CfaColor::Green,
                    CfaColor::Red,
                ],
            },
            CfaPattern {
                width: 2,
                height: 2,
                cells: vec![
                    CfaColor::Green,
                    CfaColor::Red,
                    CfaColor::Blue,
                    CfaColor::Green,
                ],
            },
            CfaPattern {
                width: 2,
                height: 2,
                cells: vec![
                    CfaColor::Green,
                    CfaColor::Blue,
                    CfaColor::Red,
                    CfaColor::Green,
                ],
            },
        ];
        for pattern in patterns {
            let source = frame(pattern, 16, 16);
            let normalized = source.normalized_samples().unwrap();
            let bilinear = demosaic_bilinear(&source).unwrap();
            let image = demosaic_rcd(&source).unwrap();
            let cfa = source.metadata.cfa.as_ref().unwrap();

            assert!(image
                .pixels()
                .iter()
                .flatten()
                .all(|sample| sample.is_finite()));

            for y in 0..16 {
                for x in 0..16 {
                    let index = (y * 16 + x) as usize;
                    let pixel = image.pixels()[index];
                    let sensor_channel = channel(cfa.color_at(x, y).unwrap());
                    assert_eq!(pixel[sensor_channel], normalized[index]);

                    // RCD only writes the 4-pixel-safe interior. The outer border
                    // must remain exactly equal to the bilinear fallback.
                    if !(4..12).contains(&x) || !(4..12).contains(&y) {
                        assert_eq!(pixel, bilinear.pixels()[index]);
                    }
                }
            }
        }
    }

    #[cfg(feature = "rawtherapee-rcd")]
    #[test]
    fn rcd_preserves_values_above_one_and_uses_bilinear_for_small_images() {
        let mut source = frame(rggb(), 16, 16);
        source.metadata.white_levels.values[0] = 500.0;
        let image = demosaic_rcd(&source).unwrap();
        assert!(image.pixels().iter().any(|pixel| pixel[0] > 1.0));

        let small = frame(rggb(), 8, 8);
        assert_eq!(
            demosaic_rcd(&small).unwrap(),
            demosaic_bilinear(&small).unwrap()
        );
    }

    #[test]
    fn white_balance_gains_are_applied_to_observed_cfa_samples_before_mhc() {
        let source = frame(rggb(), 12, 12);
        let baseline = demosaic_malvar_he_cutler(&source).unwrap();
        let gains = [2.0, 1.5, 0.5];
        let balanced =
            demosaic_with_white_balance(&source, DemosaicMethod::MalvarHeCutler, gains).unwrap();

        for y in 0..source.metadata.height {
            for x in 0..source.metadata.width {
                let channel = match source
                    .metadata
                    .cfa
                    .as_ref()
                    .unwrap()
                    .color_at(x, y)
                    .unwrap()
                {
                    CfaColor::Red => 0,
                    CfaColor::Green => 1,
                    CfaColor::Blue => 2,
                    _ => unreachable!(),
                };
                let index = (y * source.metadata.width + x) as usize;
                let expected = baseline.pixels()[index][channel] * gains[channel];
                let actual = balanced.pixels()[index][channel];
                assert!(
                    (actual - expected).abs() < 1e-6,
                    "observed CFA value changed at ({x},{y}) channel {channel}: {actual} != {expected}"
                );
            }
        }
    }

    #[test]
    fn bilinear_bayer_reconstructs_constant_color_without_clipping() {
        let image = demosaic_bilinear(&frame(rggb(), 8, 8)).unwrap();
        assert_eq!((image.width(), image.height()), (8, 8));
        for pixel in image.pixels() {
            assert!((pixel[0] - 0.8).abs() < 1e-6);
            assert!((pixel[1] - 0.4).abs() < 1e-6);
            assert!((pixel[2] - 0.2).abs() < 1e-6);
        }
    }

    #[test]
    fn supports_all_four_bayer_phase_arrangements() {
        let patterns = [
            rggb(),
            CfaPattern {
                width: 2,
                height: 2,
                cells: vec![
                    CfaColor::Blue,
                    CfaColor::Green,
                    CfaColor::Green,
                    CfaColor::Red,
                ],
            },
            CfaPattern {
                width: 2,
                height: 2,
                cells: vec![
                    CfaColor::Green,
                    CfaColor::Red,
                    CfaColor::Blue,
                    CfaColor::Green,
                ],
            },
            CfaPattern {
                width: 2,
                height: 2,
                cells: vec![
                    CfaColor::Green,
                    CfaColor::Blue,
                    CfaColor::Red,
                    CfaColor::Green,
                ],
            },
        ];
        for pattern in patterns {
            let image = demosaic_bilinear(&frame(pattern, 8, 8)).unwrap();
            assert!(image.pixels().iter().all(|pixel| {
                (pixel[0] - 0.8).abs() < 1e-6
                    && (pixel[1] - 0.4).abs() < 1e-6
                    && (pixel[2] - 0.2).abs() < 1e-6
            }));
        }
    }

    #[test]
    fn rejects_non_bayer_cfa_instead_of_guessing() {
        let xtrans = CfaPattern {
            width: 3,
            height: 3,
            cells: vec![CfaColor::Green; 9],
        };
        assert_eq!(
            demosaic_bilinear(&frame(xtrans, 8, 8)).unwrap_err(),
            DemosaicError::UnsupportedCfa
        );
    }

    #[test]
    fn mhc_filter_kernels_have_zero_dc_response_for_channel_difference_terms() {
        assert_eq!(MHC_GREEN.iter().sum::<i32>(), 16);
        assert_eq!(MHC_HORIZONTAL.iter().sum::<i32>(), 16);
        assert_eq!(MHC_DIAGONAL.iter().sum::<i32>(), 16);
        assert_eq!(
            transpose_kernel(&MHC_HORIZONTAL),
            [0, 0, -2, 0, 0, 0, -2, 8, -2, 0, 1, 0, 10, 0, 1, 0, -2, 8, -2, 0, 0, 0, -2, 0, 0,]
        );
    }

    #[test]
    fn malvar_he_cutler_exactly_reconstructs_linear_channel_ramps_interior() {
        let cfa = rggb();
        let width = 16;
        let height = 16;
        let mut source = frame(cfa.clone(), width, height);
        let mut samples = Vec::with_capacity((width * height) as usize);

        // A linear RGB ramp is affine in x/y. For a Bayer mosaic the MHC
        // kernels reproduce these channel values exactly in the 5x5 interior.
        for y in 0..height {
            for x in 0..width {
                let rgb = [
                    0.30 + 0.002 * x as f32 + 0.001 * y as f32,
                    0.40 + 0.001 * x as f32 + 0.002 * y as f32,
                    0.20 + 0.0015 * x as f32 + 0.0005 * y as f32,
                ];
                let channel = match cfa.color_at(x, y).unwrap() {
                    CfaColor::Red => 0,
                    CfaColor::Green => 1,
                    CfaColor::Blue => 2,
                    _ => unreachable!(),
                };
                samples.push((rgb[channel] * 1000.0).round() as u16);
            }
        }
        source.samples = samples;
        let image = demosaic_malvar_he_cutler(&source).unwrap();

        // The source is quantized to u16, so bound the error by the
        // quantization noise propagated through the small integer kernels.
        for y in 2..height - 2 {
            for x in 2..width - 2 {
                let actual = image.pixels()[(y * width + x) as usize];
                for (channel, actual_value) in actual.iter().enumerate() {
                    let expected = match channel {
                        0 => 0.30 + 0.002 * x as f32 + 0.001 * y as f32,
                        1 => 0.40 + 0.001 * x as f32 + 0.002 * y as f32,
                        _ => 0.20 + 0.0015 * x as f32 + 0.0005 * y as f32,
                    };
                    assert!(
                        (*actual_value - expected).abs() < 0.002,
                        "pixel ({x},{y}) channel {channel}: got {actual_value}, expected {expected}"
                    );
                }
            }
        }
    }

    #[test]
    fn malvar_he_cutler_reconstructs_linear_ramp_for_all_bayer_phases() {
        let patterns = [
            rggb(),
            CfaPattern {
                width: 2,
                height: 2,
                cells: vec![
                    CfaColor::Blue,
                    CfaColor::Green,
                    CfaColor::Green,
                    CfaColor::Red,
                ],
            },
            CfaPattern {
                width: 2,
                height: 2,
                cells: vec![
                    CfaColor::Green,
                    CfaColor::Red,
                    CfaColor::Blue,
                    CfaColor::Green,
                ],
            },
            CfaPattern {
                width: 2,
                height: 2,
                cells: vec![
                    CfaColor::Green,
                    CfaColor::Blue,
                    CfaColor::Red,
                    CfaColor::Green,
                ],
            },
        ];

        for cfa in patterns {
            let width = 16;
            let height = 16;
            let mut source = frame(cfa.clone(), width, height);
            let mut samples = Vec::with_capacity((width * height) as usize);
            for y in 0..height {
                for x in 0..width {
                    let rgb = [
                        0.30 + 0.002 * x as f32 + 0.001 * y as f32,
                        0.40 + 0.001 * x as f32 + 0.002 * y as f32,
                        0.20 + 0.0015 * x as f32 + 0.0005 * y as f32,
                    ];
                    let channel = match cfa.color_at(x, y).unwrap() {
                        CfaColor::Red => 0,
                        CfaColor::Green => 1,
                        CfaColor::Blue => 2,
                        _ => unreachable!(),
                    };
                    samples.push((rgb[channel] * 1000.0).round() as u16);
                }
            }
            source.samples = samples;
            let image = demosaic_malvar_he_cutler(&source).unwrap();

            for y in 2..height - 2 {
                for x in 2..width - 2 {
                    let actual = image.pixels()[(y * width + x) as usize];
                    let expected = [
                        0.30 + 0.002 * x as f32 + 0.001 * y as f32,
                        0.40 + 0.001 * x as f32 + 0.002 * y as f32,
                        0.20 + 0.0015 * x as f32 + 0.0005 * y as f32,
                    ];
                    for (channel, (actual_value, expected_value)) in
                        actual.iter().zip(expected.iter()).enumerate()
                    {
                        assert!(
                            (*actual_value - *expected_value).abs() < 0.002,
                            "phase {:?}, pixel ({x},{y}) channel {channel}: got {actual_value}, expected {expected_value}",
                            cfa.cells
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn malvar_he_cutler_falls_back_to_bilinear_when_image_has_no_filter_interior() {
        for (width, height) in [(2, 8), (8, 2), (3, 3), (4, 4)] {
            let source = frame(rggb(), width, height);
            let mhc = demosaic_malvar_he_cutler(&source).unwrap();
            let bilinear = demosaic_bilinear(&source).unwrap();
            assert_eq!(mhc, bilinear, "fallback mismatch for {width}x{height}");
        }
    }

    #[test]
    fn one_pixel_mosaic_is_rejected_when_missing_color_samples_cannot_be_interpolated() {
        let source = frame(rggb(), 1, 1);
        assert!(matches!(
            demosaic_malvar_he_cutler(&source),
            Err(DemosaicError::MissingNeighbor {
                x: 0,
                y: 0,
                channel: 1,
            })
        ));
    }

    #[test]
    fn malvar_he_cutler_preserves_observed_mosaic_samples() {
        let source = frame(rggb(), 12, 12);
        let image = demosaic_malvar_he_cutler(&source).unwrap();
        let normalized = source.normalized_samples().unwrap();
        for y in 0..source.metadata.height {
            for x in 0..source.metadata.width {
                let channel = match source
                    .metadata
                    .cfa
                    .as_ref()
                    .unwrap()
                    .color_at(x, y)
                    .unwrap()
                {
                    CfaColor::Red => 0,
                    CfaColor::Green => 1,
                    CfaColor::Blue => 2,
                    _ => unreachable!(),
                };
                let expected = normalized[(y * source.metadata.width + x) as usize];
                let actual = image.pixels()[(y * source.metadata.width + x) as usize][channel];
                assert!(
                    (actual - expected).abs() < 1e-6,
                    "mosaic sample mismatch at ({x},{y}) channel {channel}"
                );
            }
        }
    }

    #[test]
    fn malvar_he_cutler_reconstructs_constant_color_for_all_bayer_phases() {
        let patterns = [
            rggb(),
            CfaPattern {
                width: 2,
                height: 2,
                cells: vec![
                    CfaColor::Blue,
                    CfaColor::Green,
                    CfaColor::Green,
                    CfaColor::Red,
                ],
            },
            CfaPattern {
                width: 2,
                height: 2,
                cells: vec![
                    CfaColor::Green,
                    CfaColor::Red,
                    CfaColor::Blue,
                    CfaColor::Green,
                ],
            },
            CfaPattern {
                width: 2,
                height: 2,
                cells: vec![
                    CfaColor::Green,
                    CfaColor::Blue,
                    CfaColor::Red,
                    CfaColor::Green,
                ],
            },
        ];
        for pattern in patterns {
            let image = demosaic_malvar_he_cutler(&frame(pattern, 12, 12)).unwrap();
            assert!(image.pixels().iter().all(|pixel| {
                (pixel[0] - 0.8).abs() < 1e-6
                    && (pixel[1] - 0.4).abs() < 1e-6
                    && (pixel[2] - 0.2).abs() < 1e-6
            }));
        }
    }

    #[test]
    fn malvar_he_cutler_preserves_values_above_one() {
        let mut source = frame(rggb(), 12, 12);
        source.metadata.white_levels.values[0] = 500.0;
        let image = demosaic_malvar_he_cutler(&source).unwrap();
        assert!(image.pixels().iter().any(|pixel| pixel[0] > 1.0));
    }

    #[test]
    fn preserves_scene_values_above_one() {
        let mut source = frame(rggb(), 8, 8);
        source.metadata.white_levels.values[0] = 500.0;
        let image = demosaic_bilinear(&source).unwrap();
        assert!(image.pixels().iter().any(|pixel| pixel[0] > 1.0));
    }
}
