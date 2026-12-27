//! Graph-aware ROI tile execution with a CPU scheduler, bounded cache and explicit GPU residency.

use std::{
    collections::{BTreeMap, VecDeque},
    fmt,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
};

use crate::{
    engine::{cache::TileCache, plan_tiles, EngineError, Halo, Rect},
    gpu::{
        GpuBackend, GpuBufferDescriptor, GpuBufferLayout, GpuError, GpuKernelParameters,
        GpuPixelFormat, GpuSubmission,
    },
    graph::{CacheKey, GraphError, Node, NodeId, ProcessingGraph, Quality, Roi},
    scheduler::{CpuScheduler, JobHandle, TaskError, TaskPriority},
};

#[derive(Debug, Clone, PartialEq)]
pub struct TileRgba32f {
    pub roi: Roi,
    pixels: Vec<[f32; 4]>,
}

impl TileRgba32f {
    pub fn new(roi: Roi, pixels: Vec<[f32; 4]>) -> Result<Self, TileExecutionError> {
        let expected = tile_pixel_count(roi)?;
        if pixels.len() != expected {
            return Err(TileExecutionError::InvalidTileLength {
                expected,
                actual: pixels.len(),
            });
        }
        for (index, pixel) in pixels.iter().enumerate() {
            for (channel, sample) in pixel.iter().enumerate() {
                if !sample.is_finite() {
                    return Err(TileExecutionError::NonFiniteSample { index, channel });
                }
            }
        }
        Ok(Self { roi, pixels })
    }

    pub fn width(&self) -> u32 {
        self.roi.width
    }

    pub fn height(&self) -> u32 {
        self.roi.height
    }

    pub fn pixels(&self) -> &[[f32; 4]] {
        &self.pixels
    }

    pub fn pixel_at(&self, x: u32, y: u32) -> Option<[f32; 4]> {
        if x < self.roi.x || y < self.roi.y {
            return None;
        }
        let local_x = x - self.roi.x;
        let local_y = y - self.roi.y;
        if local_x >= self.roi.width || local_y >= self.roi.height {
            return None;
        }
        let index = (local_y as usize)
            .checked_mul(self.roi.width as usize)?
            .checked_add(local_x as usize)?;
        self.pixels.get(index).copied()
    }

    fn crop(&self, roi: Roi) -> Result<Self, TileExecutionError> {
        let mut pixels = Vec::with_capacity(tile_pixel_count(roi)?);
        for y in roi.y..roi.y + roi.height {
            for x in roi.x..roi.x + roi.width {
                pixels.push(self.pixel_at(x, y).ok_or(
                    TileExecutionError::InvalidTileRegion { expected: roi, actual: self.roi },
                )?);
            }
        }
        Self::new(roi, pixels)
    }
    fn to_le_bytes(&self) -> Result<Arc<[u8]>, TileExecutionError> {
        let byte_count = self
            .pixels
            .len()
            .checked_mul(16)
            .ok_or(TileExecutionError::SizeOverflow)?;
        let mut bytes = Vec::with_capacity(byte_count);
        for pixel in &self.pixels {
            for sample in pixel {
                bytes.extend_from_slice(&sample.to_le_bytes());
            }
        }
        Ok(Arc::from(bytes))
    }

    fn from_le_bytes(roi: Roi, bytes: &[u8]) -> Result<Self, TileExecutionError> {
        let pixels = tile_pixel_count(roi)?;
        let expected = pixels
            .checked_mul(16)
            .ok_or(TileExecutionError::SizeOverflow)?;
        if bytes.len() != expected {
            return Err(TileExecutionError::InvalidTileLength {
                expected,
                actual: bytes.len(),
            });
        }
        let (chunks, remainder) = bytes.as_chunks::<16>();
        if !remainder.is_empty() || chunks.len() != pixels {
            return Err(TileExecutionError::InvalidTileLength {
                expected,
                actual: chunks.len() * 16 + remainder.len(),
            });
        }
        let mut output = Vec::with_capacity(pixels);
        for (index, chunk) in chunks.iter().enumerate() {
            let mut pixel = [0.0_f32; 4];
            for (channel, sample) in pixel.iter_mut().enumerate() {
                let offset = channel * 4;
                let raw: [u8; 4] = chunk[offset..offset + 4]
                    .try_into()
                    .map_err(|_| TileExecutionError::InvalidCacheEntry)?;
                *sample = f32::from_le_bytes(raw);
                if !sample.is_finite() {
                    return Err(TileExecutionError::NonFiniteSample { index, channel });
                }
            }
            output.push(pixel);
        }
        Self::new(roi, output)
    }
}

