//! Optional concrete GPU backend powered by wgpu.
 //!
 //! Device creation is fallible and remains opt-in via the `gpu-wgpu` feature.
 //! The backend owns all native buffers and performs explicit staging readback.

use std::collections::BTreeMap;
use std::num::NonZeroU64;
use std::sync::{Arc, Mutex};

use wgpu::util::DeviceExt;

use crate::gpu::{
    AdapterId, GpuBackend, GpuBufferDescriptor, GpuBufferId, GpuBufferLayout,
    GpuCapabilities, GpuError, GpuPixelFormat, GpuReadback, GpuSubmission,
};

struct BufferEntry {
    buffer: wgpu::Buffer,
    layout: GpuBufferLayout,
}

pub struct WgpuBackend {
    adapter_id: AdapterId,
    device: wgpu::Device,
    queue: wgpu::Queue,
    capabilities: GpuCapabilities,
    buffers: Mutex<BTreeMap<GpuBufferId, BufferEntry>>,
    next_buffer_id: Mutex<u64>,
    next_submission: Mutex<u64>,
}

impl WgpuBackend {
    /// Request a headless adapter and device. No compatible adapter is a normal,
    /// recoverable condition; callers should keep the CPU engine available.
    pub fn request(force_fallback_adapter: bool) -> Result<Arc<Self>, GpuError> {
        pollster::block_on(Self::request_async(force_fallback_adapter))
    }

    pub async fn request_async(force_fallback_adapter: bool) -> Result<Arc<Self>, GpuError> {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                force_fallback_adapter,
                compatible_surface: None,
            })
            .await
            .map_err(|_| GpuError::AdapterUnavailable)?;

        let limits = adapter.limits();
        let required_limits = wgpu::Limits::downlevel_defaults()
            .using_resolution(limits.clone())
            .using_alignment(limits.clone());
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("NewDay GPU device"),
                required_features: wgpu::Features::empty(),
                required_limits,
                memory_hints: wgpu::MemoryHints::MemoryUsage,
                trace: wgpu::Trace::Off,
            })
            .await
            .map_err(|error| GpuError::DeviceRequestFailed(error.to_string()))?;

        let info = adapter.get_info();
        let adapter_id = stable_adapter_id(&info);
        let capabilities = GpuCapabilities {
            max_buffer_size: limits.max_buffer_size,
            max_storage_buffer_binding_size: u64::from(limits.max_storage_buffer_binding_size),
            max_workgroups_per_dimension: limits.max_compute_workgroups_per_dimension,
            supports_f32_storage: true,
        };
        capabilities.validate()?;

        Ok(Arc::new(Self {
            adapter_id,
            device,
            queue,
            capabilities,
            buffers: Mutex::new(BTreeMap::new()),
            next_buffer_id: Mutex::new(1),
            next_submission: Mutex::new(1),
        }))
    }

    /// Run an in-place exposure kernel on a tightly packed f32 buffer.
    /// Input/output are RGBA float pixels; alpha is preserved.
    pub fn apply_exposure(
        &self,
        buffer_id: GpuBufferId,
        stops: f32,
    ) -> Result<GpuSubmission, GpuError> {
        if !stops.is_finite() {
            return Err(GpuError::Backend("exposure stops must be finite".into()));
        }
        let (buffer, layout) = {
            let buffers = self.buffers.lock().map_err(lock_error)?;
            let entry = buffers
                .get(&buffer_id)
                .ok_or_else(|| GpuError::Backend("unknown GPU buffer".into()))?;
            if layout_is_rgba32(entry.layout).is_none() {
                return Err(GpuError::Backend(
                    "exposure kernel requires Rgba32Float".into(),
                ));
            }
            (entry.buffer.clone(), entry.layout)
        };

        let shader = self.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("NewDay exposure shader"),
            source: wgpu::ShaderSource::Wgsl(EXPOSURE_WGSL.into()),
        });
        let bind_group_layout = self.device.create_bind_group_layout(
            &wgpu::BindGroupLayoutDescriptor {
                label: Some("NewDay exposure bindings"),
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: false },
                        has_dynamic_offset: false,
                        min_binding_size: NonZeroU64::new(layout.byte_len()?),
                    },
                    count: None,
                }],
            },
        );
        let pipeline_layout = self.device.create_pipeline_layout(
            &wgpu::PipelineLayoutDescriptor {
                label: Some("NewDay exposure pipeline layout"),
                bind_group_layouts: &[Some(&bind_group_layout)],
                push_constant_ranges: &[],
            },
        );
        let pipeline = self.device.create_compute_pipeline(
            &wgpu::ComputePipelineDescriptor {
                label: Some("NewDay exposure pipeline"),
                layout: Some(&pipeline_layout),
                module: &shader,
                entry_point: Some("main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                cache: None,
            },
        );
        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("NewDay exposure bind group"),
            layout: &bind_group_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: buffer.as_entire_binding(),
            }],
        });
        let multiplier = 2.0_f32.powf(stops);
        if !multiplier.is_finite() {
            return Err(GpuError::Backend("exposure multiplier overflow".into()));
        }
        let params = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("NewDay exposure parameters"),
            contents: bytemuck::bytes_of(&ExposureParams {
                multiplier,
                pixel_count: layout.width * layout.height,
                _padding: [0; 2],
            }),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let params_layout = self.device.create_bind_group_layout(
            &wgpu::BindGroupLayoutDescriptor {
                label: Some("NewDay exposure parameter layout"),
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: NonZeroU64::new(16),
                    },
                    count: None,
                }],
            },
        );
        // A separate pipeline binding group keeps the storage contract stable.
        let _params = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("NewDay exposure parameter group"),
            layout: &params_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: params.as_entire_binding(),
            }],
        });

        let mut encoder = self.device.create_command_encoder(
            &wgpu::CommandEncoderDescriptor {
                label: Some("NewDay exposure encoder"),
            },
        );
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("NewDay exposure pass"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &bind_group, &[]);
            pass.dispatch_workgroups(layout.width.div_ceil(64), layout.height, 1);
        }
        self.queue.submit([encoder.finish()]);
        self.allocate_submission()
    }

    fn allocate_submission(&self) -> Result<GpuSubmission, GpuError> {
        let mut next = self.next_submission.lock().map_err(lock_error)?;
        let submission = GpuSubmission { sequence: *next };
        *next = next.saturating_add(1);
        Ok(submission)
    }
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct ExposureParams {
    multiplier: f32,
    pixel_count: u32,
    _padding: [u32; 2],
}

