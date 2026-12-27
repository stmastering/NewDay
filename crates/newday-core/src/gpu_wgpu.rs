//! Optional concrete GPU backend powered by wgpu.
//!
//! Device creation is fallible and remains opt-in via the `gpu-wgpu` feature.

use std::collections::BTreeMap;
use std::num::NonZeroU64;
use std::sync::{Arc, Mutex};
use wgpu::util::DeviceExt;

use crate::gpu::{AdapterId, GpuBackend, GpuBufferDescriptor, GpuBufferId, GpuBufferLayout, GpuCapabilities, GpuError, GpuPixelFormat, GpuReadback, GpuSubmission};

struct BufferEntry { buffer: wgpu::Buffer, layout: GpuBufferLayout }
pub struct WgpuBackend {
    adapter_id: AdapterId, device: wgpu::Device, queue: wgpu::Queue, capabilities: GpuCapabilities,
    buffers: Mutex<BTreeMap<GpuBufferId, BufferEntry>>, next_buffer_id: Mutex<u64>, next_submission: Mutex<u64>,
}

impl WgpuBackend {
    pub fn request(force_fallback_adapter: bool) -> Result<Arc<Self>, GpuError> { pollster::block_on(Self::request_async(force_fallback_adapter)) }
    pub async fn request_async(force_fallback_adapter: bool) -> Result<Arc<Self>, GpuError> {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
        let adapter = instance.request_adapter(&wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::HighPerformance, force_fallback_adapter, compatible_surface: None }).await.map_err(|_| GpuError::AdapterUnavailable)?;
        let limits = adapter.limits();
        let required_limits = wgpu::Limits::downlevel_defaults().using_resolution(limits.clone()).using_alignment(limits.clone());
        let (device, queue) = adapter.request_device(&wgpu::DeviceDescriptor { label: Some("NewDay GPU device"), required_features: wgpu::Features::empty(), required_limits, memory_hints: wgpu::MemoryHints::MemoryUsage, trace: wgpu::Trace::Off }).await.map_err(|e| GpuError::DeviceRequestFailed(e.to_string()))?;
        let info = adapter.get_info();
        let capabilities = GpuCapabilities { max_buffer_size: limits.max_buffer_size, max_storage_buffer_binding_size: u64::from(limits.max_storage_buffer_binding_size), max_workgroups_per_dimension: limits.max_compute_workgroups_per_dimension, supports_f32_storage: true };
        capabilities.validate()?;
        Ok(Arc::new(Self { adapter_id: stable_adapter_id(&info), device, queue, capabilities, buffers: Mutex::new(BTreeMap::new()), next_buffer_id: Mutex::new(1), next_submission: Mutex::new(1) }))
    }

    /// Multiply RGB by 2^stops in-place while preserving alpha and unclipped HDR values.
    pub fn apply_exposure(&self, buffer_id: GpuBufferId, stops: f32) -> Result<GpuSubmission, GpuError> {
        if !stops.is_finite() { return Err(GpuError::Backend("exposure stops must be finite".into())); }
        let multiplier = 2.0_f32.powf(stops);
        if !multiplier.is_finite() { return Err(GpuError::Backend("exposure multiplier overflow".into())); }
        let (buffer, layout) = {
            let buffers = self.buffers.lock().map_err(lock_error)?;
            let entry = buffers.get(&buffer_id).ok_or_else(|| GpuError::Backend("unknown GPU buffer".into()))?;
            if entry.layout.format != GpuPixelFormat::Rgba32Float || u64::from(entry.layout.width) * 16 != entry.layout.bytes_per_row { return Err(GpuError::Backend("exposure requires tightly packed Rgba32Float rows".into())); }
            (entry.buffer.clone(), entry.layout)
        };
        let params = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("NewDay exposure parameters"), contents: bytemuck::bytes_of(&ExposureParams { multiplier, pixel_count: layout.width.checked_mul(layout.height).ok_or(GpuError::SizeOverflow)?, width: layout.width, _padding: 0 }), usage: wgpu::BufferUsages::UNIFORM });
        let shader = self.device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("NewDay exposure shader"), source: wgpu::ShaderSource::Wgsl(EXPOSURE_WGSL.into()) });
        let bind_group_layout = self.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("NewDay exposure bindings"), entries: &[
                wgpu::BindGroupLayoutEntry { binding: 0, visibility: wgpu::ShaderStages::COMPUTE, ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: false }, has_dynamic_offset: false, min_binding_size: NonZeroU64::new(layout.byte_len()?) }, count: None },
                wgpu::BindGroupLayoutEntry { binding: 1, visibility: wgpu::ShaderStages::COMPUTE, ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: NonZeroU64::new(16) }, count: None },
            ],
        });
        let pipeline_layout = self.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("NewDay exposure pipeline layout"), bind_group_layouts: &[Some(&bind_group_layout)], push_constant_ranges: &[] });
        let pipeline = self.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor { label: Some("NewDay exposure pipeline"), layout: Some(&pipeline_layout), module: &shader, entry_point: Some("main"), compilation_options: wgpu::PipelineCompilationOptions::default(), cache: None });
        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("NewDay exposure bind group"), layout: &bind_group_layout, entries: &[wgpu::BindGroupEntry { binding: 0, resource: buffer.as_entire_binding() }, wgpu::BindGroupEntry { binding: 1, resource: params.as_entire_binding() }] });
        let workgroups_x = layout.width.div_ceil(64);
        let workgroups_y = layout.height;
        if workgroups_x > self.capabilities.max_workgroups_per_dimension || workgroups_y > self.capabilities.max_workgroups_per_dimension {
            return Err(GpuError::Backend("exposure dispatch exceeds adapter workgroup limits".into()));
        }
        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("NewDay exposure encoder") });
        { let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("NewDay exposure pass"), timestamp_writes: None }); pass.set_pipeline(&pipeline); pass.set_bind_group(0, &bind_group, &[]); pass.dispatch_workgroups(workgroups_x, workgroups_y, 1); }
        self.queue.submit([encoder.finish()]);
        let mut next = self.next_submission.lock().map_err(lock_error)?; let submission = GpuSubmission { sequence: *next }; *next = next.checked_add(1).ok_or(GpuError::SizeOverflow)?; Ok(submission)
    }
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct ExposureParams { multiplier: f32, pixel_count: u32, width: u32, _padding: u32 }
const EXPOSURE_WGSL: &str = r#"
struct Pixels { values: array<vec4<f32>> };
struct Params { multiplier: f32, pixel_count: u32, width: u32, _padding: u32 };
@group(0) @binding(0) var<storage, read_write> pixels: Pixels;
@group(0) @binding(1) var<uniform> params: Params;
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let index = gid.y * 64u * params.width + gid.x;
    if (index < params.pixel_count) { let p = pixels.values[index]; pixels.values[index] = vec4<f32>(p.rgb * params.multiplier, p.a); }
}
"#;