fn tile_pixel_count(roi: Roi) -> Result<usize, TileExecutionError> {
    if roi.width == 0 || roi.height == 0 || roi.scale_milli == 0 {
        return Err(TileExecutionError::Graph(GraphError::InvalidRoi));
    }
    (roi.width as usize)
        .checked_mul(roi.height as usize)
        .ok_or(TileExecutionError::SizeOverflow)
}

#[derive(Debug, Clone, PartialEq)]
pub struct TileInput {
    pub node: NodeId,
    pub image: TileRgba32f,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TileExecutionError {
    Graph(GraphError),
    Engine(EngineError),
    Task(TaskError),
    Gpu(GpuError),
    MissingNodeFingerprint(NodeId),
    MissingOperation(String),
    Source(String),
    Operation(String),
    InvalidTileLength { expected: usize, actual: usize },
    InvalidTileRegion { expected: Roi, actual: Roi },
    InvalidCacheEntry,
    NonFiniteSample { index: usize, channel: usize },
    Cancelled,
    CachePoisoned,
    SizeOverflow,
    UnsupportedGpuTile,
}

impl fmt::Display for TileExecutionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for TileExecutionError {}

impl From<GraphError> for TileExecutionError {
    fn from(value: GraphError) -> Self {
        Self::Graph(value)
    }
}

impl From<EngineError> for TileExecutionError {
    fn from(value: EngineError) -> Self {
        Self::Engine(value)
    }
}

impl From<TaskError> for TileExecutionError {
    fn from(value: TaskError) -> Self {
        Self::Task(value)
    }
}

impl From<GpuError> for TileExecutionError {
    fn from(value: GpuError) -> Self {
        Self::Gpu(value)
    }
}

pub trait TileSource: Send + Sync {
    fn load(
        &self,
        node: &Node,
        roi: Roi,
        cancellation: &crate::scheduler::CancellationToken,
    ) -> Result<TileRgba32f, TileExecutionError>;
}

pub trait TileOperation: Send + Sync {
    fn process(
        &self,
        node: &Node,
        output_roi: Roi,
        inputs: &[TileInput],
        cancellation: &crate::scheduler::CancellationToken,
    ) -> Result<TileRgba32f, TileExecutionError>;
}

#[derive(Debug, Clone)]
pub struct GraphTileRequest {
    pub output: NodeId,
    pub image_width: u32,
    pub image_height: u32,
    pub roi: Roi,
    pub tile_width: u32,
    pub tile_height: u32,
    pub quality: Quality,
    pub priority: TaskPriority,
    pub source_fingerprint: [u8; 32],
    pub color_context_fingerprint: [u8; 32],
    /// Canonical upstream digests supplied by the graph/document serializer.
    pub upstream_fingerprints: BTreeMap<NodeId, [u8; 32]>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GraphTileResult {
    pub tiles: Vec<TileRgba32f>,
    pub cache_hits: usize,
    pub computed_tiles: usize,
}

pub struct GraphTileExecutor {
    scheduler: Arc<CpuScheduler>,
    cache: Arc<Mutex<TileCache>>,
    source: Arc<dyn TileSource>,
    operations: BTreeMap<String, Arc<dyn TileOperation>>,
}

impl GraphTileExecutor {
    pub fn new(
        scheduler: Arc<CpuScheduler>,
        cache: Arc<Mutex<TileCache>>,
        source: Arc<dyn TileSource>,
        operations: BTreeMap<String, Arc<dyn TileOperation>>,
    ) -> Self {
        Self {
            scheduler,
            cache,
            source,
            operations,
        }
    }

