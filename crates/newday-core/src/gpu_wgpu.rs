//! Optional concrete GPU backend powered by wgpu.
//!
//! The backend owns native storage buffers and exposes explicit transfer operations.
//! It stays opt-in so systems without a suitable adapter retain the CPU path.

use std::{
    collections::BTreeMap,
    num::NonZeroU64,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
};

use wgpu::util::DeviceExt;

use crate::gpu::{
    AdapterId, GpuBackend, GpuBufferDescriptor, GpuBufferId, GpuBufferLayout, GpuCapabilities,
    GpuError, GpuKernel, GpuKernelParameters, GpuPixelFormat, GpuReadback, GpuSubmission,
};
use crate::gpu_retirement::{GpuDeviceLifecycle, GpuDeviceLifecycleError, GpuDeviceOwner};
use crate::gpu_runtime::{GpuRuntimeCoordinator, GpuRuntimeCoordinatorError};

struct BufferEntry {
    buffer: Arc<wgpu::Buffer>,
    layout: GpuBufferLayout,
}

#[derive(Default)]
struct DeviceLossState {
    lost: AtomicBool,
    reason: Mutex<Option<String>>,
}

impl DeviceLossState {
    fn mark_lost(&self, reason: String) {
        if let Ok(mut stored) = self.reason.lock() {
            *stored = Some(reason);
        }
        self.lost.store(true, Ordering::Release);
    }

    fn error(&self) -> Option<GpuError> {
        if !self.lost.load(Ordering::Acquire) {
            return None;
        }
        let reason = self
            .reason
            .lock()
            .ok()
            .and_then(|stored| stored.clone())
            .unwrap_or_else(|| "reason unavailable".into());
        Some(GpuError::DeviceLost(reason))
    }
}

pub struct WgpuBackend {
    adapter_id: AdapterId,
    device: wgpu::Device,
    queue: wgpu::Queue,
    capabilities: GpuCapabilities,
    buffers: Mutex<BTreeMap<GpuBufferId, BufferEntry>>,
    next_buffer_id: Mutex<u64>,
    next_submission: Mutex<u64>,
    completed_submission: Arc<AtomicU64>,
    device_loss: Arc<DeviceLossState>,
}

impl WgpuBackend {
    fn ensure_device_alive(&self) -> Result<(), GpuError> {
        match self.device_loss.error() {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    /// Whether this backend's device has been reported lost by wgpu.
    pub fn is_device_lost(&self) -> bool {
        self.device_loss.lost.load(Ordering::Acquire)
    }

    /// Request a headless adapter and device. Missing adapters are recoverable.
    pub fn request(force_fallback_adapter: bool) -> Result<Arc<Self>, GpuError> {
        pollster::block_on(Self::request_async(force_fallback_adapter))
    }

    /// Request a fresh adapter/device asynchronously and install it as a new
    /// generation in the supplied lifecycle controller.
    ///
    /// The current owner is swapped only after adapter and device creation succeeds.
    /// This method is intended for use from the application's async runtime.
    pub async fn request_into_lifecycle_async(
        lifecycle: &GpuDeviceLifecycle,
        force_fallback_adapter: bool,
    ) -> Result<Arc<GpuDeviceOwner>, GpuDeviceLifecycleError> {
        let backend: Arc<dyn GpuBackend> = Self::request_async(force_fallback_adapter)
            .await
            .map_err(GpuDeviceLifecycleError::Backend)?;
        lifecycle.create_or_recreate(|| Ok(backend))
    }

    /// Request a fresh backend asynchronously and install it through the
    /// generation-safe runtime coordinator.
    ///
    /// The recreation ticket is issued before the first await. If another
    /// request starts while this adapter/device is being created, this
    /// candidate is rejected when it completes late and cannot replace the
    /// newer request's device generation. A failed request leaves the active
    /// owner unchanged while invalidating older in-flight candidates.
    pub async fn request_into_runtime_async(
        runtime: &GpuRuntimeCoordinator,
        force_fallback_adapter: bool,
    ) -> Result<Arc<GpuDeviceOwner>, GpuRuntimeCoordinatorError> {
        let request = runtime.begin_recreation()?;
        let backend: Arc<dyn GpuBackend> = Self::request_async(force_fallback_adapter)
            .await
            .map_err(|error| {
                GpuRuntimeCoordinatorError::Lifecycle(GpuDeviceLifecycleError::Backend(error))
            })?;
        runtime.install_backend(request, backend)
    }

    /// Asynchronously create a fresh backend and wrap it in a new device owner.
    ///
    /// Use `request_into_lifecycle_async` when an active device must be replaced,
    /// so the previous owner remains retained for its own retirement queue.
    pub async fn request_device_owner_async(
        force_fallback_adapter: bool,
        allocation_budget_bytes: u64,
    ) -> Result<Arc<GpuDeviceOwner>, GpuError> {
        let backend: Arc<dyn GpuBackend> = Self::request_async(force_fallback_adapter).await?;
        Ok(Arc::new(GpuDeviceOwner::with_allocation_budget(
            backend,
            allocation_budget_bytes,
        )))
    }

    /// Synchronously create a new backend and owner.
    ///
    /// Avoid this helper on UI/event-loop threads; prefer
    /// `request_device_owner_async` from the application's async runtime.
    pub fn request_device_owner(
        force_fallback_adapter: bool,
        allocation_budget_bytes: u64,
    ) -> Result<Arc<GpuDeviceOwner>, GpuError> {
        pollster::block_on(Self::request_device_owner_async(
            force_fallback_adapter,
            allocation_budget_bytes,
        ))
    }

    pub async fn request_async(force_fallback_adapter: bool) -> Result<Arc<Self>, GpuError> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                force_fallback_adapter,
                compatible_surface: None,
                apply_limit_buckets: false,
            })
            .await
            .map_err(|_| GpuError::AdapterUnavailable)?;