fn stable_adapter_id(info: &wgpu::AdapterInfo) -> AdapterId { let mut h = 0xcbf2_9ce4_8422_2325_u64; for b in info.name.bytes().chain(info.vendor.to_le_bytes()).chain(info.device.to_le_bytes()) { h ^= u64::from(b); h = h.wrapping_mul(0x0000_0100_0000_01b3); } AdapterId(h) }
fn lock_error(_: std::sync::PoisonError<impl Sized>) -> GpuError { GpuError::Backend("GPU resource lock poisoned".into()) }

impl GpuBackend for WgpuBackend {
    fn adapter_id(&self) -> AdapterId { self.adapter_id }
    fn capabilities(&self) -> GpuCapabilities { self.capabilities }
    fn allocate(&self, layout: GpuBufferLayout) -> Result<GpuBufferDescriptor, GpuError> {
        layout.validate()?; let bytes = layout.byte_len()?; self.capabilities.validate_storage_bytes(bytes)?;
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor { label: Some("NewDay tile"), size: bytes, usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let mut next = self.next_buffer_id.lock().map_err(lock_error)?; let id = GpuBufferId(*next); *next = next.checked_add(1).ok_or(GpuError::SizeOverflow)?;
        self.buffers.lock().map_err(lock_error)?.insert(id, BufferEntry { buffer, layout }); Ok(GpuBufferDescriptor { id, adapter: self.adapter_id, layout, allocation_bytes: bytes })
    }
    fn release(&self, id: GpuBufferId) -> Result<(), GpuError> { self.buffers.lock().map_err(lock_error)?.remove(&id).ok_or_else(|| GpuError::Backend("unknown GPU buffer".into()))?; Ok(()) }
    fn upload(&self, layout: GpuBufferLayout, bytes: &[u8]) -> Result<GpuBufferDescriptor, GpuError> {
        layout.validate()?; let expected = usize::try_from(layout.tight_byte_len()?).map_err(|_| GpuError::SizeOverflow)?;
        if bytes.len() != expected { return Err(GpuError::InvalidReadbackLength { expected, actual: bytes.len() }); }
        let descriptor = self.allocate(layout)?; let row = usize::try_from(u64::from(layout.width) * layout.format.bytes_per_pixel()).map_err(|_| GpuError::SizeOverflow)?; let stride = usize::try_from(layout.bytes_per_row).map_err(|_| GpuError::SizeOverflow)?; let total = usize::try_from(layout.byte_len()?).map_err(|_| GpuError::SizeOverflow)?; let mut padded = vec![0_u8; total];
        for y in 0..layout.height as usize { padded[y * stride..y * stride + row].copy_from_slice(&bytes[y * row..(y + 1) * row]); }
        let buffers = self.buffers.lock().map_err(lock_error)?; let entry = buffers.get(&descriptor.id).ok_or_else(|| GpuError::Backend("allocated buffer disappeared".into()))?; self.queue.write_buffer(&entry.buffer, 0, &padded); Ok(descriptor)
    }
    fn readback(&self, id: GpuBufferId) -> Result<GpuReadback, GpuError> {
        let (source, layout) = { let map = self.buffers.lock().map_err(lock_error)?; let e = map.get(&id).ok_or_else(|| GpuError::Backend("unknown GPU buffer".into()))?; (e.buffer.clone(), e.layout) };
        let size = layout.byte_len()?; let staging = self.device.create_buffer(&wgpu::BufferDescriptor { label: Some("NewDay readback"), size, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("NewDay readback encoder") }); encoder.copy_buffer_to_buffer(&source, 0, &staging, 0, size); self.queue.submit([encoder.finish()]);
        let slice = staging.slice(..); let (tx, rx) = std::sync::mpsc::channel(); slice.map_async(wgpu::MapMode::Read, move |r| { let _ = tx.send(r); }); let _ = self.device.poll(wgpu::PollType::Wait);
        rx.recv().map_err(|e| GpuError::Backend(e.to_string()))?.map_err(|e| GpuError::Backend(e.to_string()))?; let mapped = slice.get_mapped_range();
        let row = usize::try_from(u64::from(layout.width) * layout.format.bytes_per_pixel()).map_err(|_| GpuError::SizeOverflow)?; let stride = usize::try_from(layout.bytes_per_row).map_err(|_| GpuError::SizeOverflow)?; let total = usize::try_from(layout.tight_byte_len()?).map_err(|_| GpuError::SizeOverflow)?; let mut packed = vec![0_u8; total];
        for y in 0..layout.height as usize { packed[y * row..(y + 1) * row].copy_from_slice(&mapped[y * stride..y * stride + row]); } drop(mapped); staging.unmap(); GpuReadback::new(layout, Arc::from(packed))
    }
    fn synchronize(&self, _: GpuSubmission) -> Result<(), GpuError> { let _ = self.device.poll(wgpu::PollType::Wait); Ok(()) }
}

#[cfg(test)]
mod tests {
    use super::*; use crate::engine::LinearRgbImage;
    #[test]
    fn fallback_adapter_matches_cpu_exposure_without_clamping_hdr() {
        let gpu = match WgpuBackend::request(true) { Ok(g) => g, Err(GpuError::AdapterUnavailable) => return, Err(e) => panic!("GPU init failed: {e}") };
        let pixels = [[0.18_f32, 0.5, 2.0, 1.0], [-0.25, 1.25, 4.0, 0.5]];
        let bytes: Vec<u8> = pixels.iter().flat_map(|p| p.iter().flat_map(|v| v.to_ne_bytes())).collect();
        let layout = GpuBufferLayout::tight(2, 1, GpuPixelFormat::Rgba32Float).unwrap(); let buffer = gpu.upload(layout, &bytes).unwrap();
        let submission = gpu.apply_exposure(buffer.id, 1.0).unwrap(); gpu.synchronize(submission).unwrap(); let output = gpu.readback(buffer.id).unwrap();
        let mut cpu = LinearRgbImage::new(2, 1, vec![[0.18, 0.5, 2.0], [-0.25, 1.25, 4.0]]).unwrap(); cpu.apply_exposure(1.0).unwrap();
        for (i, chunk) in output.bytes.chunks_exact(4).enumerate() { let got = f32::from_ne_bytes(chunk.try_into().unwrap()); let p = i / 4; let c = i % 4; let want = if c == 3 { pixels[p][3] } else { cpu.pixels()[p][c] }; assert!((got - want).abs() <= 1e-6, "{got} != {want}"); }
        gpu.release(buffer.id).unwrap();
    }
}