    pub fn execute(
        &self,
        graph: Arc<ProcessingGraph>,
        request: GraphTileRequest,
    ) -> Result<GraphTileResult, TileExecutionError> {
        validate_request(&graph, &request)?;
        let required = graph.required_rois(request.output, request.roi)?;
        for id in required.keys() {
            if !request.upstream_fingerprints.contains_key(id) {
                return Err(TileExecutionError::MissingNodeFingerprint(*id));
            }
            let node = graph.node(*id).ok_or(GraphError::UnknownNode(*id))?;
            if !node.inputs.is_empty() && !self.operations.contains_key(&node.operation) {
                return Err(TileExecutionError::MissingOperation(node.operation.clone()));
            }
        }

        let relative_tiles = plan_tiles(
            request.roi.width,
            request.roi.height,
            request.tile_width,
            request.tile_height,
            Halo::default(),
        )?;
        let mut handles: VecDeque<JobHandle<Result<TileRgba32f, TileExecutionError>>> =
            VecDeque::with_capacity(relative_tiles.len());
        let cache_hits = Arc::new(AtomicUsize::new(0));
        let computed_tiles = Arc::new(AtomicUsize::new(0));

        for tile in relative_tiles {
            let tile_roi = Roi {
                x: request.roi.x.checked_add(tile.output.x)
                    .ok_or(TileExecutionError::SizeOverflow)?,
                y: request.roi.y.checked_add(tile.output.y)
                    .ok_or(TileExecutionError::SizeOverflow)?,
                width: tile.output.width,
                height: tile.output.height,
                scale_milli: request.roi.scale_milli,
            };
            let graph = Arc::clone(&graph);
            let source = Arc::clone(&self.source);
            let cache = Arc::clone(&self.cache);
            let operations = self.operations.clone();
            let request = request.clone();
            let cache_hits = Arc::clone(&cache_hits);
            let computed_tiles = Arc::clone(&computed_tiles);
            handles.push_back(self.scheduler.schedule(request.priority, move |token| {
                if token.is_cancelled() {
                    return Err(TileExecutionError::Cancelled);
                }
                let mut per_tile = graph.required_rois(request.output, tile_roi)?;
                clip_required_rois(
                    &mut per_tile,
                    request.image_width,
                    request.image_height,
                )?;
                let context = EvaluationContext {
                    graph: &graph,
                    required: &per_tile,
                    request: &request,
                    source: source.as_ref(),
                    operations: &operations,
                    cache: &cache,
                    cancellation: &token,
                    cache_hits: &cache_hits,
                    computed_tiles: &computed_tiles,
                };
                evaluate_node(request.output, &context)
            }));
        }

        let mut tiles = Vec::with_capacity(handles.len());
        let mut first_error = None;
        while let Some(handle) = handles.pop_front() {
            match handle.wait() {
                Ok(Ok(tile)) => tiles.push(tile),
                Ok(Err(error)) => {
                    if first_error.is_none() {
                        first_error = Some(error);
                    }
                    for pending in &handles {
                        pending.cancel();
                    }
                }
                Err(error) => {
                    if first_error.is_none() {
                        first_error = Some(TileExecutionError::Task(error));
                    }
                    for pending in &handles {
                        pending.cancel();
                    }
                }
            }
        }
        if let Some(error) = first_error {
            return Err(error);
        }
        Ok(GraphTileResult {
            tiles,
            cache_hits: cache_hits.load(Ordering::Relaxed),
            computed_tiles: computed_tiles.load(Ordering::Relaxed),
        })
    }

