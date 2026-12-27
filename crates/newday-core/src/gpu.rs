//! Backend-neutral GPU execution contracts.
//!
//! This module does not select a graphics API or perform implicit uploads. A
//! concrete backend (currently planned around wgpu) implements these interfaces.
//! Keeping device limits, buffer ownership and execution results explicit lets
//! the graph remain testable without a physical GPU.

use std::fmt;
use std::sync::Arc;

/// Stable identity for one logical GPU adapter. It is not a native API handle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AdapterId(pub u64);

/// Execution capabilities reported by a concrete adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GpuCapabilities {
    pub max_buffer_size: u64,
    pub max_storage_buffer_binding_size: u64,
    pub max_workgroups_per_dimension: u32,
    pub supports_f32_storage: bool,
}

impl GpuCapabilities {
    pub fn validate(&self) -> Result<(), GpuError> {
        if self.max_buffer_size == 0
            || self.max_storage_buffer_binding_size == 0
            || self.max_workgroups_per_dimension == 0
        {
            return Err(GpuError::InvalidCapabilities);
        }
        if self.max_storage_buffer_binding_size > self.max_buffer_size {
            return Err(GpuError::InvalidCapabilities);
        }
        Ok(())
    }

    /// Check a storage allocation against both the binding and whole-buffer limits.
    pub fn validate_storage_bytes(&self, bytes: u64) -> Result<(), GpuError> {
        self.validate()?;
        if bytes == 0 {
            return Err(GpuError::EmptyBuffer);
        }
        if bytes > self.max_buffer_size || bytes > self.max_storage_buffer_binding_size {
            return Err(GpuError::BufferTooLarge {
                requested: bytes,
                max_buffer: self.max_buffer_size,
                max_storage_binding: self.max_storage_buffer_binding_size,
            });
        }
        Ok(())
    }
}

/// Pixel layout for graph-facing GPU buffers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GpuPixelFormat {
    R32Float,
    Rg32Float,
    Rgba32Float,
}

impl GpuPixelFormat {
    pub const fn bytes_per_pixel(self) -> u64 {
        match self {
            Self::R32Float => 4,
            Self::Rg32Float => 8,
            Self::Rgba32Float => 16,
        }
    }

    pub const fn channels(self) -> u8 {
        match self {
            Self::R32Float => 1,
            Self::Rg32Float => 2,
            Self::Rgba32Float => 4,
        }
    }
}

/// Explicit dimensions and stride for a GPU-resident tile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GpuBufferLayout {
    pub width: u32,
    pub height: u32,
    /// Row stride in bytes. Padding is allowed; undersized strides are rejected.
    pub bytes_per_row: u64,
    pub format: GpuPixelFormat,
}

impl GpuBufferLayout {
    pub fn tight(width: u32, height: u32, format: GpuPixelFormat) -> Result<Self, GpuError> {
        let bytes_per_row = u64::from(width)
            .checked_mul(format.bytes_per_pixel())
            .ok_or(GpuError::SizeOverflow)?;
        let layout = Self {
            width,
            height,
            bytes_per_row,
            format,
        };
        layout.validate()?;
        Ok(layout)
    }

    pub fn validate(&self) -> Result<(), GpuError> {
        if self.width == 0 || self.height == 0 {
            return Err(GpuError::EmptyBuffer);
        }
        let minimum = u64::from(self.width)
            .checked_mul(self.format.bytes_per_pixel())
            .ok_or(GpuError::SizeOverflow)?;
        if self.bytes_per_row < minimum {
            return Err(GpuError::InvalidRowStride {
                minimum,
                actual: self.bytes_per_row,
            });
        }
        self.bytes_per_row
            .checked_mul(u64::from(self.height))
            .ok_or(GpuError::SizeOverflow)?;
        Ok(())
    }

    pub fn byte_len(&self) -> Result<u64, GpuError> {
        self.validate()?;
        self.bytes_per_row
            .checked_mul(u64::from(self.height))
            .ok_or(GpuError::SizeOverflow)
    }

    pub fn tight_byte_len(&self) -> Result<u64, GpuError> {
        self.validate()?;
        u64::from(self.width)
            .checked_mul(u64::from(self.height))
            .and_then(|pixels| pixels.checked_mul(self.format.bytes_per_pixel()))
            .ok_or(GpuError::SizeOverflow)
    }
}

/// Logical ownership handle. The concrete backend owns the actual GPU resource.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GpuBufferId(pub u64);

/// Metadata for a live allocation tracked by the backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GpuBufferDescriptor {
    pub id: GpuBufferId,
    pub adapter: AdapterId,
    pub layout: GpuBufferLayout,
    pub allocation_bytes: u64,
}