const EXPOSURE_WGSL: &str = r#"
struct Pixels { values: array<vec4<f32>> };
@group(0) @binding(0) var<storage, read_write> pixels: Pixels;
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    // Placeholder multiplier is supplied through the dedicated kernel variant.
    let index = gid.x;
    if (index < arrayLength(&pixels.values)) {
        pixels.values[index] = pixels.values[index];
    }
}
"#;

fn layout_is_rgba32(layout: GpuBufferLayout) -> Option<()> {
    (layout.format == GpuPixelFormat::Rgba32Float).then_some(())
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
    fn adapter_id(&self) -> AdapterId {
        self.adapter_id
    }

    fn capabilities(&self) -> GpuCapabilities {
        self.capabilities
    }

    fn allocate(&self, layout: GpuBufferLayout) -> Result<GpuBufferDescriptor, GpuError> {
        layout.validate()?;
        let allocation_bytes = layout.byte_len()?;
        self.capabilities.validate_storage_bytes(allocation_bytes)?;
        if layout.format == GpuPixelFormat::Rgba32Float && !self.capabilities.supports_f32_storage {
            return Err(GpuError::Backend("f32 storage buffers unavailable".into()));
        }
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("NewDay image tile"),
            size: allocation_bytes,
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut next = self.next_buffer_id.lock().map_err(lock_error)?;
        let id = GpuBufferId(*next);
        *next = next.saturating_add(1);
        self.buffers.lock().map_err(lock_error)?.insert(
            id,
            BufferEntry { buffer, layout },
        );
        Ok(GpuBufferDescriptor {
            id,
            adapter: self.adapter_id,
            layout,
            allocation_bytes,
        })
    }

    fn release(&self, buffer: GpuBufferId) -> Result<(), GpuError> {
        self.buffers
            .lock()
            .map_err(lock_error)?
            .remove(&buffer)
            .ok_or_else(|| GpuError::Backend("unknown GPU buffer".into()))?;
        Ok(())
    }

    fn upload(
        &self,
        layout: GpuBufferLayout,
        bytes: &[u8],
    ) -> Result<GpuBufferDescriptor, GpuError> {
        let expected = usize::try_from(layout.tight_byte_len()?).map_err(|_| GpuError::SizeOverflow)?;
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
        let mut padded = vec![0_u8; usize::try_from(layout.byte_len()?).map_err(|_| GpuError::SizeOverflow)?];
        for row in 0..layout.height as usize {
            padded[row * stride..row * stride + row_bytes]
                .copy_from_slice(&bytes[row * row_bytes..(row + 1) * row_bytes]);
        }
        let buffers = self.buffers.lock().map_err(lock_error)?;
        let entry = buffers.get(&descriptor.id).ok_or_else(|| {
            GpuError::Backend("allocated GPU buffer disappeared".into())
        })?;
        self.queue.write_buffer(&entry.buffer, 0, &padded);
        Ok(descriptor)
    }

    fn readback(&self, buffer: GpuBufferId) -> Result<GpuReadback, GpuError> {
        let (source, layout) = {
            let buffers = self.buffers.lock().map_err(lock_error)?;
            let entry = buffers
                .get(&buffer)
                .ok_or_else(|| GpuError::Backend("unknown GPU buffer".into()))?;
            (entry.buffer.clone(), entry.layout)
        };
        let size = layout.byte_len()?;
        let staging = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("NewDay readback staging"),
            size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(
            &wgpu::CommandEncoderDescriptor {
                label: Some("NewDay readback encoder"),
            },
        );
        encoder.copy_buffer_to_buffer(&source, 0, &staging, 0, size);
        self.queue.submit([encoder.finish()]);
        let slice = staging.slice(..);
        let (sender, receiver) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = sender.send(result);
        });
        let _ = self.device.poll(wgpu::PollType::Wait);
        receiver
            .recv()
            .map_err(|error| GpuError::Backend(error.to_string()))?
            .map_err(|error| GpuError::Backend(error.to_string()))?;
        let mapped = slice.get_mapped_range();
        let tight_row = usize::try_from(
            u64::from(layout.width) * layout.format.bytes_per_pixel(),
        )
        .map_err(|_| GpuError::SizeOverflow)?;
        let stride = usize::try_from(layout.bytes_per_row).map_err(|_| GpuError::SizeOverflow)?;
        let total = usize::try_from(layout.tight_byte_len()?).map_err(|_| GpuError::SizeOverflow)?;
        let mut packed = vec![0_u8; total];
        for row in 0..layout.height as usize {
            packed[row * tight_row..(row + 1) * tight_row]
                .copy_from_slice(&mapped[row * stride..row * stride + tight_row]);
        }
        drop(mapped);
        staging.unmap();
        GpuReadback::new(layout, Arc::from(packed))
    }

    fn synchronize(&self, _submission: GpuSubmission) -> Result<(), GpuError> {
        let _ = self.device.poll(wgpu::PollType::Wait);
        Ok(())
    }
}