    pub fn clear_cache(&self) -> Result<(), TileExecutionError> {
        self.cache
            .lock()
            .map_err(|_| TileExecutionError::CachePoisoned)?
            .clear();
        Ok(())
    }
}

fn validate_request(
    graph: &ProcessingGraph,
    request: &GraphTileRequest,
) -> Result<(), TileExecutionError> {
    if request.image_width == 0
        || request.image_height == 0
        || request.tile_width == 0
        || request.tile_height == 0
        || request.roi.scale_milli == 0
        || request.roi.width == 0
        || request.roi.height == 0
        || u64::from(request.roi.x) + u64::from(request.roi.width)
            > u64::from(request.image_width)
        || u64::from(request.roi.y) + u64::from(request.roi.height)
            > u64::from(request.image_height)
    {
        return Err(TileExecutionError::Graph(GraphError::InvalidRoi));
    }
    graph.topological_order()?;
    graph.node(request.output).ok_or(GraphError::UnknownNode(request.output))?;
    Ok(())
}

fn clip_required_rois(
    required: &mut BTreeMap<NodeId, Roi>,
    width: u32,
    height: u32,
) -> Result<(), TileExecutionError> {
    let bounds = Rect {
        x: 0,
        y: 0,
        width,
        height,
    };
    for roi in required.values_mut() {
        let clipped = Rect {
            x: roi.x,
            y: roi.y,
            width: roi.width,
            height: roi.height,
        }
        .intersect(bounds);
        if clipped.width == 0 || clipped.height == 0 {
            return Err(TileExecutionError::Graph(GraphError::InvalidRoi));
        }
        roi.x = clipped.x;
        roi.y = clipped.y;
        roi.width = clipped.width;
        roi.height = clipped.height;
    }
    Ok(())
}

struct EvaluationContext<'a> {
    graph: &'a ProcessingGraph,
    required: &'a BTreeMap<NodeId, Roi>,
    request: &'a GraphTileRequest,
    source: &'a dyn TileSource,
    operations: &'a BTreeMap<String, Arc<dyn TileOperation>>,
    cache: &'a Arc<Mutex<TileCache>>,
    cancellation: &'a crate::scheduler::CancellationToken,
    cache_hits: &'a AtomicUsize,
    computed_tiles: &'a AtomicUsize,
}

fn evaluate_node(
    id: NodeId,
    context: &EvaluationContext<'_>,
) -> Result<TileRgba32f, TileExecutionError> {
    if context.cancellation.is_cancelled() {
        return Err(TileExecutionError::Cancelled);
    }
    let node = context.graph.node(id).ok_or(GraphError::UnknownNode(id))?.clone();
    let roi = *context.required.get(&id).ok_or(GraphError::UnknownNode(id))?;
    let key = CacheKey {
        source_fingerprint: context.request.source_fingerprint,
        node: id,
        upstream_fingerprint: *context
            .request
            .upstream_fingerprints
            .get(&id)
            .ok_or(TileExecutionError::MissingNodeFingerprint(id))?,
        parameter_fingerprint: node.parameter_fingerprint,
        algorithm_version: node.algorithm_version,
        roi,
        quality: context.request.quality,
        color_context_fingerprint: context.request.color_context_fingerprint,
    };
    if let Some(bytes) = context
        .cache
        .lock()
        .map_err(|_| TileExecutionError::CachePoisoned)?
        .get(&key)
    {
        context.cache_hits.fetch_add(1, Ordering::Relaxed);
        return TileRgba32f::from_le_bytes(roi, &bytes);
    }

    let output = if node.inputs.is_empty() {
        context.source.load(&node, roi, context.cancellation)?
    } else {
        let mut inputs = Vec::with_capacity(node.inputs.len());
        for input_id in &node.inputs {
            let image = evaluate_node(*input_id, context)?;
            inputs.push(TileInput { node: *input_id, image });
        }
        if !node.enabled {
            if inputs.len() != 1 {
                return Err(TileExecutionError::Operation(
                    "a disabled non-source node must have exactly one input".into(),
                ));
            }
            inputs[0].image.crop(roi)?
        } else {
            let operation = context
                .operations
                .get(&node.operation)
                .ok_or_else(|| TileExecutionError::MissingOperation(node.operation.clone()))?;
            operation.process(&node, roi, &inputs, context.cancellation)?
        }
    };
    if output.roi != roi {
        return Err(TileExecutionError::InvalidTileRegion {
            expected: roi,
            actual: output.roi,
        });
    }
    if context.cancellation.is_cancelled() {
        return Err(TileExecutionError::Cancelled);
    }
    let bytes = output.to_le_bytes()?;
    context
        .cache
        .lock()
        .map_err(|_| TileExecutionError::CachePoisoned)?
        .insert(key, bytes);
    context.computed_tiles.fetch_add(1, Ordering::Relaxed);
    Ok(output)
}

/// A GPU tile remains device-resident until the caller explicitly requests readback.
/// Repeated dispatches operate on the same backend-owned buffer.
pub struct GpuResidentTile {
    backend: Arc<dyn GpuBackend>,
    descriptor: GpuBufferDescriptor,
    roi: Roi,
    last_submission: Option<GpuSubmission>,
    released: bool,
}

impl GpuResidentTile {
    pub fn upload(
        backend: Arc<dyn GpuBackend>,
        tile: &TileRgba32f,
    ) -> Result<Self, TileExecutionError> {
        let layout = GpuBufferLayout::tight(tile.width(), tile.height(), GpuPixelFormat::Rgba32Float)?;
        let capabilities = backend.capabilities();
        capabilities.validate_storage_bytes(layout.byte_len()?)?;
        let descriptor = backend.upload(layout, &tile.to_le_bytes()?)?;
        if descriptor.layout != layout || descriptor.adapter != backend.adapter_id() {
            let _ = backend.release(descriptor.id);
            return Err(TileExecutionError::UnsupportedGpuTile);
        }
        Ok(Self {
            backend,
            descriptor,
            roi: tile.roi,
            last_submission: None,
            released: false,
        })
    }

