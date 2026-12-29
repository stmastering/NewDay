//! CPU/GPU execution selection for packed scene-linear RGBA32F images.

use std::{fmt, sync::Arc};

use crate::{
    engine::{EngineError, LinearRgbImage},
    gpu::{
        AdapterId, GpuBackend, GpuBufferLayout, GpuError, GpuKernelParameters, GpuPixelFormat,
        GpuSubmission,
    },
    gpu_allocation_budget::{GpuAllocationBudget, GpuAllocationKind, GpuResourceCharge},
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
    UnsupportedGpuCapabilities,
    InvalidRgbaBuffer { expected: usize, actual: usize },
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

/// Executes a small initial set of scene-linear operations on CPU or a GPU backend.
/// GPU transfers are explicit; host pixels change only after a validated readback.
pub struct ImageExecutor {
    gpu: Option<Arc<dyn GpuBackend>>,
    allocation_budget: Option<Arc<GpuAllocationBudget>>,
}

impl ImageExecutor {
    pub fn cpu_only() -> Self {
        Self {
            gpu: None,
            allocation_budget: None,
        }
    }

    pub fn with_gpu(gpu: Arc<dyn GpuBackend>) -> Self {
        Self {
            gpu: Some(gpu),
            allocation_budget: Some(Arc::new(GpuAllocationBudget::new(u64::MAX))),
        }
    }

    /// Use an explicit per-backend memory ceiling for temporary GPU buffers.
    pub fn with_gpu_and_budget(gpu: Arc<dyn GpuBackend>, budget: Arc<GpuAllocationBudget>) -> Self {
        Self {
            gpu: Some(gpu),
            allocation_budget: Some(budget),
        }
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

        let layout = GpuBufferLayout::tight(width, height, GpuPixelFormat::Rgba32Float)?;
        match preference {
            ExecutionPreference::Cpu => self.apply_cpu(width, height, pixels, stops),
            ExecutionPreference::Gpu => {
                let gpu = self.gpu.as_ref().ok_or(ExecutionError::GpuUnavailable)?;
                ensure_gpu_supported(gpu.as_ref(), layout)?;
                self.apply_gpu(gpu.as_ref(), layout, pixels, stops)
            }
            ExecutionPreference::Auto => {
                if let Some(gpu) = self.gpu.as_ref() {
                    if ensure_gpu_supported(gpu.as_ref(), layout).is_ok() {
                        return self.apply_gpu(gpu.as_ref(), layout, pixels, stops);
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
        layout: GpuBufferLayout,
        pixels: &mut [[f32; 4]],
        stops: f32,
    ) -> Result<ExecutionReport, ExecutionError> {
        let parameters = GpuKernelParameters::Exposure { stops };
        parameters.validate()?;
        let multiplier = 2.0_f32.powf(stops);
        validate_rgba_pixels(pixels, multiplier)?;

        let byte_count = usize::try_from(layout.tight_byte_len()?)
            .map_err(|_| ExecutionError::Gpu(GpuError::SizeOverflow))?;
        let mut input = Vec::with_capacity(byte_count);
        for pixel in pixels.iter() {
            for value in pixel {
                input.extend_from_slice(&value.to_le_bytes());
            }
        }

        let mut reservation = self
            .allocation_budget
            .as_ref()
            .ok_or(ExecutionError::GpuUnavailable)?
            .reserve_layout(layout, GpuAllocationKind::Upload)
            .map_err(|error| {
                ExecutionError::Gpu(GpuError::Backend(format!(
                    "GPU allocation admission failed: {error}"
                )))
            })?;
        let descriptor = gpu.upload(layout, &input)?;
        if descriptor.layout != layout
            || descriptor.adapter != gpu.adapter_id()
            || descriptor.allocation_bytes < layout.byte_len()?
        {
            if gpu.release(descriptor.id).is_err() {
                drop(reservation.into_resource_charge());
            }
            return Err(ExecutionError::Gpu(GpuError::Backend(
                "GPU upload descriptor mismatch".into(),
            )));
        }
        if let Err(error) = reservation.reconcile_descriptor(&descriptor) {
            if gpu.release(descriptor.id).is_err() {
                drop(reservation.into_resource_charge());
            }
            return Err(ExecutionError::Gpu(GpuError::Backend(format!(
                "GPU descriptor rejected: {error}"
            ))));
        }
        let resource = GpuBufferGuard::new(gpu, descriptor.id, reservation.into_resource_charge());
        let (submission, output) = {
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

            let (chunks, remainder) = readback.bytes.as_chunks::<16>();
            if !remainder.is_empty() || chunks.len() != pixels.len() {
                return Err(ExecutionError::Gpu(GpuError::InvalidReadbackLength {
                    expected: byte_count,
                    actual: chunks.len() * 16 + remainder.len(),
                }));
            }
            let mut output = Vec::with_capacity(pixels.len());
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
            (submission, output)
        };

        resource.release()?;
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

fn ensure_gpu_supported(
    gpu: &dyn GpuBackend,
    layout: GpuBufferLayout,
) -> Result<(), ExecutionError> {
    let capabilities = gpu.capabilities();
    if !capabilities.supports_f32_storage {
        return Err(ExecutionError::UnsupportedGpuCapabilities);
    }
    let storage_bytes = layout.tight_byte_len()?;
    if storage_bytes > capabilities.max_buffer_size
        || storage_bytes > capabilities.max_storage_buffer_binding_size
    {
        return Err(ExecutionError::UnsupportedGpuCapabilities);
    }
    let workgroups_x = layout
        .width
        .div_ceil(64)
        .max(1)
        .min(capabilities.max_workgroups_per_dimension);
    let pixels_per_dispatch_row = workgroups_x
        .checked_mul(64)
        .ok_or(ExecutionError::Gpu(GpuError::SizeOverflow))?;
    let pixel_count = layout
        .width
        .checked_mul(layout.height)
        .ok_or(ExecutionError::Gpu(GpuError::SizeOverflow))?;
    let workgroups_y = pixel_count.div_ceil(pixels_per_dispatch_row);
    if workgroups_y > capabilities.max_workgroups_per_dimension {
        return Err(ExecutionError::UnsupportedGpuCapabilities);
    }
    Ok(())
}

fn validate_rgba_pixels(pixels: &[[f32; 4]], multiplier: f32) -> Result<(), ExecutionError> {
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
    Ok(())
}

struct GpuBufferGuard<'a> {
    backend: &'a dyn GpuBackend,
    id: crate::gpu::GpuBufferId,
    released: bool,
    charge: Option<GpuResourceCharge>,
}

impl<'a> GpuBufferGuard<'a> {
    fn new(
        backend: &'a dyn GpuBackend,
        id: crate::gpu::GpuBufferId,
        charge: GpuResourceCharge,
    ) -> Self {
        Self {
            backend,
            id,
            released: false,
            charge: Some(charge),
        }
    }

    fn release(mut self) -> Result<(), GpuError> {
        self.backend.release(self.id)?;
        self.released = true;
        if let Some(charge) = self.charge.take() {
            charge.release();
        }
        Ok(())
    }
}

impl Drop for GpuBufferGuard<'_> {
    fn drop(&mut self) {
        if !self.released && self.backend.release(self.id).is_ok() {
            self.released = true;
            if let Some(charge) = self.charge.take() {
                charge.release();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::{GpuBufferDescriptor, GpuBufferId, GpuCapabilities, GpuReadback};
    use std::{
        collections::BTreeMap,
        sync::{Arc, Mutex},
    };

    struct MockGpu {
        buffers: Mutex<BTreeMap<GpuBufferId, (GpuBufferLayout, Vec<u8>)>>,
        next_id: Mutex<u64>,
        fail_at: Mutex<Option<&'static str>>,
        supports_f32_storage: bool,
        max_storage: u64,
        max_workgroups: u32,
        releases: Mutex<usize>,
    }

    impl MockGpu {
        fn new(supports_f32_storage: bool, max_storage: u64, max_workgroups: u32) -> Arc<Self> {
            Arc::new(Self {
                buffers: Mutex::new(BTreeMap::new()),
                next_id: Mutex::new(0),
                fail_at: Mutex::new(None),
                supports_f32_storage,
                max_storage,
                max_workgroups,
                releases: Mutex::new(0),
            })
        }

        fn fail_on(&self, point: &'static str) {
            *self.fail_at.lock().unwrap() = Some(point);
        }

        fn should_fail(&self, point: &'static str) -> bool {
            *self.fail_at.lock().unwrap() == Some(point)
        }
    }

    impl GpuBackend for MockGpu {
        fn adapter_id(&self) -> AdapterId {
            AdapterId(7)
        }
        fn capabilities(&self) -> GpuCapabilities {
            GpuCapabilities {
                max_buffer_size: 4096,
                max_storage_buffer_binding_size: self.max_storage.max(1),
                max_workgroups_per_dimension: self.max_workgroups,
                supports_f32_storage: self.supports_f32_storage,
            }
        }
        fn allocate(&self, layout: GpuBufferLayout) -> Result<GpuBufferDescriptor, GpuError> {
            self.upload(layout, &vec![0; layout.tight_byte_len()? as usize])
        }
        fn release(&self, id: GpuBufferId) -> Result<(), GpuError> {
            *self.releases.lock().unwrap() += 1;
            self.buffers.lock().unwrap().remove(&id);
            Ok(())
        }
        fn upload(
            &self,
            layout: GpuBufferLayout,
            bytes: &[u8],
        ) -> Result<GpuBufferDescriptor, GpuError> {
            if self.should_fail("upload") {
                return Err(GpuError::Backend("upload failed".into()));
            }
            let expected =
                usize::try_from(layout.tight_byte_len()?).map_err(|_| GpuError::SizeOverflow)?;
            if bytes.len() != expected {
                return Err(GpuError::InvalidReadbackLength {
                    expected,
                    actual: bytes.len(),
                });
            }
            let mut next = self.next_id.lock().unwrap();
            let id = GpuBufferId(*next + 1);
            *next += 1;
            self.buffers
                .lock()
                .unwrap()
                .insert(id, (layout, bytes.to_vec()));
            Ok(GpuBufferDescriptor {
                id,
                adapter: self.adapter_id(),
                layout,
                allocation_bytes: expected as u64,
            })
        }
        fn readback(&self, id: GpuBufferId) -> Result<GpuReadback, GpuError> {
            if self.should_fail("readback") {
                return Err(GpuError::Backend("readback failed".into()));
            }
            let buffers = self.buffers.lock().unwrap();
            let (layout, bytes) = buffers
                .get(&id)
                .ok_or_else(|| GpuError::Backend("unknown buffer".into()))?;
            GpuReadback::new(*layout, Arc::from(bytes.clone()))
        }
        fn dispatch(
            &self,
            id: GpuBufferId,
            parameters: GpuKernelParameters,
        ) -> Result<GpuSubmission, GpuError> {
            if self.should_fail("dispatch") {
                return Err(GpuError::Backend("dispatch failed".into()));
            }
            parameters.validate()?;
            let multiplier = match parameters {
                GpuKernelParameters::Exposure { stops } => 2.0_f32.powf(stops),
            };
            let mut buffers = self.buffers.lock().unwrap();
            let (_, bytes) = buffers
                .get_mut(&id)
                .ok_or_else(|| GpuError::Backend("unknown buffer".into()))?;
            let (chunks, remainder) = bytes.as_chunks_mut::<16>();
            assert!(
                remainder.is_empty(),
                "RGBA32F byte payload must be tightly packed"
            );
            for chunk in chunks {
                for channel in 0..3 {
                    let offset = channel * 4;
                    let value = f32::from_le_bytes(chunk[offset..offset + 4].try_into().unwrap())
                        * multiplier;
                    chunk[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
                }
            }
            Ok(GpuSubmission { sequence: 1 })
        }
        fn dispatch_into(
            &self,
            input: GpuBufferId,
            output: GpuBufferId,
            parameters: GpuKernelParameters,
        ) -> Result<GpuSubmission, GpuError> {
            parameters.validate()?;
            if self.should_fail("dispatch_into") {
                return Err(GpuError::Backend("dispatch into failed".into()));
            }
            if input == output {
                return Err(GpuError::Backend("distinct buffers required".into()));
            }
            let multiplier = match parameters {
                GpuKernelParameters::Exposure { stops } => 2.0_f32.powf(stops),
            };
            let mut buffers = self.buffers.lock().unwrap();
            let (input_layout, input_bytes) = buffers
                .get(&input)
                .cloned()
                .ok_or_else(|| GpuError::Backend("unknown input buffer".into()))?;
            let (output_layout, output_bytes) = buffers
                .get_mut(&output)
                .ok_or_else(|| GpuError::Backend("unknown output buffer".into()))?;
            if input_layout != *output_layout || input_bytes.len() != output_bytes.len() {
                return Err(GpuError::Backend("buffer layout mismatch".into()));
            }
            let (source, source_remainder) = input_bytes.as_chunks::<16>();
            let (destination, destination_remainder) = output_bytes.as_chunks_mut::<16>();
            if !source_remainder.is_empty() || !destination_remainder.is_empty() {
                return Err(GpuError::Backend("invalid RGBA32F payload".into()));
            }
            for (source, destination) in source.iter().zip(destination) {
                for channel in 0..3 {
                    let offset = channel * 4;
                    let value = f32::from_le_bytes(source[offset..offset + 4].try_into().unwrap())
                        * multiplier;
                    destination[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
                }
                destination[12..16].copy_from_slice(&source[12..16]);
            }
            Ok(GpuSubmission { sequence: 2 })
        }

        fn synchronize(&self, _: GpuSubmission) -> Result<(), GpuError> {
            if self.should_fail("synchronize") {
                return Err(GpuError::Backend("synchronize failed".into()));
            }
            Ok(())
        }
    }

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
    fn auto_falls_back_when_gpu_lacks_f32_storage_or_capacity() {
        for (gpu, expected_device) in [
            (MockGpu::new(false, 1024, 65_535), "f32 storage"),
            (MockGpu::new(true, 15, 65_535), "storage capacity"),
        ] {
            let executor = ImageExecutor::with_gpu(gpu);
            let mut pixels = [[0.1, 0.2, 0.3, 0.4]];
            let report = executor
                .apply_exposure_rgba32f(1, 1, &mut pixels, 1.0, ExecutionPreference::Auto)
                .unwrap();
            assert_eq!(
                report.device,
                ExecutionDevice::Cpu,
                "Auto should fall back when GPU lacks {expected_device}"
            );
            assert_eq!(pixels[0], [0.2, 0.4, 0.6, 0.4]);
        }
    }

    #[test]
    fn auto_falls_back_when_dispatch_exceeds_workgroup_limits() {
        let gpu = MockGpu::new(true, 4096, 1);
        let executor = ImageExecutor::with_gpu(gpu);
        let mut pixels = vec![[0.1, 0.2, 0.3, 0.4]; 129];
        let report = executor
            .apply_exposure_rgba32f(129, 1, &mut pixels, 1.0, ExecutionPreference::Auto)
            .unwrap();
        assert_eq!(report.device, ExecutionDevice::Cpu);
    }
    #[test]
    fn forced_gpu_reports_unsupported_capabilities_without_mutating_pixels() {
        let gpu = MockGpu::new(false, 1024, 65_535);
        let executor = ImageExecutor::with_gpu(gpu);
        let mut pixels = [[0.1, 0.2, 0.3, 0.4]];
        let original = pixels;
        assert_eq!(
            executor.apply_exposure_rgba32f(1, 1, &mut pixels, 1.0, ExecutionPreference::Gpu),
            Err(ExecutionError::UnsupportedGpuCapabilities)
        );
        assert_eq!(pixels, original);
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
    fn gpu_errors_release_resources_and_do_not_commit_partial_output() {
        for point in ["dispatch", "synchronize", "readback"] {
            let gpu = MockGpu::new(true, 4096, 65_535);
            gpu.fail_on(point);
            let executor = ImageExecutor::with_gpu(gpu.clone());
            let mut pixels = [[0.2, 0.3, 0.4, 0.5]];
            let original = pixels;
            assert!(executor
                .apply_exposure_rgba32f(1, 1, &mut pixels, 1.0, ExecutionPreference::Gpu)
                .is_err());
            assert_eq!(pixels, original);
            assert_eq!(*gpu.releases.lock().unwrap(), 1);
            assert!(gpu.buffers.lock().unwrap().is_empty());
        }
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