/// Immutable CPU-side readback. The Arc makes cache entries and callers share
/// ownership without copying the returned bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuReadback {
    pub layout: GpuBufferLayout,
    pub bytes: Arc<[u8]>,
}

impl GpuReadback {
    pub fn new(layout: GpuBufferLayout, bytes: Arc<[u8]>) -> Result<Self, GpuError> {
        layout.validate()?;
        let expected = usize::try_from(layout.tight_byte_len()?)
            .map_err(|_| GpuError::SizeOverflow)?;
        if bytes.len() != expected {
            return Err(GpuError::InvalidReadbackLength {
                expected,
                actual: bytes.len(),
            });
        }
        Ok(Self { layout, bytes })
    }
}

/// Failures are explicit so callers can fall back to the CPU backend deliberately.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GpuError {
    InvalidCapabilities,
    EmptyBuffer,
    SizeOverflow,
    BufferTooLarge {
        requested: u64,
        max_buffer: u64,
        max_storage_binding: u64,
    },
    InvalidRowStride {
        minimum: u64,
        actual: u64,
    },
    InvalidReadbackLength {
        expected: usize,
        actual: usize,
    },
    AdapterUnavailable,
    DeviceRequestFailed(String),
    Backend(String),
}

impl fmt::Display for GpuError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for GpuError {}

/// Result of a submitted GPU operation. A concrete backend maps its own fence,
/// command submission and validation errors into this stable contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GpuSubmission {
    pub sequence: u64,
}

/// Backend contract used by graph execution. Implementations must not expose
/// resources after their owning device has been lost; outstanding operations
/// should complete with an error instead.
pub trait GpuBackend: Send + Sync {
    fn adapter_id(&self) -> AdapterId;
    fn capabilities(&self) -> GpuCapabilities;
    fn allocate(&self, layout: GpuBufferLayout) -> Result<GpuBufferDescriptor, GpuError>;
    fn release(&self, buffer: GpuBufferId) -> Result<(), GpuError>;
    fn upload(
        &self,
        layout: GpuBufferLayout,
        bytes: &[u8],
    ) -> Result<GpuBufferDescriptor, GpuError>;
    fn readback(&self, buffer: GpuBufferId) -> Result<GpuReadback, GpuError>;
    fn synchronize(&self, submission: GpuSubmission) -> Result<(), GpuError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caps() -> GpuCapabilities {
        GpuCapabilities {
            max_buffer_size: 1 << 30,
            max_storage_buffer_binding_size: 1 << 28,
            max_workgroups_per_dimension: 65_535,
            supports_f32_storage: true,
        }
    }

    #[test]
    fn layout_calculates_float_tile_sizes() {
        let layout = GpuBufferLayout::tight(128, 64, GpuPixelFormat::Rgba32Float).unwrap();
        assert_eq!(layout.bytes_per_row, 128 * 16);
        assert_eq!(layout.byte_len().unwrap(), 128 * 64 * 16);
        assert_eq!(layout.tight_byte_len().unwrap(), layout.byte_len().unwrap());
    }

    #[test]
    fn padded_rows_are_allowed_but_included_in_allocation_size() {
        let layout = GpuBufferLayout {
            width: 10,
            height: 4,
            bytes_per_row: 256,
            format: GpuPixelFormat::Rgba32Float,
        };
        assert_eq!(layout.byte_len().unwrap(), 1024);
        assert_eq!(layout.tight_byte_len().unwrap(), 640);
    }

    #[test]
    fn rejects_invalid_dimensions_and_stride() {
        assert_eq!(
            GpuBufferLayout::tight(0, 4, GpuPixelFormat::R32Float).err(),
            Some(GpuError::EmptyBuffer)
        );
        let invalid = GpuBufferLayout {
            width: 10,
            height: 2,
            bytes_per_row: 39,
            format: GpuPixelFormat::Rgba32Float,
        };
        assert!(matches!(
            invalid.validate(),
            Err(GpuError::InvalidRowStride { .. })
        ));
    }

    #[test]
    fn validates_storage_allocation_against_binding_limits() {
        caps().validate_storage_bytes(1024).unwrap();
        assert!(matches!(
            caps().validate_storage_bytes(1 << 29),
            Err(GpuError::BufferTooLarge { .. })
        ));
        assert_eq!(caps().validate_storage_bytes(0), Err(GpuError::EmptyBuffer));
    }

    #[test]
    fn rejects_readback_with_mismatched_byte_count() {
        let layout = GpuBufferLayout::tight(2, 2, GpuPixelFormat::R32Float).unwrap();
        assert!(matches!(
            GpuReadback::new(layout, Arc::from([0_u8; 15])),
            Err(GpuError::InvalidReadbackLength { expected: 16, actual: 15 })
        ));
    }
}