    pub fn adapter_id(&self) -> crate::gpu::AdapterId {
        self.descriptor.adapter
    }

    pub fn dispatch_exposure(&mut self, stops: f32) -> Result<(), TileExecutionError> {
        let submission = self.backend.dispatch(
            self.descriptor.id,
            GpuKernelParameters::Exposure { stops },
        )?;
        self.last_submission = Some(submission);
        Ok(())
    }

    pub fn readback(self) -> Result<TileRgba32f, TileExecutionError> {
        if let Some(submission) = self.last_submission {
            self.backend.synchronize(submission)?;
        }
        let readback = self.backend.readback(self.descriptor.id)?;
        if readback.layout != self.descriptor.layout {
            return Err(TileExecutionError::UnsupportedGpuTile);
        }
        let tile = TileRgba32f::from_le_bytes(self.roi, &readback.bytes)?;
        self.backend.release(self.descriptor.id)?;
        self.released = true;
        Ok(tile)
    }
}

impl Drop for GpuResidentTile {
    fn drop(&mut self) {
        if !self.released {
            let _ = self.backend.release(self.descriptor.id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        graph::{RoiHalo},
        scheduler::CancellationToken,
    };
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct ConstantSource {
        calls: AtomicUsize,
    }

    impl TileSource for ConstantSource {
        fn load(
            &self,
            _: &Node,
            roi: Roi,
            cancellation: &CancellationToken,
        ) -> Result<TileRgba32f, TileExecutionError> {
            if cancellation.is_cancelled() {
                return Err(TileExecutionError::Cancelled);
            }
            self.calls.fetch_add(1, Ordering::Relaxed);
            let count = tile_pixel_count(roi)?;
            TileRgba32f::new(roi, vec![[0.2, 0.4, 1.5, 0.25]; count])
        }
    }

    struct DoubleRgb;

    impl TileOperation for DoubleRgb {
        fn process(
            &self,
            _: &Node,
            output_roi: Roi,
            inputs: &[TileInput],
            cancellation: &CancellationToken,
        ) -> Result<TileRgba32f, TileExecutionError> {
            let input = inputs
                .first()
                .ok_or_else(|| TileExecutionError::Operation("missing input".into()))?;
            let count = tile_pixel_count(output_roi)?;
            let mut pixels = Vec::with_capacity(count);
            for y in output_roi.y..output_roi.y + output_roi.height {
                for x in output_roi.x..output_roi.x + output_roi.width {
                    if cancellation.is_cancelled() {
                        return Err(TileExecutionError::Cancelled);
                    }
                    let mut pixel = input
                        .image
                        .pixel_at(x, y)
                        .ok_or_else(|| TileExecutionError::Operation("input ROI misses output".into()))?;
                    for sample in &mut pixel[..3] {
                        *sample *= 2.0;
                    }
                    pixels.push(pixel);
                }
            }
            TileRgba32f::new(output_roi, pixels)
        }
    }

    fn test_graph() -> Arc<ProcessingGraph> {
        let mut graph = ProcessingGraph::default();
        graph.insert(Node {
            id: NodeId(1),
            inputs: vec![],
            operation: "source".into(),
            parameter_fingerprint: [1; 32],
            algorithm_version: 1,
            enabled: true,
            input_halo: RoiHalo::default(),
        }).unwrap();
        graph.insert(Node {
            id: NodeId(2),
            inputs: vec![NodeId(1)],
            operation: "double-rgb".into(),
            parameter_fingerprint: [2; 32],
            algorithm_version: 1,
            enabled: true,
            input_halo: RoiHalo { left: 1, top: 1, right: 1, bottom: 1 },
        }).unwrap();
        Arc::new(graph)
    }

    fn request() -> GraphTileRequest {
        GraphTileRequest {
            output: NodeId(2),
            image_width: 5,
            image_height: 3,
            roi: Roi { x: 0, y: 0, width: 5, height: 3, scale_milli: 1000 },
            tile_width: 2,
            tile_height: 2,
            quality: Quality::Preview,
            priority: TaskPriority::Interactive,
            source_fingerprint: [3; 32],
            color_context_fingerprint: [4; 32],
            upstream_fingerprints: BTreeMap::from([(NodeId(1), [5; 32]), (NodeId(2), [6; 32])]),
        }
    }

    fn executor(source: Arc<ConstantSource>) -> GraphTileExecutor {
        GraphTileExecutor::new(
            Arc::new(CpuScheduler::new(2).unwrap()),
            Arc::new(Mutex::new(TileCache::new(1_000_000))),
            source,
            BTreeMap::from([("double-rgb".into(), Arc::new(DoubleRgb) as Arc<dyn TileOperation>)]),
        )
    }

    #[test]
    fn schedules_roi_tiles_crops_halo_and_caches_intermediates() {
        let source = Arc::new(ConstantSource { calls: AtomicUsize::new(0) });
        let executor = executor(Arc::clone(&source));
        let graph = test_graph();
        let first = executor.execute(Arc::clone(&graph), request()).unwrap();
        assert_eq!(first.tiles.len(), 6);
        assert_eq!(source.calls.load(Ordering::Relaxed), 6);
        assert_eq!(first.computed_tiles, 12);
        for tile in &first.tiles {
            assert_eq!(tile.pixels().len(), (tile.width() * tile.height()) as usize);
            assert!(tile.pixels().iter().all(|p| *p == [0.4, 0.8, 3.0, 0.25]));
        }
        let second = executor.execute(graph, request()).unwrap();
        assert_eq!(second.tiles, first.tiles);
        assert_eq!(second.cache_hits, 12);
        assert_eq!(source.calls.load(Ordering::Relaxed), 6);
    }

    #[test]
    fn rejects_missing_canonical_fingerprints_before_scheduling() {
        let source = Arc::new(ConstantSource { calls: AtomicUsize::new(0) });
        let executor = executor(Arc::clone(&source));
        let mut req = request();
        req.upstream_fingerprints.remove(&NodeId(1));
        assert_eq!(
            executor.execute(test_graph(), req).err(),
            Some(TileExecutionError::MissingNodeFingerprint(NodeId(1)))
        );
        assert_eq!(source.calls.load(Ordering::Relaxed), 0);
    }
}

#[cfg(all(test, feature = "gpu-wgpu"))]
mod wgpu_residency_tests {
    use super::*;
    use crate::gpu_wgpu::WgpuBackend;

    #[test]
    fn repeated_gpu_dispatches_keep_intermediate_tile_resident_until_readback() {
        let backend = match WgpuBackend::request(true) {
            Ok(backend) => backend,
            Err(GpuError::AdapterUnavailable) => return,
            Err(error) => panic!("GPU initialization failed: {error}"),
        };
        let source = TileRgba32f::new(
            Roi { x: 0, y: 0, width: 2, height: 2, scale_milli: 1000 },
            vec![[0.1, 0.2, 2.0, 0.25]; 4],
        ).unwrap();
        let mut resident = GpuResidentTile::upload(backend, &source).unwrap();
        resident.dispatch_exposure(1.0).unwrap();
        resident.dispatch_exposure(1.0).unwrap();
        let output = resident.readback().unwrap();
        assert_eq!(output.pixels(), &[[0.4, 0.8, 8.0, 0.25]; 4]);
    }
}
