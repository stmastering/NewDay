//! Separate GPU transport contract for per-pixel RAW validity.
//!
//! Validity is deliberately independent of RGBA alpha. The first transport
//! representation is a tightly packed R32Float plane containing only 0.0 or
//! 1.0. Keeping the format explicit lets the backend upload/read it without
//! interpreting alpha or silently treating invalid RAW margins as image data.
//! Resident ownership and graph dispatch pairing are handled by the GPU
//! residency layer; callers must retain/release the returned descriptor there.

use crate::gpu::{
    GpuBackend, GpuBufferDescriptor, GpuBufferLayout, GpuError, GpuPixelFormat, GpuReadback,
};
use std::sync::Arc;

/// Immutable CPU representation of a pixel-validity plane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuValidityPlane {
    width: u32,
    height: u32,
    /// Tightly packed little-endian f32 values, each exactly 0.0 or 1.0.
    bytes: Arc<[u8]>,
}

impl GpuValidityPlane {
    /// Build a plane from one boolean per pixel in row-major order.
    pub fn from_bools(width: u32, height: u32, valid: &[bool]) -> Result<Self, GpuError> {
        let pixels = u64::from(width)
            .checked_mul(u64::from(height))
            .ok_or(GpuError::SizeOverflow)?;
        if width == 0 || height == 0 {
            return Err(GpuError::EmptyBuffer);
        }
        let count = usize::try_from(pixels).map_err(|_| GpuError::SizeOverflow)?;
        if valid.len() != count {
            return Err(GpuError::InvalidReadbackLength {
                expected: count,
                actual: valid.len(),
            });
        }
        let byte_count = count.checked_mul(4).ok_or(GpuError::SizeOverflow)?;
        let mut bytes = Vec::with_capacity(byte_count);
        for value in valid {
            bytes.extend_from_slice(&(if *value { 1.0_f32 } else { 0.0_f32 }).to_le_bytes());
        }
        Ok(Self {
            width,
            height,
            bytes: Arc::from(bytes),
        })
    }

    /// Build a plane from an existing tightly packed R32Float readback.
    /// Non-finite or non-binary values are rejected rather than normalized.
    pub fn from_readback(readback: &GpuReadback) -> Result<Self, GpuError> {
        if readback.layout.format != GpuPixelFormat::R32Float
            || readback.layout.bytes_per_row
                != u64::from(readback.layout.width)
                    .checked_mul(4)
                    .ok_or(GpuError::SizeOverflow)?
        {
            return Err(GpuError::Backend(
                "validity readback must use tightly packed R32Float rows".into(),
            ));
        }
        let expected = usize::try_from(readback.layout.tight_byte_len()?)
            .map_err(|_| GpuError::SizeOverflow)?;
        if readback.bytes.len() != expected || expected % 4 != 0 {
            return Err(GpuError::InvalidReadbackLength {
                expected,
                actual: readback.bytes.len(),
            });
        }
        for chunk in readback.bytes.as_chunks::<4>().0 {
            let value = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
            if value != 0.0 && value != 1.0 {
                return Err(GpuError::Backend(
                    "validity readback contains a value other than 0.0 or 1.0".into(),
                ));
            }
        }
        Ok(Self {
            width: readback.layout.width,
            height: readback.layout.height,
            bytes: Arc::clone(&readback.bytes),
        })
    }

    pub const fn width(&self) -> u32 {
        self.width
    }

    pub const fn height(&self) -> u32 {
        self.height
    }

    pub fn layout(&self) -> Result<GpuBufferLayout, GpuError> {
        GpuBufferLayout::tight(self.width, self.height, GpuPixelFormat::R32Float)
    }

    /// Return the immutable tightly packed transport payload.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub fn is_valid(&self, x: u32, y: u32) -> Option<bool> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let index = usize::try_from(u64::from(y) * u64::from(self.width) + u64::from(x)).ok()?;
        let offset = index.checked_mul(4)?;
        let bytes = self.bytes.get(offset..offset + 4)?;
        let value = f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        Some(value == 1.0)
    }

    /// Upload the plane as a separate GPU resource. The caller owns the
    /// descriptor and must register it with the matching device residency owner.
    pub fn upload(&self, backend: &dyn GpuBackend) -> Result<GpuBufferDescriptor, GpuError> {
        let layout = self.layout()?;
        backend
            .capabilities()
            .validate_storage_bytes(layout.byte_len()?)?;
        let descriptor = backend.upload(layout, &self.bytes)?;
        if descriptor.layout != layout
            || descriptor.adapter != backend.adapter_id()
            || descriptor.allocation_bytes < layout.byte_len()?
        {
            let _ = backend.release(descriptor.id);
            return Err(GpuError::Backend(
                "backend returned an invalid validity-plane descriptor".into(),
            ));
        }
        Ok(descriptor)
    }

    /// Read and validate a separate GPU validity resource.
    pub fn readback(
        backend: &dyn GpuBackend,
        descriptor: &GpuBufferDescriptor,
    ) -> Result<Self, GpuError> {
        let expected = GpuBufferLayout::tight(
            descriptor.layout.width,
            descriptor.layout.height,
            GpuPixelFormat::R32Float,
        )?;
        if descriptor.layout != expected {
            return Err(GpuError::Backend(
                "validity descriptor must use tightly packed R32Float rows".into(),
            ));
        }
        let readback = backend.readback(descriptor.id)?;
        if readback.layout != expected {
            return Err(GpuError::Backend(
                "validity readback layout does not match its descriptor".into(),
            ));
        }
        Self::from_readback(&readback)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_and_queries_row_major_validity_without_alpha() {
        let plane =
            GpuValidityPlane::from_bools(3, 2, &[true, false, true, false, true, false]).unwrap();
        assert_eq!(plane.layout().unwrap().format, GpuPixelFormat::R32Float);
        assert_eq!(plane.is_valid(0, 0), Some(true));
        assert_eq!(plane.is_valid(1, 0), Some(false));
        assert_eq!(plane.is_valid(1, 1), Some(true));
        assert_eq!(plane.is_valid(3, 1), None);
        assert_eq!(plane.bytes().len(), 3 * 2 * 4);
    }

    #[test]
    fn rejects_wrong_pixel_count_and_non_binary_readback() {
        assert!(GpuValidityPlane::from_bools(2, 2, &[true]).is_err());
        let layout = GpuBufferLayout::tight(1, 1, GpuPixelFormat::R32Float).unwrap();
        let readback = GpuReadback::new(layout, Arc::from(0.5_f32.to_le_bytes())).unwrap();
        assert!(GpuValidityPlane::from_readback(&readback).is_err());
    }
}
