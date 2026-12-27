//! Reference CPU image primitives. These contracts are deliberately independent
//! of the eventual UI, RAW decoder and GPU backend.

use std::fmt;

/// Half-open image rectangle: [x, x + width) × [y, y + height).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Rect {
    pub fn right(self) -> u64 {
        u64::from(self.x) + u64::from(self.width)
    }
    pub fn bottom(self) -> u64 {
        u64::from(self.y) + u64::from(self.height)
    }

    pub fn intersect(self, bounds: Self) -> Self {
        let x0 = self.x.max(bounds.x);
        let y0 = self.y.max(bounds.y);
        let x1 = self.right().min(bounds.right()).max(u64::from(x0));
        let y1 = self.bottom().min(bounds.bottom()).max(u64::from(y0));
        Self {
            x: x0,
            y: y0,
            width: (x1 - u64::from(x0)) as u32,
            height: (y1 - u64::from(y0)) as u32,
        }
    }

    pub fn expand(self, halo: Halo, bounds: Self) -> Self {
        let x0 = self.x.saturating_sub(halo.left);
        let y0 = self.y.saturating_sub(halo.top);
        let x1 = self
            .right()
            .saturating_add(u64::from(halo.right))
            .min(u64::from(u32::MAX)) as u32;
        let y1 = self
            .bottom()
            .saturating_add(u64::from(halo.bottom))
            .min(u64::from(u32::MAX)) as u32;
        Self {
            x: x0,
            y: y0,
            width: x1.saturating_sub(x0),
            height: y1.saturating_sub(y0),
        }
        .intersect(bounds)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Halo {
    pub left: u32,
    pub top: u32,
    pub right: u32,
    pub bottom: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tile {
    /// Region written by this operation.
    pub output: Rect,
    /// Region the operation must read, including its neighborhood requirement.
    pub input: Rect,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineError {
    EmptyImage,
    ZeroTileSize,
    InvalidBufferLength { expected: usize, actual: usize },
    NonFiniteSample { index: usize, channel: usize },
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for EngineError {}

/// Deterministic row-major tile planner. Each output pixel belongs to exactly one tile;
/// input regions may overlap to satisfy convolution/demosaic neighborhood requirements.
pub fn plan_tiles(
    width: u32,
    height: u32,
    tile_width: u32,
    tile_height: u32,
    halo: Halo,
) -> Result<Vec<Tile>, EngineError> {
    if width == 0 || height == 0 {
        return Err(EngineError::EmptyImage);
    }
    if tile_width == 0 || tile_height == 0 {
        return Err(EngineError::ZeroTileSize);
    }
    let bounds = Rect {
        x: 0,
        y: 0,
        width,
        height,
    };
    let mut tiles = Vec::new();
    let mut y = 0;
    while y < height {
        let h = tile_height.min(height - y);
        let mut x = 0;
        while x < width {
            let w = tile_width.min(width - x);
            let output = Rect {
                x,
                y,
                width: w,
                height: h,
            };
            tiles.push(Tile {
                output,
                input: output.expand(halo, bounds),
            });
            x += w;
        }
        y += h;
    }
    Ok(tiles)
}

/// Scene-linear, interleaved RGB float image. Values are intentionally not clamped:
/// negative intermediate values and highlights above 1.0 are representable.
#[derive(Debug, Clone, PartialEq)]
pub struct LinearRgbImage {
    width: u32,
    height: u32,
    pixels: Vec<[f32; 3]>,
}

impl LinearRgbImage {
    pub fn new(width: u32, height: u32, pixels: Vec<[f32; 3]>) -> Result<Self, EngineError> {
        if width == 0 || height == 0 {
            return Err(EngineError::EmptyImage);
        }
        let expected = (width as usize)
            .checked_mul(height as usize)
            .ok_or(EngineError::EmptyImage)?;
        if pixels.len() != expected {
            return Err(EngineError::InvalidBufferLength {
                expected,
                actual: pixels.len(),
            });
        }
        for (index, pixel) in pixels.iter().enumerate() {
            for (channel, value) in pixel.iter().enumerate() {
                if !value.is_finite() {
                    return Err(EngineError::NonFiniteSample { index, channel });
                }
            }
        }
        Ok(Self {
            width,
            height,
            pixels,
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }
    pub fn height(&self) -> u32 {
        self.height
    }
    pub fn pixels(&self) -> &[[f32; 3]] {
        &self.pixels
    }
    pub fn pixels_mut(&mut self) -> &mut [[f32; 3]] {
        &mut self.pixels
    }

    /// Scene-referred exposure adjustment. No display encoding, tone mapping or clipping.
    pub fn apply_exposure(&mut self, stops: f32) -> Result<(), EngineError> {
        if !stops.is_finite() {
            return Err(EngineError::NonFiniteSample {
                index: 0,
                channel: 0,
            });
        }
        let multiplier = 2.0_f32.powf(stops);
        if !multiplier.is_finite() {
            return Err(EngineError::NonFiniteSample {
                index: 0,
                channel: 0,
            });
        }

        // Validate the complete result before mutating anything. A failed operation
        // must not leave a half-updated image in the document graph.
        for (index, pixel) in self.pixels.iter().enumerate() {
            for (channel, value) in pixel.iter().enumerate() {
                if !(*value * multiplier).is_finite() {
                    return Err(EngineError::NonFiniteSample { index, channel });
                }
            }
        }
        for pixel in &mut self.pixels {
            for value in pixel {
                *value *= multiplier;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tile_plan_covers_image_once_in_row_major_order() {
        let tiles = plan_tiles(5, 3, 2, 2, Halo::default()).unwrap();
        assert_eq!(tiles.len(), 6);
        assert_eq!(
            tiles[0].output,
            Rect {
                x: 0,
                y: 0,
                width: 2,
                height: 2
            }
        );
        assert_eq!(
            tiles[1].output,
            Rect {
                x: 2,
                y: 0,
                width: 2,
                height: 2
            }
        );
        assert_eq!(
            tiles[2].output,
            Rect {
                x: 4,
                y: 0,
                width: 1,
                height: 2
            }
        );
        let area: u64 = tiles
            .iter()
            .map(|t| u64::from(t.output.width) * u64::from(t.output.height))
            .sum();
        assert_eq!(area, 15);
    }

    #[test]
    fn halo_expands_reads_but_is_clipped_to_image() {
        let tiles = plan_tiles(
            8,
            8,
            4,
            4,
            Halo {
                left: 1,
                top: 1,
                right: 2,
                bottom: 2,
            },
        )
        .unwrap();
        assert_eq!(
            tiles[0].input,
            Rect {
                x: 0,
                y: 0,
                width: 6,
                height: 6
            }
        );
        assert_eq!(
            tiles[3].input,
            Rect {
                x: 3,
                y: 3,
                width: 5,
                height: 5
            }
        );
    }

    #[test]
    fn rejects_zero_tile_dimensions() {
        assert_eq!(
            plan_tiles(10, 10, 0, 4, Halo::default()),
            Err(EngineError::ZeroTileSize)
        );
    }

    #[test]
    fn exposure_preserves_hdr_and_does_not_clamp() {
        let mut image = LinearRgbImage::new(1, 1, vec![[0.18, 1.0, 2.0]]).unwrap();
        image.apply_exposure(1.0).unwrap();
        assert_eq!(image.pixels(), &[[0.36, 2.0, 4.0]]);
    }

    #[test]
    fn failed_exposure_is_transactional() {
        let mut image =
            LinearRgbImage::new(2, 1, vec![[1.0, 2.0, 3.0], [f32::MAX, 1.0, 1.0]]).unwrap();
        let original = image.clone();
        assert!(image.apply_exposure(1.0).is_err());
        assert_eq!(image, original);
    }

    #[test]
    fn rejects_nan_input() {
        assert!(matches!(
            LinearRgbImage::new(1, 1, vec![[f32::NAN, 0.0, 0.0]]),
            Err(EngineError::NonFiniteSample { .. })
        ));
    }
}