        let limits = adapter.limits();
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("NewDay GPU device"),
                required_features: wgpu::Features::empty(),
                required_limits: limits.clone(),
                default_queue: wgpu::QueueDescriptor {
                    label: Some("NewDay GPU queue"),
                },
                experimental_features: wgpu::ExperimentalFeatures::disabled(),
                memory_hints: wgpu::MemoryHints::MemoryUsage,
                trace: wgpu::Trace::Off,
            })
            .await
            .map_err(|error| GpuError::DeviceRequestFailed(error.to_string()))?;

        let device_loss = Arc::new(DeviceLossState::default());
        let callback_state = Arc::clone(&device_loss);
        device.set_device_lost_callback(move |reason, message| {
            callback_state.mark_lost(format!("{reason:?}: {message}"));
        });

        let info = adapter.get_info();
        let capabilities = GpuCapabilities {
            max_buffer_size: limits.max_buffer_size,
            max_storage_buffer_binding_size: limits.max_storage_buffer_binding_size,
            max_workgroups_per_dimension: limits.max_compute_workgroups_per_dimension,
            supports_f32_storage: true,
        };
        capabilities.validate()?;

        Ok(Arc::new(Self {
            adapter_id: stable_adapter_id(&info),
            device,
            queue,
            capabilities,
            buffers: Mutex::new(BTreeMap::new()),
            next_buffer_id: Mutex::new(1),
            next_submission: Mutex::new(1),
            completed_submission: Arc::new(AtomicU64::new(0)),
            device_loss,
        }))
    }

    /// Submit one command buffer and register an ordered completion watermark.
    ///
    /// The sequence mutex covers both queue submission and callback registration.
    /// Therefore the callback for sequence N is guaranteed to cover every earlier
    /// accepted submission and cannot accidentally certify an earlier sequence
    /// using a callback registered before its command was submitted.
    fn submit_encoder(&self, encoder: wgpu::CommandEncoder) -> Result<GpuSubmission, GpuError> {
        self.ensure_device_alive()?;
        let mut next = self.next_submission.lock().map_err(lock_error)?;
        let sequence = *next;
        let following = next.checked_add(1).ok_or(GpuError::SizeOverflow)?;
        self.queue.submit([encoder.finish()]);

        let completed = Arc::clone(&self.completed_submission);
        self.queue.on_submitted_work_done(move || {
            completed.fetch_max(sequence, Ordering::Release);
        });

        *next = following;
        Ok(GpuSubmission { sequence })
    }

    /// Multiply RGB channels by 2^stops in-place. Alpha is preserved.
    /// The kernel accepts tightly packed RGBA32F rows only.
    fn apply_exposure(
        &self,
        buffer_id: GpuBufferId,
        stops: f32,
    ) -> Result<GpuSubmission, GpuError> {
        GpuKernelParameters::Exposure { stops }.validate()?;
        let multiplier = 2.0_f32.powf(stops);

        let (buffer, layout) = {
            let buffers = self.buffers.lock().map_err(lock_error)?;
            let entry = buffers
                .get(&buffer_id)
                .ok_or_else(|| GpuError::Backend("unknown GPU buffer".into()))?;
            if entry.layout.format != GpuPixelFormat::Rgba32Float
                || u64::from(entry.layout.width).checked_mul(16) != Some(entry.layout.bytes_per_row)
            {
                return Err(GpuError::Backend(
                    "exposure requires tightly packed Rgba32Float rows".into(),
                ));
            }
            (Arc::clone(&entry.buffer), entry.layout)
        };

        let pixel_count = layout
            .width
            .checked_mul(layout.height)
            .ok_or(GpuError::SizeOverflow)?;
        let workgroups_x =
            workgroups_per_row(layout.width, self.capabilities.max_workgroups_per_dimension)?;
        let pixels_per_dispatch_row = workgroups_x.checked_mul(64).ok_or(GpuError::SizeOverflow)?;
        let workgroups_y = pixel_count.div_ceil(pixels_per_dispatch_row);
        if workgroups_y > self.capabilities.max_workgroups_per_dimension {
            return Err(GpuError::Backend(
                "exposure dispatch exceeds adapter workgroup limits".into(),
            ));
        }

        let params = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("NewDay exposure parameters"),
                contents: bytemuck::bytes_of(&ExposureParams {
                    multiplier,
                    pixel_count,
                    workgroups_per_row: workgroups_x,
                    _padding: 0,
                }),
                usage: wgpu::BufferUsages::UNIFORM,
            });
        let shader = self
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("NewDay exposure shader"),
                source: wgpu::ShaderSource::Wgsl(EXPOSURE_WGSL.into()),
            });
        let bind_group_layout =
            self.device
                .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("NewDay exposure bindings"),
                    entries: &[
                        wgpu::BindGroupLayoutEntry {
                            binding: 0,
                            visibility: wgpu::ShaderStages::COMPUTE,
                            ty: wgpu::BindingType::Buffer {
                                ty: wgpu::BufferBindingType::Storage { read_only: false },
                                has_dynamic_offset: false,
                                min_binding_size: NonZeroU64::new(layout.byte_len()?),
                            },
                            count: None,
                        },
                        wgpu::BindGroupLayoutEntry {
                            binding: 1,
                            visibility: wgpu::ShaderStages::COMPUTE,
                            ty: wgpu::BindingType::Buffer {
                                ty: wgpu::BufferBindingType::Uniform,
                                has_dynamic_offset: false,
                                min_binding_size: NonZeroU64::new(16),
                            },
                            count: None,
                        },
                    ],
                });
        let pipeline_layout = self
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("NewDay exposure pipeline layout"),
                bind_group_layouts: &[Some(&bind_group_layout)],
                immediate_size: 0,
            });
        let pipeline = self
            .device
            .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("NewDay exposure pipeline"),
                layout: Some(&pipeline_layout),
                module: &shader,
                entry_point: Some("main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                cache: None,
            });
        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("NewDay exposure bind group"),
            layout: &bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: params.as_entire_binding(),
                },
            ],
        });

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("NewDay exposure encoder"),
            });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("NewDay exposure pass"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &bind_group, &[]);
            pass.dispatch_workgroups(workgroups_x, workgroups_y, 1);
        }

        self.submit_encoder(encoder)
    }

    /// Apply exposure from an immutable input into a distinct output buffer.
    /// This preserves graph values that may have multiple downstream consumers.
    fn apply_exposure_into(
        &self,
        input_id: GpuBufferId,
        output_id: GpuBufferId,
        stops: f32,
    ) -> Result<GpuSubmission, GpuError> {
        if input_id == output_id {
            return Err(GpuError::Backend(
                "out-of-place dispatch requires distinct input and output buffers".into(),
            ));
        }
        GpuKernelParameters::Exposure { stops }.validate()?;
        let multiplier = 2.0_f32.powf(stops);

        let (input, output, layout) = {
            let buffers = self.buffers.lock().map_err(lock_error)?;
            let input = buffers
                .get(&input_id)
                .ok_or_else(|| GpuError::Backend("unknown GPU input buffer".into()))?;
            let output = buffers
                .get(&output_id)
                .ok_or_else(|| GpuError::Backend("unknown GPU output buffer".into()))?;
            if input.layout != output.layout {
                return Err(GpuError::Backend(
                    "exposure input and output layouts must match".into(),
                ));
            }
            let layout = input.layout;
            if layout.format != GpuPixelFormat::Rgba32Float
                || u64::from(layout.width).checked_mul(16) != Some(layout.bytes_per_row)
            {
                return Err(GpuError::Backend(
                    "exposure requires tightly packed Rgba32Float rows".into(),
                ));
            }
            (
                Arc::clone(&input.buffer),
                Arc::clone(&output.buffer),
                layout,
            )
        };

        let pixel_count = layout
            .width
            .checked_mul(layout.height)
            .ok_or(GpuError::SizeOverflow)?;
        let workgroups_x =
            workgroups_per_row(layout.width, self.capabilities.max_workgroups_per_dimension)?;
        let pixels_per_dispatch_row = workgroups_x.checked_mul(64).ok_or(GpuError::SizeOverflow)?;
        let workgroups_y = pixel_count.div_ceil(pixels_per_dispatch_row);
        if workgroups_y > self.capabilities.max_workgroups_per_dimension {
            return Err(GpuError::Backend(
                "exposure dispatch exceeds adapter workgroup limits".into(),
            ));
        }

        let params = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("NewDay exposure parameters"),
                contents: bytemuck::bytes_of(&ExposureParams {
                    multiplier,
                    pixel_count,
                    workgroups_per_row: workgroups_x,
                    _padding: 0,
                }),
                usage: wgpu::BufferUsages::UNIFORM,
            });
        let shader = self
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("NewDay out-of-place exposure shader"),
                source: wgpu::ShaderSource::Wgsl(EXPOSURE_INTO_WGSL.into()),
            });
        let bind_group_layout =
            self.device
                .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("NewDay out-of-place exposure bindings"),
                    entries: &[
                        wgpu::BindGroupLayoutEntry {
                            binding: 0,
                            visibility: wgpu::ShaderStages::COMPUTE,
                            ty: wgpu::BindingType::Buffer {
                                ty: wgpu::BufferBindingType::Storage { read_only: true },
                                has_dynamic_offset: false,
                                min_binding_size: NonZeroU64::new(layout.byte_len()?),
                            },
                            count: None,
                        },
                        wgpu::BindGroupLayoutEntry {
                            binding: 1,
                            visibility: wgpu::ShaderStages::COMPUTE,
                            ty: wgpu::BindingType::Buffer {
                                ty: wgpu::BufferBindingType::Storage { read_only: false },
                                has_dynamic_offset: false,
                                min_binding_size: NonZeroU64::new(layout.byte_len()?),
                            },
                            count: None,
                        },
                        wgpu::BindGroupLayoutEntry {
                            binding: 2,
                            visibility: wgpu::ShaderStages::COMPUTE,
                            ty: wgpu::BindingType::Buffer {
                                ty: wgpu::BufferBindingType::Uniform,
                                has_dynamic_offset: false,
                                min_binding_size: NonZeroU64::new(16),
                            },
                            count: None,
                        },
                    ],
                });
        let pipeline_layout = self
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("NewDay out-of-place exposure pipeline layout"),
                bind_group_layouts: &[Some(&bind_group_layout)],
                immediate_size: 0,
            });
        let pipeline = self
            .device
            .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("NewDay out-of-place exposure pipeline"),
                layout: Some(&pipeline_layout),
                module: &shader,
                entry_point: Some("main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                cache: None,
            });
        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("NewDay out-of-place exposure bind group"),
            layout: &bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: input.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: output.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: params.as_entire_binding(),
                },
            ],
        });

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("NewDay out-of-place exposure encoder"),
            });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("NewDay out-of-place exposure pass"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &bind_group, &[]);
            pass.dispatch_workgroups(workgroups_x, workgroups_y, 1);
        }

        self.submit_encoder(encoder)
    }
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct ExposureParams {
    multiplier: f32,
    pixel_count: u32,
    workgroups_per_row: u32,
    _padding: u32,
}

