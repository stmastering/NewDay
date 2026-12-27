//! CPU/GPU execution selection for packed scene-linear RGBA32F images.

use std::{fmt, sync::Arc};

use crate::{
    engine::{EngineError, LinearRgbImage},
    gpu::{
        AdapterId, GpuBackend, GpuBufferLayout, GpuError, GpuKernelParameters, GpuPixelFormat,
        GpuSubmission,
    },
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecutionPreference {
    Cpu,
    Gpu,
    Auto,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecutionDevice {
    Cpu,
    Gpu(AdapterId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExecutionReport {
    pub device: ExecutionDevice,
    pub submission: Option<GpuSubmission>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExecutionError {
    Cpu(EngineError),
    Gpu(GpuError),
    GpuUnavailable,
    InvalidRgbaBuffer { expected: usize, actual: usize },
    UnsupportedGpuCapabilities,
}

impl fmt::Display for ExecutionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for ExecutionError {}
impl From<EngineError> for ExecutionError {
    fn from(value: EngineError) -> Self {
        Self::Cpu(value)
    }
}
impl From<GpuError> for ExecutionError {
    fn from(value: GpuError) -> Self {
        Self::Gpu(value)
    }
}

/// Executes image operations against CPU or an optional GPU backend.
/// GPU transfers are explicit and host pixels are committed only after a validated readback.
pub struct ImageExecutor {
    gpu: Option<Arc<dyn GpuBackend>>,
}

impl ImageExecutor {
    pub fn cpu_only() -> Self {
        Self { gpu: None }
    }
    pub fn with_gpu(gpu: Arc<dyn GpuBackend>) -> Self {
        Self { gpu: Some(gpu) }
    }
    pub fn has_gpu(&self) -> bool {
        self.gpu.is_some()
    }

    pub fn apply_exposure_rgba32f(
        &self,
        width: u32,
        height: u32,
        pixels: &mut [[f32; 4]],
        stops: f32,
        preference: ExecutionPreference,
    ) -> Result<ExecutionReport, ExecutionError> {
        let expected = checked_pixel_count(width, height)?;
        if pixels.len() != expected {
            return Err(ExecutionError::InvalidRgbaBuffer {
                expected,
                actual: pixels.len(),
            });
        }
        match preference {
            ExecutionPreference::Cpu => self.apply_cpu(width, height, pixels, stops),
            ExecutionPreference::Gpu => {
                let gpu = self.gpu.as_ref().ok_or(ExecutionError::GpuUnavailable)?;
                self.apply_gpu(gpu.as_ref(), width, height, pixels, stops)
            }
            ExecutionPreference::Auto => {
                if let Some(gpu) = self.gpu.as_ref() {
                    if gpu.capabilities().supports_f32_storage {
                        return self.apply_gpu(gpu.as_ref(), width, height, pixels, stops);
                    }
                }
                self.apply_cpu(width, height, pixels, stops)
            }
        }
    }

    fn apply_cpu(
        &self,
        width: u32,
        height: u32,
        pixels: &mut [[f32; 4]],
        stops: f32,
    ) -> Result<ExecutionReport, ExecutionError> {
        let rgb = pixels.iter().map(|p| [p[0], p[1], p[2]]).collect();
        let mut image = LinearRgbImage::new(width, height, rgb)?;
        image.apply_exposure(stops)?;
        for (destination, source) in pixels.iter_mut().zip(image.pixels()) {
            destination[..3].copy_from_slice(source);
        }
        Ok(ExecutionReport {
            device: ExecutionDevice::Cpu,
            submission: None,
        })
    }

    fn apply_gpu(
        &self,
        gpu: &dyn GpuBackend,
        width: u32,
        height: u32,
        pixels: &mut [[f32; 4]],
        stops: f32,
    ) -> Result<ExecutionReport, ExecutionError> {
        let parameters = GpuKernelParameters::Exposure { stops };
        parameters.validate()?;
        let multiplier = 2.0_f32.powf(stops);
        for (index, pixel) in pixels.iter().enumerate() {
            for (channel, value) in pixel.iter().enumerate() {
                if !value.is_finite() || (channel < 3 && !(value * multiplier).is_finite()) {
                    return Err(ExecutionError::Cpu(EngineError::NonFiniteSample {
                        index,
                        channel,
                    }));
                }
            }
        }

        let layout = GpuBufferLayout::tight(width, height, GpuPixelFormat::Rgba32Float)?;
        let byte_count = usize::try_from(layout.tight_byte_len()?)
            .map_err(|_| ExecutionError::Gpu(GpuError::SizeOverflow))?;
        let mut input = Vec::with_capacity(byte_count);
        for pixel in pixels.iter() {
            for value in pixel {
                input.extend_from_slice(&value.to_le_bytes());
            }
        }

        let descriptor = gpu.upload(layout, &input)?;
        let execution = (|| {
            let submission = gpu.dispatch(descriptor.id, parameters)?;
            gpu.synchronize(submission)?;
            let readback = gpu.readback(descriptor.id)?;
            if readback.layout != layout {
                return Err(ExecutionError::Gpu(GpuError::Backend(
                    "GPU readback layout mismatch".into(),
                )));
            }
            if readback.bytes.len() != byte_count {
                return Err(ExecutionError::Gpu(GpuError::InvalidReadbackLength {
                    expected: byte_count,
                    actual: readback.bytes.len(),
                }));
            }
            let mut output = Vec::with_capacity(pixels.len());
            let (chunks, remainder) = readback.bytes.as_chunks::<16>();
            if !remainder.is_empty() {
                return Err(ExecutionError::Gpu(GpuError::InvalidReadbackLength {
                    expected: byte_count,
                    actual: byte_count - remainder.len(),
                }));
            }
            for (index, chunk) in chunks.iter().enumerate() {
                let mut pixel = [0.0_f32; 4];
                for (channel, sample) in pixel.iter_mut().enumerate() {
                    let offset = channel * 4;
                    let bytes: [u8; 4] = chunk[offset..offset + 4]
                        .try_into()
                        .expect("four-byte channel");
                    *sample = f32::from_le_bytes(bytes);
                    if !sample.is_finite() {
                        return Err(ExecutionError::Cpu(EngineError::NonFiniteSample {
                            index,
                            channel,
                        }));
                    }
                }
                output.push(pixel);
            }
            Ok((submission, output))
        })();
        let release_result = gpu.release(descriptor.id);
        let (submission, output) = match execution {
            Ok(value) => value,
            Err(error) => {
                let _ = release_result;
                return Err(error);
            }
        };
        release_result?;
        pixels.copy_from_slice(&output);
        Ok(ExecutionReport {
            device: ExecutionDevice::Gpu(gpu.adapter_id()),
            submission: Some(submission),
        })
    }
}

fn checked_pixel_count(width: u32, height: u32) -> Result<usize, ExecutionError> {
    if width == 0 || height == 0 {
        return Err(ExecutionError::Cpu(EngineError::EmptyImage));
    }
    let count = u64::from(width)
        .checked_mul(u64::from(height))
        .ok_or(ExecutionError::Gpu(GpuError::SizeOverflow))?;
    usize::try_from(count).map_err(|_| ExecutionError::Gpu(GpuError::SizeOverflow))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cpu_path_preserves_alpha_and_scene_linear_hdr_values() {
        let executor = ImageExecutor::cpu_only();
        let mut pixels = [[0.18, 0.5, 2.0, 0.25], [-0.25, 1.25, 4.0, 0.75]];
        let report = executor
            .apply_exposure_rgba32f(2, 1, &mut pixels, 1.0, ExecutionPreference::Auto)
            .unwrap();
        assert_eq!(report.device, ExecutionDevice::Cpu);
        assert_eq!(pixels, [[0.36, 1.0, 4.0, 0.25], [-0.5, 2.5, 8.0, 0.75]]);
    }
    #[test]
    fn forced_gpu_without_backend_fails_without_mutating_pixels() {
        let executor = ImageExecutor::cpu_only();
        let mut pixels = [[0.2, 0.3, 0.4, 0.5]];
        let original = pixels;
        assert_eq!(
            executor.apply_exposure_rgba32f(1, 1, &mut pixels, 1.0, ExecutionPreference::Gpu),
            Err(ExecutionError::GpuUnavailable)
        );
        assert_eq!(pixels, original);
    }
    #[test]
    fn invalid_dimensions_and_samples_are_transactional() {
        let executor = ImageExecutor::cpu_only();
        let mut pixels = [[f32::NAN, 1.0, 2.0, 1.0]];
        let original = pixels;
        assert!(executor
            .apply_exposure_rgba32f(1, 1, &mut pixels, 1.0, ExecutionPreference::Cpu)
            .is_err());
        assert_eq!(pixels[0][0].to_bits(), original[0][0].to_bits());
        assert_eq!(pixels[0][1..], original[0][1..]);
        assert!(executor
            .apply_exposure_rgba32f(2, 1, &mut pixels, 1.0, ExecutionPreference::Cpu)
            .is_err());
        assert_eq!(pixels[0][0].to_bits(), original[0][0].to_bits());
        assert_eq!(pixels[0][1..], original[0][1..]);
    }
}

#[cfg(all(test, feature = "gpu-wgpu"))]
mod wgpu_tests {
    use super::*;
    use crate::gpu_wgpu::WgpuBackend;
    #[test]
    fn gpu_executor_matches_cpu_reference_and_preserves_alpha() {
        let gpu = match WgpuBackend::request(true) {
            Ok(gpu) => gpu,
            Err(GpuError::AdapterUnavailable) => return,
            Err(error) => panic!("failed to initialize fallback GPU: {error}"),
        };
        let executor = ImageExecutor::with_gpu(gpu);
        let mut pixels = [
            [0.18, 0.5, 2.0, 0.25],
            [-0.25, 1.25, 4.0, 0.75],
            [0.0, 0.1, 16.0, 0.5],
            [0.75, 0.33, 1.5, 1.0],
        ];
        let expected = [
            [0.36, 1.0, 4.0, 0.25],
            [-0.5, 2.5, 8.0, 0.75],
            [0.0, 0.2, 32.0, 0.5],
            [1.5, 0.66, 3.0, 1.0],
        ];
        let report = executor
            .apply_exposure_rgba32f(2, 2, &mut pixels, 1.0, ExecutionPreference::Gpu)
            .unwrap();
        assert!(matches!(report.device, ExecutionDevice::Gpu(_)));
        for (actual, expected) in pixels.iter().zip(expected) {
            for channel in 0..4 {
                assert!((actual[channel] - expected[channel]).abs() < 1e-5);
            }
        }
    }
}
