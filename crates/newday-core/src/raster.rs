//! Optional raster I/O adapter powered by image-rs.
//!
//! Decoding preserves the source sample width/channel layout and the metadata exposed
//! by the format decoder. It deliberately does not perform ICC conversion, orientation
//! transforms, alpha compositing, or transfer-function decoding.

use std::io::{BufRead, Cursor, Seek};
use std::path::Path;

use image::{DynamicImage, ExtendedColorType, ImageDecoder, ImageFormat, ImageReader, Limits};

use crate::raw::Orientation;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RasterFormat {
    Jpeg,
    Png,
    Tiff,
    WebP,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RasterSourceColorType {
    Alpha8,
    L1,
    La1,
    Rgb1,
    Rgba1,
    L2,
    La2,
    Rgb2,
    Rgba2,
    L4,
    La4,
    Rgb4,
    Rgba4,
    Rgb5x1,
    L8,
    La8,
    Rgb8,
    Rgba8,
    L16,
    La16,
    Rgb16,
    Rgba16,
    Bgr8,
    Bgra8,
    Rgb32F,
    Rgba32F,
    Cmyk8,
    Cmyk16,
    Unknown(u8),
}

impl From<ExtendedColorType> for RasterSourceColorType {
    fn from(value: ExtendedColorType) -> Self {
        match value {
            ExtendedColorType::A8 => Self::Alpha8,
            ExtendedColorType::L1 => Self::L1,
            ExtendedColorType::La1 => Self::La1,
            ExtendedColorType::Rgb1 => Self::Rgb1,
            ExtendedColorType::Rgba1 => Self::Rgba1,
            ExtendedColorType::L2 => Self::L2,
            ExtendedColorType::La2 => Self::La2,
            ExtendedColorType::Rgb2 => Self::Rgb2,
            ExtendedColorType::Rgba2 => Self::Rgba2,
            ExtendedColorType::L4 => Self::L4,
            ExtendedColorType::La4 => Self::La4,
            ExtendedColorType::Rgb4 => Self::Rgb4,
            ExtendedColorType::Rgba4 => Self::Rgba4,
            ExtendedColorType::Rgb5x1 => Self::Rgb5x1,
            ExtendedColorType::L8 => Self::L8,
            ExtendedColorType::La8 => Self::La8,
            ExtendedColorType::Rgb8 => Self::Rgb8,
            ExtendedColorType::Rgba8 => Self::Rgba8,
            ExtendedColorType::L16 => Self::L16,
            ExtendedColorType::La16 => Self::La16,
            ExtendedColorType::Rgb16 => Self::Rgb16,
            ExtendedColorType::Rgba16 => Self::Rgba16,
            ExtendedColorType::Bgr8 => Self::Bgr8,
            ExtendedColorType::Bgra8 => Self::Bgra8,
            ExtendedColorType::Rgb32F => Self::Rgb32F,
            ExtendedColorType::Rgba32F => Self::Rgba32F,
            ExtendedColorType::Cmyk8 => Self::Cmyk8,
            ExtendedColorType::Cmyk16 => Self::Cmyk16,
            ExtendedColorType::Unknown(bits) => Self::Unknown(bits),
            _ => Self::Unknown(value.bits_per_pixel().min(u8::MAX as u16) as u8),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RasterPixelFormat {
    Gray8,
    GrayAlpha8,
    Rgb8,
    Rgba8,
    Gray16,
    GrayAlpha16,
    Rgb16,
    Rgba16,
    Rgb32F,
    Rgba32F,
}

impl RasterPixelFormat {
    pub const fn channels(self) -> u64 {
        match self {
            Self::Gray8 | Self::Gray16 => 1,
            Self::GrayAlpha8 | Self::GrayAlpha16 => 2,
            Self::Rgb8 | Self::Rgb16 | Self::Rgb32F => 3,
            Self::Rgba8 | Self::Rgba16 | Self::Rgba32F => 4,
        }
    }

    pub const fn bits_per_channel(self) -> u8 {
        match self {
            Self::Gray8 | Self::GrayAlpha8 | Self::Rgb8 | Self::Rgba8 => 8,
            Self::Gray16 | Self::GrayAlpha16 | Self::Rgb16 | Self::Rgba16 => 16,
            Self::Rgb32F | Self::Rgba32F => 32,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum RasterPixels {
    Gray8(Vec<u8>),
    GrayAlpha8(Vec<u8>),
    Rgb8(Vec<u8>),
    Rgba8(Vec<u8>),
    Gray16(Vec<u16>),
    GrayAlpha16(Vec<u16>),
    Rgb16(Vec<u16>),
    Rgba16(Vec<u16>),
    Rgb32F(Vec<f32>),
    Rgba32F(Vec<f32>),
}

impl RasterPixels {
    pub const fn format(&self) -> RasterPixelFormat {
        match self {
            Self::Gray8(_) => RasterPixelFormat::Gray8,
            Self::GrayAlpha8(_) => RasterPixelFormat::GrayAlpha8,
            Self::Rgb8(_) => RasterPixelFormat::Rgb8,
            Self::Rgba8(_) => RasterPixelFormat::Rgba8,
            Self::Gray16(_) => RasterPixelFormat::Gray16,
            Self::GrayAlpha16(_) => RasterPixelFormat::GrayAlpha16,
            Self::Rgb16(_) => RasterPixelFormat::Rgb16,
            Self::Rgba16(_) => RasterPixelFormat::Rgba16,
            Self::Rgb32F(_) => RasterPixelFormat::Rgb32F,
            Self::Rgba32F(_) => RasterPixelFormat::Rgba32F,
        }
    }

    pub fn sample_count(&self) -> usize {
        match self {
            Self::Gray8(v) | Self::GrayAlpha8(v) | Self::Rgb8(v) | Self::Rgba8(v) => v.len(),
            Self::Gray16(v) | Self::GrayAlpha16(v) | Self::Rgb16(v) | Self::Rgba16(v) => v.len(),
            Self::Rgb32F(v) | Self::Rgba32F(v) => v.len(),
        }
    }
}

/// Decoder limits. The dimension limits are strict; max_decoded_bytes is also
/// passed to image-rs decoders as their allocation budget (best effort for formats
/// whose decoder cannot strictly account for all intermediate allocations).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RasterDecodeLimits {
    pub max_width: u32,
    pub max_height: u32,
    pub max_decoded_bytes: u64,
}

impl Default for RasterDecodeLimits {
    fn default() -> Self {
        Self {
            max_width: 65_535,
            max_height: 65_535,
            max_decoded_bytes: 1024 * 1024 * 1024,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RasterColorSpace {
    /// H.273/CICP primaries name reported by image-rs.
    pub primaries: String,
    /// H.273/CICP transfer characteristic name reported by image-rs.
    pub transfer: String,
    /// H.273/CICP matrix coefficient name reported by image-rs.
    pub matrix: String,
    /// Full-range/limited-range flag reported by image-rs.
    pub range: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RasterImage {
    /// Dimensions in the encoded pixel array; orientation is retained separately.
    pub width: u32,
    pub height: u32,
    pub format: RasterFormat,
    pub source_color_type: RasterSourceColorType,
    pub pixel_format: RasterPixelFormat,
    pub orientation: Orientation,
    pub color_space: RasterColorSpace,
    pub icc_profile: Option<Vec<u8>>,
    pub exif: Option<Vec<u8>>,
    pub xmp: Option<Vec<u8>>,
    pub iptc: Option<Vec<u8>>,
    pub pixels: RasterPixels,
}

impl RasterImage {
    /// Decode from a filesystem path using the default resource limits.
    /// The file's stored orientation is not applied.
    pub fn decode_path(path: impl AsRef<Path>) -> Result<Self, RasterError> {
        Self::decode_path_with_limits(path, RasterDecodeLimits::default())
    }

    /// Decode from a filesystem path with caller-selected resource limits.
    pub fn decode_path_with_limits(
        path: impl AsRef<Path>,
        limits: RasterDecodeLimits,
    ) -> Result<Self, RasterError> {
        let reader = ImageReader::open(path).map_err(RasterError::Io)?;
        Self::decode_reader(reader, limits)
    }

    /// Decode from an in-memory encoded image using content-based format detection.
    pub fn decode_bytes(bytes: &[u8], limits: RasterDecodeLimits) -> Result<Self, RasterError> {
        let reader = ImageReader::new(Cursor::new(bytes))
            .with_guessed_format()
            .map_err(RasterError::Io)?;
        Self::decode_reader(reader, limits)
    }

    fn decode_reader<R>(
        mut reader: ImageReader<R>,
        limits: RasterDecodeLimits,
    ) -> Result<Self, RasterError>
    where
        R: BufRead + Seek,
    {
        if limits.max_width == 0 || limits.max_height == 0 || limits.max_decoded_bytes == 0 {
            return Err(RasterError::InvalidLimits);
        }

        reader = reader.with_guessed_format().map_err(RasterError::Io)?;
        let format = reader.format().ok_or(RasterError::UnknownFormat)?;
        let format = map_format(format)?;

        let mut image_limits = Limits::default();
        // Width and height are checked directly against the decoder header below,
        // before any pixel allocation. Keep max_alloc as a second guard for decoders
        // that can account for their intermediate/output allocations.
        image_limits.max_alloc = Some(limits.max_decoded_bytes);
        reader.limits(image_limits);

        let mut decoder = reader.into_decoder().map_err(RasterError::Image)?;
        let (width, height) = decoder.dimensions();
        if width == 0 || height == 0 {
            return Err(RasterError::InvalidDimensions);
        }
        if width > limits.max_width || height > limits.max_height {
            return Err(RasterError::ImageDimensionsExceeded {
                width,
                height,
                max_width: limits.max_width,
                max_height: limits.max_height,
            });
        }
        let decoded_bytes = decoder.total_bytes();
        if decoded_bytes > limits.max_decoded_bytes {
            return Err(RasterError::DecodedBufferTooLarge {
                required: decoded_bytes,
                limit: limits.max_decoded_bytes,
            });
        }

        let source_color_type = RasterSourceColorType::from(decoder.original_color_type());
        let icc_profile = decoder.icc_profile().map_err(RasterError::Image)?;
        let exif = decoder.exif_metadata().map_err(RasterError::Image)?;
        let xmp = decoder.xmp_metadata().map_err(RasterError::Image)?;
        let iptc = decoder.iptc_metadata().map_err(RasterError::Image)?;
        let orientation = map_orientation(decoder.orientation().map_err(RasterError::Image)?);

        let image = DynamicImage::from_decoder(decoder).map_err(RasterError::Image)?;
        let cicp = image.color_space();
        let color_space = RasterColorSpace {
            primaries: format!("{:?}", cicp.primaries),
            transfer: format!("{:?}", cicp.transfer),
            matrix: format!("{:?}", cicp.matrix),
            range: format!("{:?}", cicp.full_range),
        };

        let (pixel_format, pixels) = into_pixels(image)?;
        let expected_samples = u64::from(width)
            .checked_mul(u64::from(height))
            .and_then(|n| n.checked_mul(pixel_format.channels()))
            .ok_or(RasterError::InvalidDimensions)?;
        if expected_samples != pixels.sample_count() as u64 {
            return Err(RasterError::InvalidDecodedBuffer {
                expected: expected_samples,
                actual: pixels.sample_count() as u64,
            });
        }

        Ok(Self {
            width,
            height,
            format,
            source_color_type,
            pixel_format,
            orientation,
            color_space,
            icc_profile,
            exif,
            xmp,
            iptc,
            pixels,
        })
    }

    /// Dimensions after applying the preserved orientation tag, without changing
    /// the stored pixel array.
    pub fn display_dimensions(&self) -> (u32, u32) {
        match self.orientation {
            Orientation::Transpose
            | Orientation::Rotate90
            | Orientation::Transverse
            | Orientation::Rotate270 => (self.height, self.width),
            _ => (self.width, self.height),
        }
    }

    pub fn pixel_count(&self) -> u64 {
        u64::from(self.width) * u64::from(self.height)
    }

    /// Convert RGB or RGBA raster data into linear sRGB using Little CMS.
    ///
    /// An embedded RGB ICC profile is preferred. When there is no ICC profile,
    /// the caller must explicitly allow an sRGB assumption; the decoder never
    /// guesses a profile on its own. CMYK, grayscale and unsupported pixel layouts
    /// are rejected rather than silently coerced.
    #[cfg(feature = "icc-lcms2")]
    pub fn to_linear_srgb(
        &self,
        unprofiled: RasterUnprofiledPolicy,
        intent: crate::icc::RenderingIntent,
    ) -> Result<RasterLinearImage, RasterColorError> {
        if self.width == 0 || self.height == 0 {
            return Err(RasterColorError::InvalidDimensions);
        }
        let actual_format = self.pixels.format();
        if self.pixel_format != actual_format {
            return Err(RasterColorError::PixelFormatMismatch {
                declared: self.pixel_format,
                actual: actual_format,
            });
        }
        let expected_samples = self
            .pixel_count()
            .checked_mul(self.pixel_format.channels())
            .ok_or(RasterColorError::InvalidDimensions)?;
        if expected_samples != self.pixels.sample_count() as u64 {
            return Err(RasterColorError::InvalidPixelBuffer {
                expected: expected_samples,
                actual: self.pixels.sample_count() as u64,
            });
        }

        if matches!(
            self.source_color_type,
            RasterSourceColorType::Cmyk8 | RasterSourceColorType::Cmyk16
        ) {
            return Err(RasterColorError::UnsupportedSourceColorType(
                self.source_color_type,
            ));
        }

        let source_profile = match self.icc_profile.as_deref() {
            Some(profile) => profile.to_vec(),
            None => match unprofiled {
                RasterUnprofiledPolicy::Reject => {
                    return Err(RasterColorError::MissingIccProfile);
                }
                RasterUnprofiledPolicy::AssumeSrgb => {
                    crate::icc::srgb_profile_bytes().map_err(RasterColorError::Icc)?
                }
            },
        };

        let linear_profile =
            crate::icc::linear_srgb_profile_bytes().map_err(RasterColorError::Icc)?;
        let transform =
            crate::icc::RgbFloatTransform::from_icc(&source_profile, &linear_profile, intent)
                .map_err(RasterColorError::Icc)?;

        // Keep only small conversion tiles in temporary memory. The source raster
        // and final linear buffer are the only full-frame allocations.
        const TILE_PIXELS: usize = 4096;
        let pixel_count = usize::try_from(self.pixel_count())
            .map_err(|_| RasterColorError::InvalidDimensions)?;
        let mut pixels = Vec::with_capacity(pixel_count);

        for start in (0..pixel_count).step_by(TILE_PIXELS) {
            let end = start.saturating_add(TILE_PIXELS).min(pixel_count);
            let (encoded_rgb, alpha) = self.encoded_rgb_alpha_range(start, end)?;
            let mut linear_rgb = vec![[0.0; 3]; encoded_rgb.len()];
            transform
                .transform_into(&encoded_rgb, &mut linear_rgb)
                .map_err(RasterColorError::Icc)?;

            pixels.extend(
                linear_rgb
                    .into_iter()
                    .zip(alpha)
                    .map(|(rgb, alpha)| [rgb[0], rgb[1], rgb[2], alpha]),
            );
        }

        Ok(RasterLinearImage {
            width: self.width,
            height: self.height,
            pixels,
        })
    }

    #[cfg(feature = "icc-lcms2")]
    fn encoded_rgb_alpha_range(
        &self,
        start: usize,
        end: usize,
    ) -> Result<(Vec<[f32; 3]>, Vec<f32>), RasterColorError> {
        let mut rgb = Vec::with_capacity(end.saturating_sub(start));
        let mut alpha = Vec::with_capacity(end.saturating_sub(start));

        match &self.pixels {
            RasterPixels::Rgb8(values) => {
                for pixel in &values.as_chunks::<3>().0[start..end] {
                    rgb.push([
                        f32::from(pixel[0]) / 255.0,
                        f32::from(pixel[1]) / 255.0,
                        f32::from(pixel[2]) / 255.0,
                    ]);
                    alpha.push(1.0);
                }
            }
            RasterPixels::Rgba8(values) => {
                for pixel in &values.as_chunks::<4>().0[start..end] {
                    rgb.push([
                        f32::from(pixel[0]) / 255.0,
                        f32::from(pixel[1]) / 255.0,
                        f32::from(pixel[2]) / 255.0,
                    ]);
                    alpha.push(f32::from(pixel[3]) / 255.0);
                }
            }
            RasterPixels::Rgb16(values) => {
                for pixel in &values.as_chunks::<3>().0[start..end] {
                    rgb.push([
                        f32::from(pixel[0]) / 65_535.0,
                        f32::from(pixel[1]) / 65_535.0,
                        f32::from(pixel[2]) / 65_535.0,
                    ]);
                    alpha.push(1.0);
                }
            }
            RasterPixels::Rgba16(values) => {
                for pixel in &values.as_chunks::<4>().0[start..end] {
                    rgb.push([
                        f32::from(pixel[0]) / 65_535.0,
                        f32::from(pixel[1]) / 65_535.0,
                        f32::from(pixel[2]) / 65_535.0,
                    ]);
                    alpha.push(f32::from(pixel[3]) / 65_535.0);
                }
            }
            RasterPixels::Rgb32F(values) => {
                for pixel in &values.as_chunks::<3>().0[start..end] {
                    rgb.push([pixel[0], pixel[1], pixel[2]]);
                    alpha.push(1.0);
                }
            }
            RasterPixels::Rgba32F(values) => {
                for pixel in &values.as_chunks::<4>().0[start..end] {
                    rgb.push([pixel[0], pixel[1], pixel[2]]);
                    alpha.push(pixel[3]);
                }
            }
            other => {
                return Err(RasterColorError::UnsupportedPixelFormat(other.format()));
            }
        }

        if alpha.iter().any(|value| !value.is_finite()) {
            return Err(RasterColorError::NonFiniteAlpha);
        }

        Ok((rgb, alpha))
    }
}

/// Policy for raster images without an embedded ICC profile.
#[cfg(feature = "icc-lcms2")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RasterUnprofiledPolicy {
    /// Reject the image until the caller provides a profile or an explicit fallback.
    Reject,
    /// Explicitly interpret the unprofiled RGB values as encoded sRGB.
    AssumeSrgb,
}

/// Scene-linear sRGB pixels with straight (unassociated) alpha in 0..=1 for
/// integer-alpha inputs. RGB is not clipped and may legitimately be outside 0..=1.
#[cfg(feature = "icc-lcms2")]
#[derive(Debug, Clone, PartialEq)]
pub struct RasterLinearImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<[f32; 4]>,
}

#[cfg(feature = "icc-lcms2")]
#[derive(Debug)]
pub enum RasterColorError {
    MissingIccProfile,
    InvalidDimensions,
    PixelFormatMismatch {
        declared: RasterPixelFormat,
        actual: RasterPixelFormat,
    },
    InvalidPixelBuffer {
        expected: u64,
        actual: u64,
    },
    UnsupportedSourceColorType(RasterSourceColorType),
    UnsupportedPixelFormat(RasterPixelFormat),
    NonFiniteAlpha,
    Icc(crate::icc::IccError),
}

#[cfg(feature = "icc-lcms2")]
impl std::fmt::Display for RasterColorError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

#[cfg(feature = "icc-lcms2")]
impl std::error::Error for RasterColorError {}

#[derive(Debug)]
pub enum RasterError {
    Io(std::io::Error),
    Image(image::ImageError),
    UnknownFormat,
    UnsupportedFormat(String),
    UnsupportedPixelFormat(String),
    InvalidLimits,
    InvalidDimensions,
    ImageDimensionsExceeded {
        width: u32,
        height: u32,
        max_width: u32,
        max_height: u32,
    },
    DecodedBufferTooLarge {
        required: u64,
        limit: u64,
    },
    InvalidDecodedBuffer {
        expected: u64,
        actual: u64,
    },
}

impl std::fmt::Display for RasterError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for RasterError {}

fn map_format(format: ImageFormat) -> Result<RasterFormat, RasterError> {
    match format {
        ImageFormat::Jpeg => Ok(RasterFormat::Jpeg),
        ImageFormat::Png => Ok(RasterFormat::Png),
        ImageFormat::Tiff => Ok(RasterFormat::Tiff),
        ImageFormat::WebP => Ok(RasterFormat::WebP),
        other => Err(RasterError::UnsupportedFormat(format!("{other:?}"))),
    }
}

fn map_orientation(value: image::metadata::Orientation) -> Orientation {
    match value {
        image::metadata::Orientation::NoTransforms => Orientation::Normal,
        image::metadata::Orientation::Rotate90 => Orientation::Rotate90,
        image::metadata::Orientation::Rotate180 => Orientation::Rotate180,
        image::metadata::Orientation::Rotate270 => Orientation::Rotate270,
        image::metadata::Orientation::FlipHorizontal => Orientation::MirrorHorizontal,
        image::metadata::Orientation::FlipVertical => Orientation::MirrorVertical,
        image::metadata::Orientation::Rotate90FlipH => Orientation::Transpose,
        image::metadata::Orientation::Rotate270FlipH => Orientation::Transverse,
    }
}

fn into_pixels(image: DynamicImage) -> Result<(RasterPixelFormat, RasterPixels), RasterError> {
    Ok(match image {
        DynamicImage::ImageLuma8(v) => {
            (RasterPixelFormat::Gray8, RasterPixels::Gray8(v.into_raw()))
        }
        DynamicImage::ImageLumaA8(v) => (
            RasterPixelFormat::GrayAlpha8,
            RasterPixels::GrayAlpha8(v.into_raw()),
        ),
        DynamicImage::ImageRgb8(v) => (RasterPixelFormat::Rgb8, RasterPixels::Rgb8(v.into_raw())),
        DynamicImage::ImageRgba8(v) => {
            (RasterPixelFormat::Rgba8, RasterPixels::Rgba8(v.into_raw()))
        }
        DynamicImage::ImageLuma16(v) => (
            RasterPixelFormat::Gray16,
            RasterPixels::Gray16(v.into_raw()),
        ),
        DynamicImage::ImageLumaA16(v) => (
            RasterPixelFormat::GrayAlpha16,
            RasterPixels::GrayAlpha16(v.into_raw()),
        ),
        DynamicImage::ImageRgb16(v) => {
            (RasterPixelFormat::Rgb16, RasterPixels::Rgb16(v.into_raw()))
        }
        DynamicImage::ImageRgba16(v) => (
            RasterPixelFormat::Rgba16,
            RasterPixels::Rgba16(v.into_raw()),
        ),
        DynamicImage::ImageRgb32F(v) => (
            RasterPixelFormat::Rgb32F,
            RasterPixels::Rgb32F(v.into_raw()),
        ),
        DynamicImage::ImageRgba32F(v) => (
            RasterPixelFormat::Rgba32F,
            RasterPixels::Rgba32F(v.into_raw()),
        ),
        other => return Err(RasterError::UnsupportedPixelFormat(format!("{other:?}"))),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Luma, Rgb};

    fn encode_png(image: DynamicImage) -> Vec<u8> {
        let mut cursor = Cursor::new(Vec::new());
        image.write_to(&mut cursor, ImageFormat::Png).unwrap();
        cursor.into_inner()
    }

    #[test]
    fn decodes_rgb8_png_without_channel_or_orientation_changes() {
        let source =
            ImageBuffer::<Rgb<u8>, Vec<u8>>::from_raw(2, 1, vec![255, 0, 0, 0, 255, 17]).unwrap();
        let bytes = encode_png(DynamicImage::ImageRgb8(source));
        let raster = RasterImage::decode_bytes(&bytes, RasterDecodeLimits::default()).unwrap();

        assert_eq!((raster.width, raster.height), (2, 1));
        assert_eq!(raster.display_dimensions(), (2, 1));
        assert_eq!(raster.format, RasterFormat::Png);
        assert_eq!(raster.source_color_type, RasterSourceColorType::Rgb8);
        assert_eq!(raster.pixel_format, RasterPixelFormat::Rgb8);
        assert_eq!(raster.orientation, Orientation::Normal);
        assert_eq!(
            raster.pixels,
            RasterPixels::Rgb8(vec![255, 0, 0, 0, 255, 17])
        );
    }

    #[test]
    fn decodes_the_other_enabled_raster_formats() {
        let source = ImageBuffer::<Rgb<u8>, Vec<u8>>::from_raw(
            3,
            2,
            vec![
                32, 64, 96, 128, 160, 192, 224, 240, 16, 48, 80, 112, 144, 176, 208, 240, 8, 24,
            ],
        )
        .unwrap();
        for format in [ImageFormat::Jpeg, ImageFormat::Tiff, ImageFormat::WebP] {
            let mut cursor = Cursor::new(Vec::new());
            DynamicImage::ImageRgb8(source.clone())
                .write_to(&mut cursor, format)
                .unwrap();
            let raster =
                RasterImage::decode_bytes(&cursor.into_inner(), RasterDecodeLimits::default())
                    .unwrap();
            assert_eq!(raster.format, map_format(format).unwrap());
            assert_eq!((raster.width, raster.height), (3, 2));
            assert_eq!(raster.pixel_format, RasterPixelFormat::Rgb8);
        }
    }

    #[test]
    fn decodes_16_bit_grayscale_png_without_reducing_precision() {
        let source =
            ImageBuffer::<Luma<u16>, Vec<u16>>::from_raw(2, 1, vec![0x1234, 0xfedc]).unwrap();
        let bytes = encode_png(DynamicImage::ImageLuma16(source));
        let raster = RasterImage::decode_bytes(&bytes, RasterDecodeLimits::default()).unwrap();

        assert_eq!(raster.source_color_type, RasterSourceColorType::L16);
        assert_eq!(raster.pixel_format, RasterPixelFormat::Gray16);
        assert_eq!(raster.pixels, RasterPixels::Gray16(vec![0x1234, 0xfedc]));
    }

    #[cfg(feature = "icc-lcms2")]
    #[test]
    fn raster_to_linear_srgb_requires_explicit_unprofiled_policy() {
        let source = ImageBuffer::<Rgb<u8>, Vec<u8>>::from_raw(1, 1, vec![0, 128, 255]).unwrap();
        let bytes = encode_png(DynamicImage::ImageRgb8(source));
        let raster = RasterImage::decode_bytes(&bytes, RasterDecodeLimits::default()).unwrap();

        assert!(matches!(
            raster.to_linear_srgb(
                RasterUnprofiledPolicy::Reject,
                crate::icc::RenderingIntent::RelativeColorimetric,
            ),
            Err(RasterColorError::MissingIccProfile)
        ));
    }

    #[cfg(feature = "icc-lcms2")]
    #[test]
    fn raster_to_linear_srgb_decodes_transfer_curve_and_preserves_alpha() {
        let source =
            ImageBuffer::<image::Rgba<u8>, Vec<u8>>::from_raw(1, 1, vec![0, 128, 255, 64]).unwrap();
        let bytes = encode_png(DynamicImage::ImageRgba8(source));
        let raster = RasterImage::decode_bytes(&bytes, RasterDecodeLimits::default()).unwrap();

        let linear = raster
            .to_linear_srgb(
                RasterUnprofiledPolicy::AssumeSrgb,
                crate::icc::RenderingIntent::RelativeColorimetric,
            )
            .unwrap();
        assert_eq!((linear.width, linear.height), (1, 1));
        assert!((linear.pixels[0][0] - 0.0).abs() < 1e-5);
        assert!((linear.pixels[0][1] - 0.21586).abs() < 2e-4);
        assert!((linear.pixels[0][2] - 1.0).abs() < 1e-4);
        assert!((linear.pixels[0][3] - 64.0 / 255.0).abs() < 1e-6);
    }

    #[cfg(feature = "icc-lcms2")]
    #[test]
    fn raster_to_linear_srgb_uses_embedded_profile_and_preserves_hdr_headroom() {
        let context = lcms2::ThreadContext::new();
        let profile = lcms2::Profile::new_srgb_context(&context).icc().unwrap();
        let raster = RasterImage {
            width: 1,
            height: 1,
            format: RasterFormat::Png,
            source_color_type: RasterSourceColorType::Rgb8,
            pixel_format: RasterPixelFormat::Rgb8,
            orientation: Orientation::Normal,
            color_space: RasterColorSpace {
                primaries: "sRGB".into(),
                transfer: "sRGB".into(),
                matrix: "RGB".into(),
                range: "Full".into(),
            },
            icc_profile: Some(profile),
            exif: None,
            xmp: None,
            iptc: None,
            pixels: RasterPixels::Rgb8(vec![255, 128, 0]),
        };

        let linear = raster
            .to_linear_srgb(
                RasterUnprofiledPolicy::Reject,
                crate::icc::RenderingIntent::RelativeColorimetric,
            )
            .unwrap();
        assert!(linear.pixels[0][0] > 0.999);
        assert!((linear.pixels[0][1] - 0.21586).abs() < 2e-4);
        assert!(linear.pixels[0][2].abs() < 1e-5);
    }

    #[test]
    fn decode_limits_reject_oversized_images_before_pixel_allocation() {
        let source = ImageBuffer::<Rgb<u8>, Vec<u8>>::from_raw(2, 1, vec![1; 6]).unwrap();
        let bytes = encode_png(DynamicImage::ImageRgb8(source));
        let limits = RasterDecodeLimits {
            max_width: 1,
            ..RasterDecodeLimits::default()
        };
        assert!(matches!(
            RasterImage::decode_bytes(&bytes, limits),
            Err(RasterError::ImageDimensionsExceeded {
                width: 2,
                max_width: 1,
                ..
            })
        ));
    }

    #[test]
    fn rejects_invalid_bytes_and_invalid_limits() {
        assert!(matches!(
            RasterImage::decode_bytes(b"not an image", RasterDecodeLimits::default()),
            Err(RasterError::UnknownFormat)
        ));
        assert!(matches!(
            RasterImage::decode_bytes(
                b"not an image",
                RasterDecodeLimits {
                    max_width: 0,
                    ..RasterDecodeLimits::default()
                }
            ),
            Err(RasterError::InvalidLimits)
        ));
    }
}