const EXPOSURE_INTO_WGSL: &str = r#"
struct Pixels { values: array<vec4<f32>> };
struct Params {
    multiplier: f32,
    pixel_count: u32,
    workgroups_per_row: u32,
    _padding: u32,
};
@group(0) @binding(0) var<storage, read> source: Pixels;
@group(0) @binding(1) var<storage, read_write> destination: Pixels;
@group(0) @binding(2) var<uniform> params: Params;

@compute @workgroup_size(64, 1, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let index = gid.y * params.workgroups_per_row * 64u + gid.x;
    if (index < params.pixel_count) {
        let pixel = source.values[index];
        destination.values[index] = vec4<f32>(pixel.rgb * params.multiplier, pixel.a);
    }
}
"#;

const EXPOSURE_WGSL: &str = r#"
struct Pixels { values: array<vec4<f32>> };
struct Params {
    multiplier: f32,
    pixel_count: u32,
    workgroups_per_row: u32,
    _padding: u32,
};
@group(0) @binding(0) var<storage, read_write> pixels: Pixels;
@group(0) @binding(1) var<uniform> params: Params;

@compute @workgroup_size(64, 1, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let index = gid.y * params.workgroups_per_row * 64u + gid.x;
    if (index < params.pixel_count) {
        let pixel = pixels.values[index];
        pixels.values[index] = vec4<f32>(pixel.rgb * params.multiplier, pixel.a);
    }
}
"#;

