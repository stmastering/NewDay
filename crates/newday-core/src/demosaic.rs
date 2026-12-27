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
    MissingNeighbor { x: u32, y: u32, channel: usize },
    Image(EngineError),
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
    fn average_neighbors(
        &self,
        x: u32,
        y: u32,
        target: CfaColor,
        offsets: &[(i32, i32)],
    ) -> Result<f32, DemosaicError> {
        let mut sum = 0.0_f64;
        let mut count = 0_u32;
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
            sum += f64::from(self.samples[ny as usize * self.width as usize + nx as usize]);
            count += 1;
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

/// Demosaic a normalized Bayer sensor frame with bilinear interpolation.
///
/// Black/white normalization is delegated to RawFrame::normalized_samples.
/// No white balance, camera matrix, tone curve, display gamma or clipping is applied.
pub fn demosaic_bilinear(frame: &RawFrame) -> Result<LinearRgbImage, DemosaicError> {
    frame.validate().map_err(DemosaicError::InvalidFrame)?;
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
    let normalized = frame
        .normalized_samples()
        .map_err(DemosaicError::InvalidFrame)?;
    let view = MosaicView {
        samples: &normalized,
        width,
        height,
        cfa,
    };
    let mut pixels = Vec::with_capacity(normalized.len());

    for y in 0..height {
        for x in 0..width {
            let site = cfa.color_at(x, y).ok_or(DemosaicError::UnsupportedCfa)?;
            let own = normalized[y as usize * width as usize + x as usize];
            let mut rgb = [0.0; 3];
            match site {
                CfaColor::Red => {
                    rgb[0] = own;
                    rgb[1] = average_neighbors(
                        &normalized,
                        width,
                        height,
                        cfa,
                        x,
                        y,
                        CfaColor::Green,
                        &AXIAL,
                    )?;
                    rgb[2] = average_neighbors(
                        &normalized,
                        width,
                        height,
                        cfa,
                        x,
                        y,
                        CfaColor::Blue,
                        &DIAGONAL,
                    )?;
                }
                CfaColor::Blue => {
                    rgb[2] = own;
                    rgb[1] = average_neighbors(
                        &normalized,
                        width,
                        height,
                        cfa,
                        x,
                        y,
                        CfaColor::Green,
                        &AXIAL,
                    )?;
                    rgb[0] = average_neighbors(
                        &normalized,
                        width,
                        height,
                        cfa,
                        x,
                        y,
                        CfaColor::Red,
                        &DIAGONAL,
                    )?;
                }
                CfaColor::Green => {
                    rgb[1] = own;
                    let red_offsets = if cfa.color_at(x.saturating_sub(1), y) == Some(CfaColor::Red)
                        || cfa.color_at(x.saturating_add(1), y) == Some(CfaColor::Red)
                    {
                        &HORIZONTAL
                    } else {
                        &VERTICAL
                    };
                    let blue_offsets = if cfa.color_at(x.saturating_sub(1), y)
                        == Some(CfaColor::Blue)
                        || cfa.color_at(x.saturating_add(1), y) == Some(CfaColor::Blue)
                    {
                        &HORIZONTAL
                    } else {
                        &VERTICAL
                    };
                    rgb[0] = average_neighbors(
                        &normalized,
                        width,
                        height,
                        cfa,
                        x,
                        y,
                        CfaColor::Red,
                        red_offsets,
                    )?;
                    rgb[2] = average_neighbors(
                        &normalized,
                        width,
                        height,
                        cfa,
                        x,
                        y,
                        CfaColor::Blue,
                        blue_offsets,
                    )?;
                }
                CfaColor::Extra | CfaColor::Monochrome => {
                    return Err(DemosaicError::UnsupportedCfa)
                }
            }
            pixels.push(rgb);
        }
    }
    LinearRgbImage::new(width, height, pixels).map_err(DemosaicError::Image)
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
                xyz_to_camera: [[1.0, 0.0, 0.0]; 4],
                active_area: None,
                recommended_crop: None,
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
    fn preserves_scene_values_above_one() {
        let mut source = frame(rggb(), 8, 8);
        source.metadata.white_levels.values[0] = 500.0;
        let image = demosaic_bilinear(&source).unwrap();
        assert!(image.pixels().iter().any(|pixel| pixel[0] > 1.0));
    }
}
