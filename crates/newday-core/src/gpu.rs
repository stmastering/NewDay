//! Backend-neutral GPU execution contracts.
//!
//! This module deliberately avoids selecting an API or performing implicit
//! transfers. A concrete backend implements these interfaces and owns native
//! resources; this layer validates graph-facing layouts and limits.

use std::fmt;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AdapterId(pub u64);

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
            || self.max_storage_buffer_binding_size > self.max_buffer_size
        {
            return Err(GpuError::InvalidCapabilities);
        }
        Ok(())
    }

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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GpuBufferLayout {
    pub width: u32,
    pub height: u32,
    /// Row stride in bytes. Padding is allowed but must not be smaller than a row.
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
        self.byte_len_checked()?;
        Ok(())
    }

    fn byte_len_checked(&self) -> Result<u64, GpuError> {
        self.bytes_per_row
            .checked_mul(u64::from(self.height))
            .ok_or(GpuError::SizeOverflow)
    }

    /// Bytes reserved by the concrete allocation, including row padding.
    pub fn byte_len(&self) -> Result<u64, GpuError> {
        self.validate()?;
        self.byte_len_checked()
    }

    /// Bytes in a tightly packed readback payload, excluding GPU row padding.
    pub fn tight_byte_len(&self) -> Result<u64, GpuError> {
        self.validate()?;
        u64::from(self.width)
            .checked_mul(u64::from(self.height))
            .and_then(|pixels| pixels.checked_mul(self.format.bytes_per_pixel()))
            .ok_or(GpuError::SizeOverflow)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GpuBufferId(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GpuBufferDescriptor {
    pub id: GpuBufferId,
    pub adapter: AdapterId,
    pub layout: GpuBufferLayout,
    pub allocation_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuReadback {
    pub layout: GpuBufferLayout,
    /// Tightly packed immutable bytes, suitable for cache sharing.
    pub bytes: Arc<[u8]>,
}

impl GpuReadback {
    pub fn new(layout: GpuBufferLayout, bytes: Arc<[u8]>) -> Result<Self, GpuError> {
        layout.validate()?;
        let expected =
            usize::try_from(layout.tight_byte_len()?).map_err(|_| GpuError::SizeOverflow)?;
        if bytes.len() != expected {
            return Err(GpuError::InvalidReadbackLength {
                expected,
                actual: bytes.len(),
            });
        }
        Ok(Self { layout, bytes })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GpuSubmission {
    pub sequence: u64,
}

/// Backend-neutral compute operation identifiers. Concrete shaders are selected
/// by the backend, while the graph deals only in stable operation IDs and scalar
/// parameters.
/// A GPU kernel is selected by the operation contract; execution parameters are
/// resolved from a fingerprint-checked per-node snapshot in gpu_graph.
pub trait GpuGraphOperation: Send + Sync {
    fn operation_id(&self) -> &'static str;
    fn kernel(&self) -> GpuKernel;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GpuKernel {
    ExposureRgba32Float,
}

/// Parameters supported by the initial kernel set.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GpuKernelParameters {
    Exposure { stops: f32 },
}

impl GpuKernelParameters {
    pub fn kernel(self) -> GpuKernel {
        match self {
            Self::Exposure { .. } => GpuKernel::ExposureRgba32Float,
        }
    }

    pub fn validate(self) -> Result<(), GpuError> {
        match self {
            Self::Exposure { stops } if !stops.is_finite() => {
                Err(GpuError::Backend("exposure stops must be finite".into()))
            }
            Self::Exposure { stops } if !((2.0_f32).powf(stops)).is_finite() => {
                Err(GpuError::Backend("exposure multiplier overflow".into()))
            }
            Self::Exposure { .. } => Ok(()),
        }
    }
}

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
    DeviceLost(String),
    Backend(String),
}

impl fmt::Display for GpuError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for GpuError {}

/// The backend owns native buffers and must return errors after device loss.
pub trait GpuBackend: Send + Sync {
    fn adapter_id(&self) -> AdapterId;
    fn capabilities(&self) -> GpuCapabilities;
    /// Return a terminal device-loss error when this backend can detect one.
    ///
    /// Backends without asynchronous device-loss reporting may keep the default.
    /// Callers must not reuse resources from a backend after this returns Some.
    fn device_lost_error(&self) -> Option<GpuError> {
        None
    }
    fn allocate(&self, layout: GpuBufferLayout) -> Result<GpuBufferDescriptor, GpuError>;
    fn release(&self, buffer: GpuBufferId) -> Result<(), GpuError>;
    fn upload(
        &self,
        layout: GpuBufferLayout,
        bytes: &[u8],
    ) -> Result<GpuBufferDescriptor, GpuError>;
    fn readback(&self, buffer: GpuBufferId) -> Result<GpuReadback, GpuError>;
    /// Dispatch a backend-supported kernel against an existing device buffer.
    /// The buffer is modified in place; no host transfer is implied.
    fn dispatch(
        &self,
        buffer: GpuBufferId,
        parameters: GpuKernelParameters,
    ) -> Result<GpuSubmission, GpuError>;
    /// Dispatch a kernel from an immutable input into a distinct output resource.
    /// This is the default graph execution contract; it preserves fan-out inputs.
    fn dispatch_into(
        &self,
        input: GpuBufferId,
        output: GpuBufferId,
        parameters: GpuKernelParameters,
    ) -> Result<GpuSubmission, GpuError>;
    fn synchronize(&self, submission: GpuSubmission) -> Result<(), GpuError>;

    /// Drive one non-blocking device poll. Backends without callback-based
    /// completion may leave the default empty; their completion query can use
    /// the blocking synchronization fallback below.
    fn poll_device(&self) -> Result<(), GpuError> {
        Ok(())
    }

    /// Check whether an accepted submission is safe to retire.
    ///
    /// The default is deliberately conservative and waits synchronously. A
    /// native backend with completion callbacks should override this method
    /// with a non-blocking completion watermark check.
    fn is_submission_complete(&self, submission: GpuSubmission) -> Result<bool, GpuError> {
        self.synchronize(submission)?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn capabilities() -> GpuCapabilities {
        GpuCapabilities {
            max_buffer_size: 1 << 30,
            max_storage_buffer_binding_size: 1 << 28,
            max_workgroups_per_dimension: 65_535,
            supports_f32_storage: true,
        }
    }

    #[test]
    fn validates_tight_and_padded_float_layouts() {
        let tight = GpuBufferLayout::tight(128, 64, GpuPixelFormat::Rgba32Float).unwrap();
        assert_eq!(tight.byte_len().unwrap(), 128 * 64 * 16);
        let padded = GpuBufferLayout {
            width: 10,
            height: 4,
            bytes_per_row: 256,
            format: GpuPixelFormat::Rgba32Float,
        };
        assert_eq!(padded.byte_len().unwrap(), 1024);
        assert_eq!(padded.tight_byte_len().unwrap(), 640);
    }

    #[test]
    fn rejects_empty_or_undersized_layouts() {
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
    fn enforces_storage_binding_limit() {
        capabilities().validate_storage_bytes(1024).unwrap();
        assert!(matches!(
            capabilities().validate_storage_bytes(1 << 29),
            Err(GpuError::BufferTooLarge { .. })
        ));
        assert_eq!(
            capabilities().validate_storage_bytes(0),
            Err(GpuError::EmptyBuffer)
        );
    }

    #[test]
    fn readback_requires_exact_tight_payload_size() {
        let layout = GpuBufferLayout::tight(2, 2, GpuPixelFormat::R32Float).unwrap();
        assert!(matches!(
            GpuReadback::new(layout, Arc::from([0_u8; 15])),
            Err(GpuError::InvalidReadbackLength {
                expected: 16,
                actual: 15
            })
        ));
    }
}