fn workgroups_per_row(width: u32, max_workgroups: u32) -> Result<u32, GpuError> {
    if width == 0 {
        return Err(GpuError::EmptyBuffer);
    }
    if max_workgroups == 0 {
        return Err(GpuError::InvalidCapabilities);
    }
    Ok(width.div_ceil(64).max(1).min(max_workgroups))
}

fn stable_adapter_id(info: &wgpu::AdapterInfo) -> AdapterId {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in info
        .name
        .bytes()
        .chain(info.vendor.to_le_bytes())
        .chain(info.device.to_le_bytes())
    {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    AdapterId(hash)
}

fn lock_error(_: std::sync::PoisonError<impl Sized>) -> GpuError {
    GpuError::Backend("GPU resource lock poisoned".into())
}

impl GpuBackend for WgpuBackend {
    fn device_lost_error(&self) -> Option<GpuError> {
        self.device_loss.error()
    }

    fn adapter_id(&self) -> AdapterId {
        self.adapter_id
    }

    fn capabilities(&self) -> GpuCapabilities {
        self.capabilities
    }

    fn allocate(&self, layout: GpuBufferLayout) -> Result<GpuBufferDescriptor, GpuError> {
        self.ensure_device_alive()?;
        layout.validate()?;
        if !layout
            .bytes_per_row
            .is_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT)
        {
            return Err(GpuError::Backend(
                "GPU row stride must satisfy copy/write alignment".into(),
            ));
        }
        let allocation_bytes = layout.byte_len()?;
        self.capabilities.validate_storage_bytes(allocation_bytes)?;
        let buffer = Arc::new(self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("NewDay tile"),
            size: allocation_bytes,
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        }));
        self.ensure_device_alive()?;

        let mut next = self.next_buffer_id.lock().map_err(lock_error)?;
        let id = GpuBufferId(*next);
        *next = next.checked_add(1).ok_or(GpuError::SizeOverflow)?;
        self.buffers
            .lock()
            .map_err(lock_error)?
            .insert(id, BufferEntry { buffer, layout });
        Ok(GpuBufferDescriptor {
            id,
            adapter: self.adapter_id,
            layout,
            allocation_bytes,
        })
    }

    fn release(&self, id: GpuBufferId) -> Result<(), GpuError> {
        self.buffers
            .lock()
            .map_err(lock_error)?
            .remove(&id)
            .ok_or_else(|| GpuError::Backend("unknown GPU buffer".into()))?;
        Ok(())
    }

    fn upload(
        &self,
        layout: GpuBufferLayout,
        bytes: &[u8],
    ) -> Result<GpuBufferDescriptor, GpuError> {
        layout.validate()?;
        if !layout
            .bytes_per_row
            .is_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT)
        {
            return Err(GpuError::Backend(
                "GPU row stride must satisfy copy/write alignment".into(),
            ));
        }
        let expected =
            usize::try_from(layout.tight_byte_len()?).map_err(|_| GpuError::SizeOverflow)?;
        if bytes.len() != expected {
            return Err(GpuError::InvalidReadbackLength {
                expected,
                actual: bytes.len(),
            });
        }

        let descriptor = self.allocate(layout)?;
        let row_bytes = usize::try_from(u64::from(layout.width) * layout.format.bytes_per_pixel())
            .map_err(|_| GpuError::SizeOverflow)?;
        let stride = usize::try_from(layout.bytes_per_row).map_err(|_| GpuError::SizeOverflow)?;
        let allocation_len =
            usize::try_from(layout.byte_len()?).map_err(|_| GpuError::SizeOverflow)?;
        let mut padded = vec![0_u8; allocation_len];
        for row in 0..layout.height as usize {
            padded[row * stride..row * stride + row_bytes]
                .copy_from_slice(&bytes[row * row_bytes..(row + 1) * row_bytes]);
        }

        let buffers = self.buffers.lock().map_err(lock_error)?;
        let entry = buffers
            .get(&descriptor.id)
            .ok_or_else(|| GpuError::Backend("allocated GPU buffer disappeared".into()))?;
        self.ensure_device_alive()?;
        self.queue.write_buffer(entry.buffer.as_ref(), 0, &padded);
        Ok(descriptor)
    }

    fn dispatch(
        &self,
        id: GpuBufferId,
        parameters: GpuKernelParameters,
    ) -> Result<GpuSubmission, GpuError> {
        self.ensure_device_alive()?;
        parameters.validate()?;
        match parameters.kernel() {
            GpuKernel::ExposureRgba32Float => match parameters {
                GpuKernelParameters::Exposure { stops } => self.apply_exposure(id, stops),
            },
        }
    }

    fn dispatch_into(
        &self,
        input: GpuBufferId,
        output: GpuBufferId,
        parameters: GpuKernelParameters,
    ) -> Result<GpuSubmission, GpuError> {
        self.ensure_device_alive()?;
        parameters.validate()?;
        match parameters {
            GpuKernelParameters::Exposure { stops } => {
                self.apply_exposure_into(input, output, stops)
            }
        }
    }

    fn readback(&self, id: GpuBufferId) -> Result<GpuReadback, GpuError> {
        self.ensure_device_alive()?;
        let (source, layout) = {
            let buffers = self.buffers.lock().map_err(lock_error)?;
            let entry = buffers
                .get(&id)
                .ok_or_else(|| GpuError::Backend("unknown GPU buffer".into()))?;
            (Arc::clone(&entry.buffer), entry.layout)
        };
        let size = layout.byte_len()?;
        if size % wgpu::COPY_BUFFER_ALIGNMENT != 0 {
            return Err(GpuError::Backend(
                "GPU readback size must satisfy buffer copy alignment".into(),
            ));
        }

        let staging = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("NewDay readback"),
            size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("NewDay readback encoder"),
            });
        encoder.copy_buffer_to_buffer(source.as_ref(), 0, &staging, 0, size);
        self.queue.submit([encoder.finish()]);

        let slice = staging.slice(..);
        let (sender, receiver) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = sender.send(result);
        });
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|error| {
                self.device_loss
                    .error()
                    .unwrap_or_else(|| GpuError::Backend(error.to_string()))
            })?;
        self.ensure_device_alive()?;

        receiver
            .recv()
            .map_err(|error| GpuError::Backend(error.to_string()))?
            .map_err(|error| {
                self.device_loss
                    .error()
                    .unwrap_or_else(|| GpuError::Backend(error.to_string()))
            })?;

        self.ensure_device_alive()?;
        let mapped = slice.get_mapped_range().map_err(|error| {
            self.device_loss
                .error()
                .unwrap_or_else(|| GpuError::Backend(error.to_string()))
        })?;
        let tight_row = usize::try_from(u64::from(layout.width) * layout.format.bytes_per_pixel())
            .map_err(|_| GpuError::SizeOverflow)?;
        let stride = usize::try_from(layout.bytes_per_row).map_err(|_| GpuError::SizeOverflow)?;
        let total =
            usize::try_from(layout.tight_byte_len()?).map_err(|_| GpuError::SizeOverflow)?;
        let mut packed = vec![0_u8; total];
        for row in 0..layout.height as usize {
            packed[row * tight_row..(row + 1) * tight_row]
                .copy_from_slice(&mapped[row * stride..row * stride + tight_row]);
        }
        drop(mapped);
        staging.unmap();
        GpuReadback::new(layout, Arc::from(packed))
    }

    fn synchronize(&self, submission: GpuSubmission) -> Result<(), GpuError> {
        self.ensure_device_alive()?;
        self.poll_device()?;
        if self.is_submission_complete(submission)? {
            return Ok(());
        }
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|error| {
                self.device_loss
                    .error()
                    .unwrap_or_else(|| GpuError::Backend(error.to_string()))
            })?;
        self.ensure_device_alive()?;
        if !self.is_submission_complete(submission)? {
            return Err(GpuError::Backend(format!(
                "GPU submission {} did not reach its completion callback after device wait",
                submission.sequence
            )));
        }
        Ok(())
    }

    fn poll_device(&self) -> Result<(), GpuError> {
        self.ensure_device_alive()?;
        self.device.poll(wgpu::PollType::Poll).map_err(|error| {
            self.device_loss
                .error()
                .unwrap_or_else(|| GpuError::Backend(error.to_string()))
        })?;
        self.ensure_device_alive()?;
        Ok(())
    }

    fn is_submission_complete(&self, submission: GpuSubmission) -> Result<bool, GpuError> {
        self.ensure_device_alive()?;
        Ok(self.completed_submission.load(Ordering::Acquire) >= submission.sequence)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::LinearRgbImage;

    #[test]
    fn async_wgpu_factory_replaces_lifecycle_generation_without_migrating_buffers() {
        let first_backend = match pollster::block_on(WgpuBackend::request_async(true)) {
            Ok(backend) => backend,
            Err(GpuError::AdapterUnavailable) => return,
            Err(error) => panic!("initial GPU initialization failed: {error}"),
        };
        let lifecycle = GpuDeviceLifecycle::new(1024 * 1024);
        let first_trait: Arc<dyn GpuBackend> = first_backend.clone();
        let first_owner = lifecycle.create_or_recreate(|| Ok(first_trait)).unwrap();
        let first_generation = first_owner.generation();

        let layout = GpuBufferLayout::tight(1, 1, GpuPixelFormat::Rgba32Float).unwrap();
        let mut reservation = first_owner
            .reserve_allocation(
                layout,
                crate::gpu_allocation_budget::GpuAllocationKind::Buffer,
            )
            .unwrap();
        let descriptor = first_backend.allocate(layout).unwrap();
        reservation.reconcile_descriptor(&descriptor).unwrap();
        let old_allocation =
            first_owner.create_allocation(descriptor, reservation.into_resource_charge());

        let second_owner =
            match pollster::block_on(WgpuBackend::request_into_lifecycle_async(&lifecycle, true)) {
                Ok(owner) => owner,
                Err(GpuDeviceLifecycleError::Backend(GpuError::AdapterUnavailable)) => return,
                Err(error) => panic!("replacement GPU initialization failed: {error}"),
            };

        assert_ne!(first_generation, second_owner.generation());
        assert!(!first_owner.is_valid());
        assert!(second_owner.is_valid());
        assert_eq!(lifecycle.recreation_count().unwrap(), 1);
        assert_eq!(lifecycle.retired_generation_count().unwrap(), 1);

        let old_allocation = match second_owner.retire(old_allocation) {
            Ok(_) => panic!("new device generation must reject old native buffers"),
            Err((allocation, crate::gpu_retirement::RetirementQueueError::DeviceMismatch)) => {
                allocation
            }
            Err((_, error)) => panic!("unexpected cross-generation retirement error: {error}"),
        };
        let ticket = first_owner.retire(old_allocation).unwrap();
        first_owner.poll_retirements().unwrap();
        assert!(first_owner.is_retired(ticket).unwrap());

        drop(first_owner);
        assert_eq!(lifecycle.poll_retired_generations().unwrap(), 0);
        assert_eq!(lifecycle.retired_generation_count().unwrap(), 0);
    }

    #[test]
    fn async_wgpu_runtime_factory_installs_through_recreation_coordinator() {
        let lifecycle = Arc::new(GpuDeviceLifecycle::new(1024 * 1024));
        let runtime = crate::gpu_runtime::GpuRuntimeCoordinator::new(Arc::clone(&lifecycle));

        let first =
            match pollster::block_on(WgpuBackend::request_into_runtime_async(&runtime, true)) {
                Ok(owner) => owner,
                Err(crate::gpu_runtime::GpuRuntimeCoordinatorError::Lifecycle(
                    GpuDeviceLifecycleError::Backend(GpuError::AdapterUnavailable),
                )) => return,
                Err(error) => panic!("initial coordinated GPU initialization failed: {error}"),
            };
        let first_generation = first.generation();

        let second =
            pollster::block_on(WgpuBackend::request_into_runtime_async(&runtime, true)).unwrap();

        assert_ne!(first_generation, second.generation());
        assert!(!first.is_valid());
        assert!(second.is_valid());
        assert_eq!(runtime.latest_issued_sequence().unwrap(), 2);
        assert_eq!(runtime.latest_installed_sequence().unwrap(), 2);
        assert_eq!(lifecycle.recreation_count().unwrap(), 1);
    }

    #[test]
    fn device_loss_state_becomes_terminal_and_reports_reason() {
        let state = DeviceLossState::default();
        assert!(state.error().is_none());

        state.mark_lost("test device removal".into());

        assert_eq!(
            state.error(),
            Some(GpuError::DeviceLost("test device removal".into()))
        );
    }

    #[test]
    fn out_of_place_exposure_preserves_the_input_resource() {
        let gpu = match WgpuBackend::request(true) {
            Ok(backend) => backend,
            Err(GpuError::AdapterUnavailable) => return,
            Err(error) => panic!("GPU initialization failed: {error}"),
        };

        let pixels: Vec<[f32; 4]> = (0..8)
            .map(|index| {
                let x = index as f32;
                [x - 2.0, 0.25 + x, 2.0 + x, 0.5]
            })
            .collect();
        let source_bytes: Vec<u8> = pixels
            .iter()
            .flat_map(|pixel| pixel.iter().flat_map(|value| value.to_le_bytes()))
            .collect();
        let layout = GpuBufferLayout::tight(4, 2, GpuPixelFormat::Rgba32Float).unwrap();
        let input = gpu.upload(layout, &source_bytes).unwrap();
        let output = gpu.allocate(layout).unwrap();
        let submission = gpu
            .dispatch_into(
                input.id,
                output.id,
                GpuKernelParameters::Exposure { stops: 1.0 },
            )
            .unwrap();
        gpu.synchronize(submission).unwrap();

        let original = gpu.readback(input.id).unwrap();
        let transformed = gpu.readback(output.id).unwrap();
        assert_eq!(original.bytes.as_ref(), source_bytes.as_slice());
        for (index, chunk) in transformed.bytes.as_chunks::<4>().0.iter().enumerate() {
            let actual = f32::from_le_bytes(*chunk);
            let pixel_index = index / 4;
            let channel = index % 4;
            let expected = if channel == 3 {
                pixels[pixel_index][3]
            } else {
                pixels[pixel_index][channel] * 2.0
            };
            assert!((actual - expected).abs() <= 1e-6, "{actual} != {expected}");
        }

        gpu.release(output.id).unwrap();
        gpu.release(input.id).unwrap();
    }

    #[test]
    fn fallback_adapter_matches_cpu_exposure_without_clamping_hdr() {
        let gpu = match WgpuBackend::request(true) {
            Ok(backend) => backend,
            Err(GpuError::AdapterUnavailable) => return,
            Err(error) => panic!("GPU initialization failed: {error}"),
        };

        // 65-wide rows force dispatch padding; 130 pixels span multiple dispatch rows.
        let pixels: Vec<[f32; 4]> = (0..130)
            .map(|index| {
                let x = index as f32;
                [
                    (x - 40.0) / 32.0,
                    0.18 + x / 100.0,
                    1.0 + x / 16.0,
                    0.25 + (x % 4.0) * 0.2,
                ]
            })
            .collect();
        let source_bytes: Vec<u8> = pixels
            .iter()
            .flat_map(|pixel| pixel.iter().flat_map(|value| value.to_le_bytes()))
            .collect();
        let layout = GpuBufferLayout::tight(65, 2, GpuPixelFormat::Rgba32Float).unwrap();
        let buffer = gpu.upload(layout, &source_bytes).unwrap();
        let submission = gpu
            .dispatch(buffer.id, GpuKernelParameters::Exposure { stops: 1.0 })
            .unwrap();
        gpu.synchronize(submission).unwrap();
        let output = gpu.readback(buffer.id).unwrap();

        let cpu_pixels = pixels
            .iter()
            .map(|pixel| [pixel[0], pixel[1], pixel[2]])
            .collect();
        let mut cpu = LinearRgbImage::new(65, 2, cpu_pixels).unwrap();
        cpu.apply_exposure(1.0).unwrap();

        for (index, chunk) in output.bytes.as_chunks::<4>().0.iter().enumerate() {
            let actual = f32::from_le_bytes(*chunk);
            let pixel_index = index / 4;
            let channel = index % 4;
            let expected = if channel == 3 {
                pixels[pixel_index][3]
            } else {
                cpu.pixels()[pixel_index][channel]
            };
            assert!((actual - expected).abs() <= 1e-6, "{actual} != {expected}");
        }
        gpu.release(buffer.id).unwrap();
    }
}
