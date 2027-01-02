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
    gpu::{GpuBufferLayout, GpuError, GpuKernelParameters, GpuPixelFormat},
    gpu_allocation_budget::GpuAllocationKind,
    gpu_cache::{GpuCacheRetirementQueue, GpuResidentCache},
    gpu_residency::{GpuResidentAllocation, GpuResidentCachePin, GpuResidentReadLease},
    gpu_retirement::{GpuDeviceOwner, RetirementQueueError, RetirementTicket},
    graph::{CacheKey, GraphError, Node, NodeId, ProcessingGraph, Quality, Roi},
    scheduler::{CpuScheduler, JobHandle, TaskError, TaskPriority},
};

#[derive(Debug, Clone, PartialEq)]
pub struct TileRgba32f {
    pub roi: Roi,
    pixels: Vec<[f32; 4]>,
    /// Per-pixel validity plane (1 = usable sample, 0 = masked/invalid).
    /// Kept separate from alpha: alpha remains image data, not a geometry mask.
    validity: Vec<u8>,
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
        let validity = vec![1; expected];
        Ok(Self {
            roi,
            pixels,
            validity,
        })
    }

    /// Construct a tile with an explicit per-pixel validity plane.
    /// The validity plane is row-major and must contain exactly one 0/1 byte per pixel.
    pub fn new_with_validity(
        roi: Roi,
        pixels: Vec<[f32; 4]>,
        validity: Vec<u8>,
    ) -> Result<Self, TileExecutionError> {
        let expected = tile_pixel_count(roi)?;
        if pixels.len() != expected {
            return Err(TileExecutionError::InvalidTileLength {
                expected,
                actual: pixels.len(),
            });
        }
        if validity.len() != expected {
            return Err(TileExecutionError::InvalidValidityLength {
                expected,
                actual: validity.len(),
            });
        }
        if validity.iter().any(|value| *value > 1) {
            return Err(TileExecutionError::InvalidValidityValue);
        }
        for (index, pixel) in pixels.iter().enumerate() {
            for (channel, sample) in pixel.iter().enumerate() {
                if !sample.is_finite() {
                    return Err(TileExecutionError::NonFiniteSample { index, channel });
                }
            }
        }
        Ok(Self {
            roi,
            pixels,
            validity,
        })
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

    /// Row-major validity plane. A zero marks a masked sample that consumers must exclude.
    pub fn validity(&self) -> &[u8] {
        &self.validity
    }

    pub fn has_invalid_pixels(&self) -> bool {
        self.validity.contains(&0)
    }

    pub fn is_pixel_valid(&self, x: u32, y: u32) -> Option<bool> {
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
        self.validity.get(index).map(|value| *value != 0)
    }

    fn apply_input_validity(&mut self, inputs: &[TileInput]) -> Result<(), TileExecutionError> {
        if inputs.is_empty() {
            return Ok(());
        }
        for local_y in 0..self.roi.height {
            for local_x in 0..self.roi.width {
                let x = self
                    .roi
                    .x
                    .checked_add(local_x)
                    .ok_or(TileExecutionError::SizeOverflow)?;
                let y = self
                    .roi
                    .y
                    .checked_add(local_y)
                    .ok_or(TileExecutionError::SizeOverflow)?;
                let index = local_y as usize * self.roi.width as usize + local_x as usize;
                // Preserve invalidity introduced by the operation itself, then intersect
                // it with every upstream validity plane.
                let mut valid = self.validity[index] != 0;
                for input in inputs {
                    valid &= input.image.is_pixel_valid(x, y).ok_or(
                        TileExecutionError::InvalidTileRegion {
                            expected: self.roi,
                            actual: input.image.roi,
                        },
                    )?;
                }
                self.validity[index] = u8::from(valid);
            }
        }
        Ok(())
    }

    /// Read a pixel only when its geometry/sample validity bit is set.
    pub fn valid_pixel_at(&self, x: u32, y: u32) -> Option<[f32; 4]> {
        self.is_pixel_valid(x, y)
            .filter(|valid| *valid)
            .and_then(|_| self.pixel_at(x, y))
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
        self.crop_to(roi)
    }

    /// Extract a rectangular region while preserving absolute image coordinates.
    pub fn crop_to(&self, roi: Roi) -> Result<Self, TileExecutionError> {
        if roi.scale_milli != self.roi.scale_milli {
            return Err(TileExecutionError::InvalidTileRegion {
                expected: roi,
                actual: self.roi,
            });
        }
        let right = roi
            .x
            .checked_add(roi.width)
            .ok_or(TileExecutionError::SizeOverflow)?;
        let bottom = roi
            .y
            .checked_add(roi.height)
            .ok_or(TileExecutionError::SizeOverflow)?;
        let source_right = self
            .roi
            .x
            .checked_add(self.roi.width)
            .ok_or(TileExecutionError::SizeOverflow)?;
        let source_bottom = self
            .roi
            .y
            .checked_add(self.roi.height)
            .ok_or(TileExecutionError::SizeOverflow)?;
        if roi.width == 0
            || roi.height == 0
            || roi.x < self.roi.x
            || roi.y < self.roi.y
            || right > source_right
            || bottom > source_bottom
        {
            return Err(TileExecutionError::InvalidTileRegion {
                expected: roi,
                actual: self.roi,
            });
        }
        let mut pixels = Vec::with_capacity(tile_pixel_count(roi)?);
        for y in roi.y..bottom {
            for x in roi.x..right {
                pixels.push(
                    self.pixel_at(x, y)
                        .ok_or(TileExecutionError::InvalidTileRegion {
                            expected: roi,
                            actual: self.roi,
                        })?,
                );
            }
        }
        let mut validity = Vec::with_capacity(tile_pixel_count(roi)?);
        for y in roi.y..bottom {
            for x in roi.x..right {
                let local_x = x - self.roi.x;
                let local_y = y - self.roi.y;
                let index = local_y as usize * self.roi.width as usize + local_x as usize;
                validity.push(self.validity[index]);
            }
        }
        Self::new_with_validity(roi, pixels, validity)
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

    fn to_cache_bytes(&self) -> Result<Arc<[u8]>, TileExecutionError> {
        let pixel_bytes = self.to_le_bytes()?;
        let mut bytes = Vec::with_capacity(pixel_bytes.len() + self.validity.len());
        bytes.extend_from_slice(&pixel_bytes);
        bytes.extend_from_slice(&self.validity);
        Ok(Arc::from(bytes))
    }

    fn from_cache_bytes(roi: Roi, bytes: &[u8]) -> Result<Self, TileExecutionError> {
        let pixels = tile_pixel_count(roi)?;
        let pixel_bytes = pixels
            .checked_mul(16)
            .ok_or(TileExecutionError::SizeOverflow)?;
        let expected = pixel_bytes
            .checked_add(pixels)
            .ok_or(TileExecutionError::SizeOverflow)?;
        if bytes.len() != expected {
            return Err(TileExecutionError::InvalidTileLength {
                expected,
                actual: bytes.len(),
            });
        }
        let mut tile = Self::from_le_bytes(roi, &bytes[..pixel_bytes])?;
        let validity = bytes[pixel_bytes..].to_vec();
        if validity.iter().any(|value| *value > 1) {
            return Err(TileExecutionError::InvalidValidityValue);
        }
        tile.validity = validity;
        Ok(tile)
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
    InvalidValidityLength { expected: usize, actual: usize },
    InvalidValidityValue,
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

/// A tile operation must use `valid_pixel_at` (or inspect `validity()`) when
/// sampling inputs. Pointwise operations may preserve the corresponding output
/// sample; neighborhood operations must exclude invalid neighbors from their
/// calculations. The executor intersects output validity with every input plane.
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
    /// Identifies source pixels and source geometry/validity metadata; callers must
    /// change it whenever decoded content, crop/orientation or masked regions change.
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
        self.execute_cancellable(
            graph,
            request,
            crate::scheduler::CancellationToken::default(),
        )
    }

    /// Execute a render generation with caller-owned cancellation.
    ///
    /// Cancellation is checked between scheduled tiles and graph nodes. Individual
    /// source/operation implementations also receive the scheduler task token and
    /// should inspect it between bounded rows or other units of work.
    pub fn execute_cancellable(
        &self,
        graph: Arc<ProcessingGraph>,
        request: GraphTileRequest,
        cancellation: crate::scheduler::CancellationToken,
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
                x: request
                    .roi
                    .x
                    .checked_add(tile.output.x)
                    .ok_or(TileExecutionError::SizeOverflow)?,
                y: request
                    .roi
                    .y
                    .checked_add(tile.output.y)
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
            let generation_token = cancellation.clone();
            handles.push_back(self.scheduler.schedule(request.priority, move |token| {
                if token.is_cancelled() || generation_token.is_cancelled() {
                    return Err(TileExecutionError::Cancelled);
                }
                let mut per_tile = graph.required_rois(request.output, tile_roi)?;
                clip_required_rois(&mut per_tile, request.image_width, request.image_height)?;
                let context = EvaluationContext {
                    graph: &graph,
                    required: &per_tile,
                    request: &request,
                    source: source.as_ref(),
                    operations: &operations,
                    cache: &cache,
                    cancellation: &token,
                    generation_cancellation: &generation_token,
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
        if cancellation.is_cancelled() {
            return Err(TileExecutionError::Cancelled);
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
        || u64::from(request.roi.x) + u64::from(request.roi.width) > u64::from(request.image_width)
        || u64::from(request.roi.y) + u64::from(request.roi.height)
            > u64::from(request.image_height)
    {
        return Err(TileExecutionError::Graph(GraphError::InvalidRoi));
    }
    graph.topological_order()?;
    graph
        .node(request.output)
        .ok_or(GraphError::UnknownNode(request.output))?;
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
    generation_cancellation: &'a crate::scheduler::CancellationToken,
    cache_hits: &'a AtomicUsize,
    computed_tiles: &'a AtomicUsize,
}

fn evaluate_node(
    id: NodeId,
    context: &EvaluationContext<'_>,
) -> Result<TileRgba32f, TileExecutionError> {
    if context.cancellation.is_cancelled() || context.generation_cancellation.is_cancelled() {
        return Err(TileExecutionError::Cancelled);
    }
    let node = context
        .graph
        .node(id)
        .ok_or(GraphError::UnknownNode(id))?
        .clone();
    let roi = *context
        .required
        .get(&id)
        .ok_or(GraphError::UnknownNode(id))?;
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
        return TileRgba32f::from_cache_bytes(roi, &bytes);
    }

    let output = if node.inputs.is_empty() {
        context.source.load(&node, roi, context.cancellation)?
    } else {
        let mut inputs = Vec::with_capacity(node.inputs.len());
        for input_id in &node.inputs {
            let image = evaluate_node(*input_id, context)?;
            inputs.push(TileInput {
                node: *input_id,
                image,
            });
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
            let mut output = operation.process(&node, roi, &inputs, context.cancellation)?;
            output.apply_input_validity(&inputs)?;
            output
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
    let bytes = output.to_cache_bytes()?;
    context
        .cache
        .lock()
        .map_err(|_| TileExecutionError::CachePoisoned)?
        .insert(key, bytes);
    context.computed_tiles.fetch_add(1, Ordering::Relaxed);
    Ok(output)
}

/// A resident RGBA32F resource can be either an uploaded source or an intermediate.
enum ResidentResource {
    Source(GpuResidentTile),
    Output(GpuResidentOutput),
}

impl ResidentResource {
    fn allocate_output(&self) -> Result<GpuResidentOutput, TileExecutionError> {
        match self {
            Self::Source(input) => input.allocate_output(),
            Self::Output(input) => input.allocate_output(),
        }
    }

    fn dispatch_into_prevalidated(
        &mut self,
        output: &mut GpuResidentOutput,
        node: &Node,
        parameters: crate::gpu::GpuKernelParameters,
    ) -> Result<(), TileExecutionError> {
        match self {
            Self::Source(input) => {
                dispatch_resident_kernel(&input.allocation, input.roi, output, node, parameters)
            }
            Self::Output(input) => {
                dispatch_resident_kernel(&input.allocation, input.roi, output, node, parameters)
            }
        }
    }

    fn readback_snapshot(&self) -> Result<TileRgba32f, TileExecutionError> {
        match self {
            Self::Source(input) => input.readback_snapshot(),
            Self::Output(output) => output.readback_snapshot(),
        }
    }
}

/// A GPU tile remains device-resident until the caller explicitly requests readback.
#[derive(Debug)]
pub struct GpuResidentTile {
    allocation: GpuResidentAllocation,
    roi: Roi,
}

impl GpuResidentTile {
    pub fn upload(device: &GpuDeviceOwner, tile: &TileRgba32f) -> Result<Self, TileExecutionError> {
        // GPU buffers currently carry RGBA only. Refuse masked input rather than silently
        // dropping the validity plane on upload/readback or after a GPU cache hit.
        if tile.has_invalid_pixels() {
            return Err(TileExecutionError::UnsupportedGpuTile);
        }
        let _device_work = device.acquire_work_guard().ok_or_else(|| {
            device
                .refresh_device_state()
                .map(TileExecutionError::Gpu)
                .unwrap_or(TileExecutionError::UnsupportedGpuTile)
        })?;
        let backend = device.backend();
        let layout =
            GpuBufferLayout::tight(tile.width(), tile.height(), GpuPixelFormat::Rgba32Float)?;
        backend
            .capabilities()
            .validate_storage_bytes(layout.byte_len()?)?;
        let mut reservation = device
            .reserve_allocation(layout, GpuAllocationKind::Upload)
            .map_err(|error| {
                TileExecutionError::Operation(format!("GPU allocation admission failed: {error}"))
            })?;
        let descriptor = backend.upload(layout, &tile.to_le_bytes()?)?;
        if descriptor.layout != layout
            || descriptor.adapter != backend.adapter_id()
            || descriptor.allocation_bytes < layout.byte_len()?
        {
            if backend.release(descriptor.id).is_err() {
                drop(reservation.into_resource_charge());
            }
            return Err(TileExecutionError::UnsupportedGpuTile);
        }
        if let Err(error) = reservation.reconcile_descriptor(&descriptor) {
            if backend.release(descriptor.id).is_err() {
                drop(reservation.into_resource_charge());
            }
            return Err(TileExecutionError::Operation(format!(
                "GPU descriptor rejected: {error}"
            )));
        }
        Ok(Self {
            allocation: device.create_allocation(descriptor, reservation.into_resource_charge()),
            roi: tile.roi,
        })
    }

    pub fn adapter_id(&self) -> crate::gpu::AdapterId {
        self.allocation.adapter_id()
    }

    /// Device-side resource metadata; no host pixel data is exposed.
    pub fn layout(&self) -> GpuBufferLayout {
        self.allocation.layout()
    }

    pub fn roi(&self) -> Roi {
        self.roi
    }

    /// Dispatch a registered operation in-place on this resident buffer.
    /// Callers must ensure that no other consumer needs the input value.
    pub fn dispatch_operation(
        &mut self,
        node: &Node,
        registry: &crate::gpu_graph::GpuOperationRegistry,
        parameters: &crate::gpu_graph::GpuGraphParameters,
    ) -> Result<(), TileExecutionError> {
        let _device_work = self
            .allocation
            .acquire_device_work()
            .ok_or_else(|| unavailable_allocation_error(&self.allocation))?;
        if !node.enabled || node.inputs.len() != 1 {
            return Err(TileExecutionError::UnsupportedGpuTile);
        }
        let kernel_parameters = registry
            .parameters_for(node, parameters)
            .map_err(|error| TileExecutionError::Operation(error.to_string()))?;
        let _read_lease = self
            .allocation
            .acquire_read_lease()
            .map_err(|error| TileExecutionError::Operation(error.message()))?;
        let submission = self
            .allocation
            .backend()
            .dispatch(self.allocation.descriptor().id, kernel_parameters)?;
        self.allocation
            .record_submission(submission)
            .map_err(|error| TileExecutionError::Operation(error.message()))?;
        Ok(())
    }

    /// Backward-compatible low-level exposure primitive.
    pub fn dispatch_exposure(&mut self, stops: f32) -> Result<(), TileExecutionError> {
        let _device_work = self
            .allocation
            .acquire_device_work()
            .ok_or_else(|| unavailable_allocation_error(&self.allocation))?;
        let _read_lease = self
            .allocation
            .acquire_read_lease()
            .map_err(|error| TileExecutionError::Operation(error.message()))?;
        let submission = self.allocation.backend().dispatch(
            self.allocation.descriptor().id,
            GpuKernelParameters::Exposure { stops },
        )?;
        self.allocation
            .record_submission(submission)
            .map_err(|error| TileExecutionError::Operation(error.message()))?;
        Ok(())
    }

    pub fn allocate_output(&self) -> Result<GpuResidentOutput, TileExecutionError> {
        allocate_resident_output(&self.allocation, self.roi)
    }

    /// Keep a typed, fingerprint-validated operation result in a new GPU buffer.
    pub fn dispatch_into(
        &mut self,
        output: &mut GpuResidentOutput,
        node: &Node,
        registry: &crate::gpu_graph::GpuOperationRegistry,
        parameters: &crate::gpu_graph::GpuGraphParameters,
    ) -> Result<(), TileExecutionError> {
        let kernel_parameters = registry
            .parameters_for(node, parameters)
            .map_err(|error| TileExecutionError::Operation(error.to_string()))?;
        dispatch_resident_kernel(&self.allocation, self.roi, output, node, kernel_parameters)
    }

    /// Transfer this unique resident tile into the owning device's retirement queue.
    ///
    /// The caller must drop all leases/cache pins and retain no aliases first.
    pub fn retire(
        self,
        device: &GpuDeviceOwner,
    ) -> Result<RetirementTicket, (Self, RetirementQueueError)> {
        let Self { allocation, roi } = self;
        match device.retire(allocation) {
            Ok(ticket) => Ok(ticket),
            Err((allocation, error)) => Err((Self { allocation, roi }, error)),
        }
    }

    /// Copy the current contents to host memory without retiring this allocation.
    /// The tile remains usable by later GPU passes or cache hits.
    pub fn readback_snapshot(&self) -> Result<TileRgba32f, TileExecutionError> {
        readback_resident_snapshot(&self.allocation, self.roi)
    }

    pub fn readback(self) -> Result<TileRgba32f, TileExecutionError> {
        readback_resident(&self.allocation, self.roi)
    }
}

/// An intermediate output resource which can feed another out-of-place pass.
#[derive(Debug)]
pub struct GpuResidentOutput {
    allocation: GpuResidentAllocation,
    roi: Roi,
}

fn unavailable_allocation_error(allocation: &GpuResidentAllocation) -> TileExecutionError {
    allocation
        .device_lost_error()
        .map(TileExecutionError::Gpu)
        .unwrap_or(TileExecutionError::UnsupportedGpuTile)
}

fn readback_resident(
    allocation: &GpuResidentAllocation,
    roi: Roi,
) -> Result<TileRgba32f, TileExecutionError> {
    let _device_work = allocation
        .acquire_device_work()
        .ok_or_else(|| unavailable_allocation_error(allocation))?;
    allocation.prepare_readback()?;
    let readback = allocation.backend().readback(allocation.descriptor().id)?;
    if readback.layout != allocation.layout() {
        return Err(TileExecutionError::UnsupportedGpuTile);
    }
    let tile = TileRgba32f::from_le_bytes(roi, &readback.bytes)?;
    allocation.release()?;
    Ok(tile)
}

/// Read a stable host snapshot while preserving the resident allocation for reuse.
///
/// The caller may keep the allocation in the GPU cache after this operation. The
/// read lease prevents retirement while pending submissions are synchronized and
/// the backend copies the contents to host memory.
fn readback_resident_snapshot(
    allocation: &GpuResidentAllocation,
    roi: Roi,
) -> Result<TileRgba32f, TileExecutionError> {
    let _device_work = allocation
        .acquire_device_work()
        .ok_or_else(|| unavailable_allocation_error(allocation))?;
    let _read_lease = allocation
        .acquire_read_lease()
        .map_err(|error| TileExecutionError::Operation(error.message()))?;
    allocation.synchronize_for_snapshot()?;
    let readback = allocation.backend().readback(allocation.descriptor().id)?;
    if readback.layout != allocation.layout() {
        return Err(TileExecutionError::UnsupportedGpuTile);
    }
    TileRgba32f::from_le_bytes(roi, &readback.bytes)
}

fn allocate_resident_output(
    input: &GpuResidentAllocation,
    roi: Roi,
) -> Result<GpuResidentOutput, TileExecutionError> {
    let _device_work = input
        .acquire_device_work()
        .ok_or_else(|| unavailable_allocation_error(input))?;
    let mut reservation = input
        .reserve_sibling_allocation(GpuAllocationKind::Buffer)
        .map_err(|error| {
            TileExecutionError::Operation(format!("GPU allocation admission failed: {error}"))
        })?;
    let descriptor = input.backend().allocate(input.layout())?;
    // Never release a duplicate ID: it aliases the still-live input allocation.
    if descriptor.id == input.descriptor().id {
        drop(reservation);
        return Err(TileExecutionError::UnsupportedGpuTile);
    }
    if descriptor.layout != input.layout()
        || descriptor.adapter != input.adapter_id()
        || descriptor.allocation_bytes < input.layout().byte_len()?
    {
        if input.backend().release(descriptor.id).is_err() {
            drop(reservation.into_resource_charge());
        }
        return Err(TileExecutionError::UnsupportedGpuTile);
    }
    if let Err(error) = reservation.reconcile_descriptor(&descriptor) {
        if input.backend().release(descriptor.id).is_err() {
            drop(reservation.into_resource_charge());
        }
        return Err(TileExecutionError::Operation(format!(
            "GPU descriptor rejected: {error}"
        )));
    }
    Ok(GpuResidentOutput {
        allocation: input.create_sibling_allocation(descriptor, reservation.into_resource_charge()),
        roi,
    })
}

fn dispatch_resident_kernel(
    input: &GpuResidentAllocation,
    roi: Roi,
    output: &mut GpuResidentOutput,
    node: &Node,
    kernel_parameters: crate::gpu::GpuKernelParameters,
) -> Result<(), TileExecutionError> {
    if !Arc::ptr_eq(input.device_activity(), output.allocation.device_activity()) {
        return Err(TileExecutionError::UnsupportedGpuTile);
    }
    let _device_work = input
        .acquire_device_work()
        .ok_or_else(|| unavailable_allocation_error(input))?;
    if !node.enabled || node.inputs.len() != 1 {
        return Err(TileExecutionError::Operation(
            "GPU tile operation requires an enabled unary graph node".into(),
        ));
    }
    if input.descriptor().id == output.allocation.descriptor().id
        || input.adapter_id() != output.allocation.adapter_id()
        || input.device_generation() != output.allocation.device_generation()
        || input.layout() != output.allocation.layout()
        || roi != output.roi
    {
        return Err(TileExecutionError::UnsupportedGpuTile);
    }

    // Acquire the source lease first, followed by an output lease. A retiring
    // allocation is rejected before the queue accepts any work.
    let _input_lease = input
        .acquire_read_lease()
        .map_err(|error| TileExecutionError::Operation(error.message()))?;
    let _output_lease = output
        .allocation
        .acquire_read_lease()
        .map_err(|error| TileExecutionError::Operation(error.message()))?;

    let submission = input.backend().dispatch_into(
        input.descriptor().id,
        output.allocation.descriptor().id,
        kernel_parameters,
    )?;

    // Register the accepted command on both allocations before releasing
    // either lease. If either accounting operation fails, quarantine both
    // allocations so final-owner cleanup must prove completion before release.
    if let Err(input_error) = input.record_submission(submission) {
        let input_quarantine = input.quarantine_submission(submission);
        let output_quarantine = output.allocation.quarantine_submission(submission);
        return Err(TileExecutionError::Operation(format!(
            "accepted GPU submission {} input tracking failed ({input_error}); quarantine input={input_quarantine:?}, output={output_quarantine:?}",
            submission.sequence
        )));
    }
    if let Err(output_error) = output.allocation.record_submission(submission) {
        let input_quarantine = input.quarantine_submission(submission);
        let output_quarantine = output.allocation.quarantine_submission(submission);
        return Err(TileExecutionError::Operation(format!(
            "accepted GPU submission {} output tracking failed ({output_error}); quarantine input={input_quarantine:?}, output={output_quarantine:?}",
            submission.sequence
        )));
    }
    Ok(())
}

impl GpuResidentOutput {
    /// Allocate the next graph output while keeping this intermediate resident.
    pub fn allocate_output(&self) -> Result<GpuResidentOutput, TileExecutionError> {
        allocate_resident_output(&self.allocation, self.roi)
    }

    pub fn adapter_id(&self) -> crate::gpu::AdapterId {
        self.allocation.adapter_id()
    }

    pub fn layout(&self) -> GpuBufferLayout {
        self.allocation.layout()
    }

    pub fn roi(&self) -> Roi {
        self.roi
    }

    /// Dispatch another registered unary operation into a distinct resident output.
    pub fn dispatch_into(
        &mut self,
        output: &mut GpuResidentOutput,
        node: &Node,
        registry: &crate::gpu_graph::GpuOperationRegistry,
        parameters: &crate::gpu_graph::GpuGraphParameters,
    ) -> Result<(), TileExecutionError> {
        let kernel_parameters = registry
            .parameters_for(node, parameters)
            .map_err(|error| TileExecutionError::Operation(error.to_string()))?;
        dispatch_resident_kernel(&self.allocation, self.roi, output, node, kernel_parameters)
    }

    /// Transfer this unique intermediate into the owning device's retirement queue.
    pub fn retire(
        self,
        device: &GpuDeviceOwner,
    ) -> Result<RetirementTicket, (Self, RetirementQueueError)> {
        let Self { allocation, roi } = self;
        match device.retire(allocation) {
            Ok(ticket) => Ok(ticket),
            Err((allocation, error)) => Err((Self { allocation, roi }, error)),
        }
    }

    /// Copy the current contents to host memory without retiring this allocation.
    /// The output remains usable by later GPU passes or cache hits.
    pub fn readback_snapshot(&self) -> Result<TileRgba32f, TileExecutionError> {
        readback_resident_snapshot(&self.allocation, self.roi)
    }

    pub fn readback(self) -> Result<TileRgba32f, TileExecutionError> {
        readback_resident(&self.allocation, self.roi)
    }
}

/// Execute a GPU-resident unary chain for one RGBA32F tile.
/// Complete, caller-supplied identity for the same cache contract used by the CPU graph executor.
#[derive(Debug, Clone)]
pub struct GpuLinearChainCacheIdentity {
    pub source_fingerprint: [u8; 32],
    pub upstream_fingerprints: BTreeMap<NodeId, [u8; 32]>,
    pub quality: Quality,
    pub color_context_fingerprint: [u8; 32],
}

pub struct GpuLinearChainExecutor {
    device: Arc<GpuDeviceOwner>,
    cache: Mutex<GpuResidentCache>,
    retirement: GpuCacheRetirementQueue,
}

impl GpuLinearChainExecutor {
    /// Construct with a bounded 256 MiB GPU-resident intermediate cache.
    pub fn new(device: GpuDeviceOwner) -> Self {
        Self::with_cache_capacity(device, 256 * 1024 * 1024)
    }

    pub fn with_cache_capacity(device: GpuDeviceOwner, capacity_bytes: u64) -> Self {
        Self::with_shared_cache_capacity(Arc::new(device), capacity_bytes)
    }

    /// Construct an executor that shares the lifecycle-managed device owner.
    /// The owner remains alive until this executor and its resident resources retire.
    pub fn from_shared(device: Arc<GpuDeviceOwner>) -> Self {
        Self::with_shared_cache_capacity(device, 256 * 1024 * 1024)
    }

    pub fn with_shared_cache_capacity(device: Arc<GpuDeviceOwner>, capacity_bytes: u64) -> Self {
        let generation = device.generation();
        Self {
            device,
            cache: Mutex::new(GpuResidentCache::new(generation, capacity_bytes)),
            retirement: GpuCacheRetirementQueue::new(generation),
        }
    }

    /// Invalidate this executor after the native GPU device is reported lost.
    pub fn invalidate_device(&self) {
        self.device.invalidate();
    }

    /// Retry allocations retained after cache eviction. A deferred allocation is
    /// expected while a consumer still owns a resident handle, pin or read lease.
    pub fn retry_cache_retirements(
        &self,
    ) -> Result<crate::gpu_cache::GpuCacheRetirementPoll, crate::gpu_cache::GpuCacheRetirementError>
    {
        self.retirement.retry_pending(&self.device)
    }

    /// Remove all cache entries and transfer their allocations to deferred retirement.
    pub fn clear_cache(&self) -> Result<(), TileExecutionError> {
        let evicted = self
            .cache
            .lock()
            .map_err(|_| TileExecutionError::CachePoisoned)?
            .clear();
        for allocation in evicted {
            self.retirement
                .retire_or_defer(&self.device, allocation)
                .map_err(|(_, error)| {
                    TileExecutionError::Operation(format!("GPU cache retirement failed: {error:?}"))
                })?;
        }
        Ok(())
    }

    /// Invalidate and retire all resident cache entries after terminal device loss.
    ///
    /// The executor is generation-bound and cannot reuse these allocations. Any
    /// external pins, leases or submissions remain protected by the retirement
    /// queue and are retried through the existing deferred-retirement path.
    fn retire_after_device_loss(&self) -> Result<(), TileExecutionError> {
        self.invalidate_device();
        self.clear_cache()?;
        self.device.poll_retirements().map_err(|error| {
            TileExecutionError::Operation(format!("GPU retirement poll failed: {error}"))
        })?;
        self.retry_cache_retirements().map_err(|error| {
            TileExecutionError::Operation(format!("GPU cache retirement retry failed: {error:?}"))
        })?;
        self.device.poll_retirements().map_err(|error| {
            TileExecutionError::Operation(format!("GPU retirement poll failed: {error}"))
        })?;
        Ok(())
    }

    /// Make room for one physical allocation by evicting cached entries in
    /// deterministic LRU order. Budget charges are released only after the
    /// device retirement queue confirms native release.
    fn ensure_budget_room(&self, layout: GpuBufferLayout) -> Result<(), TileExecutionError> {
        let required = layout.byte_len()?;
        let budget = self.device.allocation_budget();

        // Retry resources that were previously evicted while an external pin,
        // lease or submission still prevented retirement. A later allocation
        // request must make progress even when the cache is now empty.
        self.device.poll_retirements().map_err(|error| {
            TileExecutionError::Operation(format!("GPU retirement poll failed: {error}"))
        })?;
        let retry = self
            .retirement
            .retry_pending(&self.device)
            .map_err(|error| {
                TileExecutionError::Operation(format!(
                    "GPU deferred retirement retry failed: {error:?}"
                ))
            })?;
        if !retry.submitted.is_empty() {
            self.device.poll_retirements().map_err(|error| {
                TileExecutionError::Operation(format!("GPU retirement poll failed: {error}"))
            })?;
        }

        let mut available = budget.available_bytes().map_err(|error| {
            TileExecutionError::Operation(format!("GPU budget query failed: {error}"))
        })?;

        while available < required {
            let evicted = self
                .cache
                .lock()
                .map_err(|_| TileExecutionError::CachePoisoned)?
                .evict_oldest();
            let Some(allocation) = evicted else {
                break;
            };

            self.retirement
                .retire_or_defer(&self.device, allocation)
                .map_err(|(_, error)| {
                    TileExecutionError::Operation(format!("GPU cache eviction failed: {error:?}"))
                })?;

            self.device.poll_retirements().map_err(|error| {
                TileExecutionError::Operation(format!("GPU retirement poll failed: {error}"))
            })?;

            let retry = self
                .retirement
                .retry_pending(&self.device)
                .map_err(|error| {
                    TileExecutionError::Operation(format!(
                        "GPU deferred retirement retry failed: {error:?}"
                    ))
                })?;
            if !retry.submitted.is_empty() {
                self.device.poll_retirements().map_err(|error| {
                    TileExecutionError::Operation(format!("GPU retirement poll failed: {error}"))
                })?;
            }

            available = budget.available_bytes().map_err(|error| {
                TileExecutionError::Operation(format!("GPU budget query failed: {error}"))
            })?;
        }

        if available < required {
            return Err(TileExecutionError::Operation(format!(
                "GPU allocation budget exhausted after deterministic cache eviction: need {required} bytes, {available} available"
            )));
        }
        Ok(())
    }

    /// Execute without caller-owned cancellation.
    pub fn execute(
        &self,
        graph: &ProcessingGraph,
        output: NodeId,
        roi: Roi,
        source: &TileRgba32f,
        registry: &crate::gpu_graph::GpuOperationRegistry,
        parameters: &crate::gpu_graph::GpuGraphParameters,
    ) -> Result<TileRgba32f, GpuLinearChainError> {
        self.execute_cancellable(
            graph,
            output,
            roi,
            source,
            registry,
            parameters,
            crate::scheduler::CancellationToken::default(),
        )
    }

    /// Existing uncached execution path retained for callers without canonical cache identity.
    #[allow(clippy::too_many_arguments)]
    pub fn execute_cancellable(
        &self,
        graph: &ProcessingGraph,
        output: NodeId,
        roi: Roi,
        source: &TileRgba32f,
        registry: &crate::gpu_graph::GpuOperationRegistry,
        parameters: &crate::gpu_graph::GpuGraphParameters,
        cancellation: crate::scheduler::CancellationToken,
    ) -> Result<TileRgba32f, GpuLinearChainError> {
        self.execute_inner(
            graph,
            output,
            roi,
            source,
            registry,
            parameters,
            cancellation,
            None,
        )
    }

    /// Execute with the bounded resident cache. Identity fields are supplied by the
    /// graph/document layer and are never synthesized from partial node state.
    #[allow(clippy::too_many_arguments)]
    pub fn execute_cached(
        &self,
        graph: &ProcessingGraph,
        output: NodeId,
        roi: Roi,
        source: &TileRgba32f,
        registry: &crate::gpu_graph::GpuOperationRegistry,
        parameters: &crate::gpu_graph::GpuGraphParameters,
        identity: &GpuLinearChainCacheIdentity,
    ) -> Result<TileRgba32f, GpuLinearChainError> {
        self.execute_cancellable_cached(
            graph,
            output,
            roi,
            source,
            registry,
            parameters,
            identity,
            crate::scheduler::CancellationToken::default(),
        )
    }

    /// Run the GPU chain first and fall back exactly once to the CPU graph executor
    /// only when the backend returns a typed terminal device-loss error.
    ///
    /// The caller supplies CPU operations separately through `GraphTileExecutor`.
    /// CPU request identity must match the GPU cache identity so the fallback cannot
    /// accidentally render a different graph revision, quality or color context.
    #[allow(clippy::too_many_arguments)]
    pub fn execute_with_cpu_fallback(
        &self,
        graph: Arc<ProcessingGraph>,
        output: NodeId,
        roi: Roi,
        source: &TileRgba32f,
        registry: &crate::gpu_graph::GpuOperationRegistry,
        parameters: &crate::gpu_graph::GpuGraphParameters,
        identity: &GpuLinearChainCacheIdentity,
        cpu_executor: &GraphTileExecutor,
        mut cpu_request: GraphTileRequest,
        cancellation: crate::scheduler::CancellationToken,
    ) -> Result<GpuFallbackResult, GpuFallbackError> {
        if cpu_request.output != output
            || cpu_request.roi != roi
            || cpu_request.quality != identity.quality
            || cpu_request.source_fingerprint != identity.source_fingerprint
            || cpu_request.color_context_fingerprint != identity.color_context_fingerprint
            || cpu_request.upstream_fingerprints != identity.upstream_fingerprints
        {
            return Err(GpuFallbackError::CpuRequestMismatch);
        }
        if source.roi != roi {
            return Err(GpuFallbackError::Gpu(
                GpuLinearChainError::SourceRoiMismatch {
                    expected: roi,
                    actual: source.roi,
                },
            ));
        }
        match self.execute_cancellable_cached(
            &graph,
            output,
            roi,
            source,
            registry,
            parameters,
            identity,
            cancellation.clone(),
        ) {
            Ok(tile) => Ok(GpuFallbackResult {
                tile,
                source: GpuFallbackSource::Gpu,
            }),
            Err(error) if cancellation.is_cancelled() => Err(GpuFallbackError::Gpu(error)),
            Err(error) if error.is_device_lost() => {
                if cancellation.is_cancelled() {
                    return Err(GpuFallbackError::Gpu(error));
                }
                self.retire_after_device_loss().map_err(|cleanup_error| {
                    GpuFallbackError::Gpu(GpuLinearChainError::Execution(cleanup_error))
                })?;
                cpu_request.tile_width = roi.width;
                cpu_request.tile_height = roi.height;
                let result = cpu_executor
                    .execute_cancellable(graph, cpu_request, cancellation)
                    .map_err(GpuFallbackError::Cpu)?;
                if result.tiles.len() != 1 {
                    return Err(GpuFallbackError::CpuResultTileCount(result.tiles.len()));
                }
                let tile = result
                    .tiles
                    .into_iter()
                    .next()
                    .expect("checked one CPU tile");
                if tile.roi != roi {
                    return Err(GpuFallbackError::CpuResultRoiMismatch {
                        expected: roi,
                        actual: tile.roi,
                    });
                }
                Ok(GpuFallbackResult {
                    tile,
                    source: GpuFallbackSource::CpuAfterDeviceLoss,
                })
            }
            Err(error) => Err(GpuFallbackError::Gpu(error)),
        }
    }

    /// Cached variant with cooperative cancellation. Cache pins and read leases
    /// remain alive through all downstream submissions and the final snapshot.
    #[allow(clippy::too_many_arguments)]
    pub fn execute_cancellable_cached(
        &self,
        graph: &ProcessingGraph,
        output: NodeId,
        roi: Roi,
        source: &TileRgba32f,
        registry: &crate::gpu_graph::GpuOperationRegistry,
        parameters: &crate::gpu_graph::GpuGraphParameters,
        identity: &GpuLinearChainCacheIdentity,
        cancellation: crate::scheduler::CancellationToken,
    ) -> Result<TileRgba32f, GpuLinearChainError> {
        self.execute_inner(
            graph,
            output,
            roi,
            source,
            registry,
            parameters,
            cancellation,
            Some(identity),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn execute_inner(
        &self,
        graph: &ProcessingGraph,
        output: NodeId,
        roi: Roi,
        source: &TileRgba32f,
        registry: &crate::gpu_graph::GpuOperationRegistry,
        parameters: &crate::gpu_graph::GpuGraphParameters,
        cancellation: crate::scheduler::CancellationToken,
        identity: Option<&GpuLinearChainCacheIdentity>,
    ) -> Result<TileRgba32f, GpuLinearChainError> {
        let order = registry
            .validate_linear_chain(graph, output, roi, parameters)
            .map_err(GpuLinearChainError::Preflight)?;
        if cancellation.is_cancelled() {
            return Err(GpuLinearChainError::Execution(
                TileExecutionError::Cancelled,
            ));
        }
        if let Some(error) = self.device.refresh_device_state() {
            return Err(GpuLinearChainError::Execution(TileExecutionError::Gpu(
                error,
            )));
        }
        if !self.device.is_valid() {
            return Err(GpuLinearChainError::Execution(
                TileExecutionError::UnsupportedGpuTile,
            ));
        }
        if source.roi != roi {
            return Err(GpuLinearChainError::SourceRoiMismatch {
                expected: roi,
                actual: source.roi,
            });
        }

        let mut operations = Vec::new();
        for id in order {
            let node = graph.node(id).ok_or(GpuLinearChainError::Preflight(
                crate::gpu_graph::GpuPreflightError::Graph(crate::graph::GraphError::UnknownNode(
                    id,
                )),
            ))?;
            if !node.enabled || node.inputs.is_empty() {
                continue;
            }
            let kernel_parameters = registry.parameters_for(node, parameters).map_err(|error| {
                GpuLinearChainError::Preflight(crate::gpu_graph::GpuPreflightError::Registry {
                    node: id,
                    error,
                })
            })?;
            operations.push((id, kernel_parameters));
        }
        if cancellation.is_cancelled() {
            return Err(GpuLinearChainError::Execution(
                TileExecutionError::Cancelled,
            ));
        }
        if operations.is_empty() {
            return Ok(source.clone());
        }
        // The current GPU ABI transports RGBA only. Refuse masked inputs before
        // cache lookup as well as upload, so a resident cache hit cannot erase masks.
        if source.has_invalid_pixels() {
            return Err(GpuLinearChainError::Execution(
                TileExecutionError::UnsupportedGpuTile,
            ));
        }

        let allocation_layout =
            GpuBufferLayout::tight(roi.width, roi.height, GpuPixelFormat::Rgba32Float)
                .map_err(|error| GpuLinearChainError::Execution(TileExecutionError::Gpu(error)))?;
        let mut resident: Option<ResidentResource> = None;
        let mut cache_pins: Vec<GpuResidentCachePin> = Vec::new();
        let mut active_leases: Vec<GpuResidentReadLease> = Vec::new();
        for (node_id, expected_parameters) in operations {
            if cancellation.is_cancelled() {
                return Err(GpuLinearChainError::Execution(
                    TileExecutionError::Cancelled,
                ));
            }
            let node = graph.node(node_id).ok_or(GpuLinearChainError::Preflight(
                crate::gpu_graph::GpuPreflightError::Graph(crate::graph::GraphError::UnknownNode(
                    node_id,
                )),
            ))?;

            let key = if let Some(identity) = identity {
                let upstream_fingerprint = *identity.upstream_fingerprints.get(&node_id).ok_or(
                    GpuLinearChainError::Execution(TileExecutionError::MissingNodeFingerprint(
                        node_id,
                    )),
                )?;
                Some(CacheKey {
                    source_fingerprint: identity.source_fingerprint,
                    node: node_id,
                    upstream_fingerprint,
                    parameter_fingerprint: node.parameter_fingerprint,
                    algorithm_version: node.algorithm_version,
                    roi,
                    quality: identity.quality,
                    color_context_fingerprint: identity.color_context_fingerprint,
                })
            } else {
                None
            };

            let cached = if let Some(key) = &key {
                self.cache
                    .lock()
                    .map_err(|_| GpuLinearChainError::Execution(TileExecutionError::CachePoisoned))?
                    .get_with_read_lease(key)
                    .map_err(|error| {
                        GpuLinearChainError::Execution(TileExecutionError::Operation(format!(
                            "GPU cache lookup failed: {error}"
                        )))
                    })?
            } else {
                None
            };

            if let Some((pin, lease)) = cached {
                let allocation = pin.allocation().try_clone_handle().map_err(|error| {
                    GpuLinearChainError::Execution(TileExecutionError::Operation(format!(
                        "GPU cache hit handle could not be retained: {error}"
                    )))
                })?;
                cache_pins.push(pin);
                active_leases.push(lease);
                resident = Some(ResidentResource::Output(GpuResidentOutput {
                    allocation,
                    roi,
                }));
                continue;
            }

            if resident.is_none() {
                self.ensure_budget_room(allocation_layout)
                    .map_err(GpuLinearChainError::Execution)?;
                resident = Some(ResidentResource::Source(
                    GpuResidentTile::upload(&self.device, source)
                        .map_err(GpuLinearChainError::Execution)?,
                ));
            }
            self.ensure_budget_room(allocation_layout)
                .map_err(GpuLinearChainError::Execution)?;
            let mut next = resident
                .as_ref()
                .expect("resident source initialized")
                .allocate_output()
                .map_err(GpuLinearChainError::Execution)?;
            if cancellation.is_cancelled() {
                return Err(GpuLinearChainError::Execution(
                    TileExecutionError::Cancelled,
                ));
            }
            resident
                .as_mut()
                .expect("resident source initialized")
                .dispatch_into_prevalidated(&mut next, node, expected_parameters)
                .map_err(GpuLinearChainError::Execution)?;
            if cancellation.is_cancelled() {
                return Err(GpuLinearChainError::Execution(
                    TileExecutionError::Cancelled,
                ));
            }

            if key.is_some() {
                let lease = next.allocation.acquire_read_lease().map_err(|error| {
                    GpuLinearChainError::Execution(TileExecutionError::Operation(format!(
                        "GPU cache result lease could not be acquired: {error}"
                    )))
                })?;
                active_leases.push(lease);
            }
            if let Some(key) = key {
                let cache_handle = next.allocation.try_clone_handle().map_err(|error| {
                    GpuLinearChainError::Execution(TileExecutionError::Operation(format!(
                        "GPU cache insertion handle could not be retained: {error}"
                    )))
                })?;
                let inserted = self
                    .cache
                    .lock()
                    .map_err(|_| GpuLinearChainError::Execution(TileExecutionError::CachePoisoned))?
                    .insert(key, cache_handle);
                let evicted = match inserted {
                    Ok(evicted) => evicted,
                    Err((rejected, _error)) => vec![rejected],
                };
                for allocation in evicted {
                    self.retirement
                        .retire_or_defer(&self.device, allocation)
                        .map_err(|(_, error)| {
                            GpuLinearChainError::Execution(TileExecutionError::Operation(format!(
                                "GPU cache eviction retirement failed: {error:?}"
                            )))
                        })?;
                }
            }
            resident = Some(ResidentResource::Output(next));
        }

        if cancellation.is_cancelled() {
            return Err(GpuLinearChainError::Execution(
                TileExecutionError::Cancelled,
            ));
        }
        let result = resident
            .as_ref()
            .expect("validated non-empty operation chain")
            .readback_snapshot()
            .map_err(GpuLinearChainError::Execution)?;
        drop(active_leases);
        drop(cache_pins);
        let _ = self.retirement.retry_pending(&self.device);
        Ok(result)
    }
}

/// Failure categories preserve the CPU fallback boundary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GpuLinearChainError {
    Preflight(crate::gpu_graph::GpuPreflightError),
    SourceRoiMismatch { expected: Roi, actual: Roi },
    Execution(TileExecutionError),
}

impl GpuLinearChainError {
    /// True only when the GPU backend reports terminal device loss.
    pub fn is_device_lost(&self) -> bool {
        matches!(
            self,
            Self::Execution(TileExecutionError::Gpu(GpuError::DeviceLost(_)))
        )
    }
}

/// Identifies which executor produced a fallback result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuFallbackSource {
    Gpu,
    CpuAfterDeviceLoss,
}

/// Owns the currently usable GPU executor and replaces it at device-generation
/// boundaries. Every executor is constructed with the exact shared owner returned
/// by the lifecycle coordinator; caches are never reused across generations.
pub struct GpuExecutorGenerationManager {
    capacity_bytes: u64,
    active: Mutex<Option<Arc<GpuLinearChainExecutor>>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GpuExecutorGenerationError {
    LockPoisoned,
    InvalidOwner,
    PreviousCacheRetirement(String),
}

impl fmt::Display for GpuExecutorGenerationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{self:?}")
    }
}

impl std::error::Error for GpuExecutorGenerationError {}

impl GpuExecutorGenerationManager {
    pub fn new(capacity_bytes: u64) -> Self {
        Self {
            capacity_bytes,
            active: Mutex::new(None),
        }
    }

    /// Install a fresh executor for a successfully installed device owner.
    ///
    /// The previous executor is detached first, then its cache entries are sent
    /// through that executor's generation-bound retirement queue. Existing
    /// external executor handles remain bound to the invalidated old owner and
    /// cannot submit work to the replacement device.
    ///
    /// The owner is validated while holding the manager lock so an owner that
    /// was invalidated before replacement cannot become the visible executor.
    pub fn install(
        &self,
        owner: Arc<GpuDeviceOwner>,
    ) -> Result<Arc<GpuLinearChainExecutor>, GpuExecutorGenerationError> {
        let mut active = self
            .active
            .lock()
            .map_err(|_| GpuExecutorGenerationError::LockPoisoned)?;
        if !owner.is_valid() {
            return Err(GpuExecutorGenerationError::InvalidOwner);
        }
        let replacement = Arc::new(GpuLinearChainExecutor::with_shared_cache_capacity(
            owner,
            self.capacity_bytes,
        ));
        let previous = active.replace(Arc::clone(&replacement));
        drop(active);
        if let Some(previous) = previous {
            previous.clear_cache().map_err(|error| {
                GpuExecutorGenerationError::PreviousCacheRetirement(error.to_string())
            })?;
        }
        Ok(replacement)
    }

    /// Return the active executor only while its device generation remains valid.
    pub fn active(
        &self,
    ) -> Result<Option<Arc<GpuLinearChainExecutor>>, GpuExecutorGenerationError> {
        let active = self
            .active
            .lock()
            .map_err(|_| GpuExecutorGenerationError::LockPoisoned)?
            .as_ref()
            .map(Arc::clone);
        Ok(active.filter(|executor| executor.device.is_valid()))
    }

    /// Detach the active executor and explicitly retire its cached allocations.
    pub fn clear(&self) -> Result<(), GpuExecutorGenerationError> {
        let previous = self
            .active
            .lock()
            .map_err(|_| GpuExecutorGenerationError::LockPoisoned)?
            .take();
        if let Some(previous) = previous {
            previous.clear_cache().map_err(|error| {
                GpuExecutorGenerationError::PreviousCacheRetirement(error.to_string())
            })?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct GpuFallbackResult {
    pub tile: TileRgba32f,
    pub source: GpuFallbackSource,
}

/// Errors returned by the one-shot GPU-to-CPU fallback coordinator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GpuFallbackError {
    Gpu(GpuLinearChainError),
    Cpu(TileExecutionError),
    CpuRequestMismatch,
    CpuResultTileCount(usize),
    CpuResultRoiMismatch { expected: Roi, actual: Roi },
}

impl std::fmt::Display for GpuLinearChainError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for GpuLinearChainError {}

#[cfg(test)]
mod gpu_resident_tests {
    use super::*;
    use crate::gpu::{
        AdapterId, GpuBackend, GpuBufferId, GpuCapabilities, GpuKernel, GpuKernelParameters,
        GpuReadback, GpuSubmission,
    };
    use crate::gpu_graph::{GpuGraphParameters, GpuNodeParameters, GpuOperationRegistry};
    use crate::gpu_residency::ResidencyError;
    use crate::gpu_retirement::GpuDeviceOwner;
    use std::collections::BTreeMap;
    use std::sync::atomic::AtomicBool;
    use std::sync::Mutex;

    fn test_device<B: GpuBackend + 'static>(backend: &Arc<B>) -> GpuDeviceOwner {
        let backend: Arc<dyn GpuBackend> = backend.clone();
        GpuDeviceOwner::new(backend)
    }

    fn test_device_with_budget<B: GpuBackend + 'static>(
        backend: &Arc<B>,
        limit_bytes: u64,
    ) -> GpuDeviceOwner {
        let backend: Arc<dyn GpuBackend> = backend.clone();
        GpuDeviceOwner::with_allocation_budget(backend, limit_bytes)
    }

    struct MockGpu {
        buffers: Mutex<BTreeMap<GpuBufferId, (GpuBufferLayout, Vec<u8>)>>,
        next: Mutex<u64>,
        releases: Mutex<Vec<GpuBufferId>>,
        synchronizations: Mutex<Vec<GpuSubmission>>,
        device_lost: AtomicBool,
        fail_dispatch_into: Mutex<bool>,
        lose_on_dispatch_into: Mutex<bool>,
        dispatch_into_calls: AtomicUsize,
        lose_on_dispatch_into_number: Mutex<Option<usize>>,
        fail_allocate: Mutex<bool>,
        fail_readback: Mutex<bool>,
        lose_on_readback: Mutex<bool>,
        cancel_after_dispatch: Mutex<Option<crate::scheduler::CancellationToken>>,
        next_submission: AtomicUsize,
        uploads: AtomicUsize,
        allocations: AtomicUsize,
        readbacks: AtomicUsize,
        dispatches: AtomicUsize,
    }

    impl MockGpu {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                buffers: Mutex::new(BTreeMap::new()),
                next: Mutex::new(1),
                releases: Mutex::new(Vec::new()),
                synchronizations: Mutex::new(Vec::new()),
                device_lost: AtomicBool::new(false),
                fail_dispatch_into: Mutex::new(false),
                lose_on_dispatch_into: Mutex::new(false),
                dispatch_into_calls: AtomicUsize::new(0),
                lose_on_dispatch_into_number: Mutex::new(None),
                fail_allocate: Mutex::new(false),
                fail_readback: Mutex::new(false),
                lose_on_readback: Mutex::new(false),
                cancel_after_dispatch: Mutex::new(None),
                next_submission: AtomicUsize::new(1),
                uploads: AtomicUsize::new(0),
                allocations: AtomicUsize::new(0),
                readbacks: AtomicUsize::new(0),
                dispatches: AtomicUsize::new(0),
            })
        }

        fn buffer(&self, id: GpuBufferId) -> Vec<u8> {
            self.buffers.lock().unwrap().get(&id).unwrap().1.clone()
        }

        fn fail_next_dispatch_into(&self) {
            *self.fail_dispatch_into.lock().unwrap() = true;
        }

        fn lose_device_on_next_dispatch_into(&self) {
            *self.lose_on_dispatch_into.lock().unwrap() = true;
        }

        fn lose_device_on_dispatch_into_number(&self, number: usize) {
            *self.lose_on_dispatch_into_number.lock().unwrap() = Some(number);
        }

        fn fail_next_allocate(&self) {
            *self.fail_allocate.lock().unwrap() = true;
        }

        fn fail_next_readback(&self) {
            *self.fail_readback.lock().unwrap() = true;
        }

        fn lose_device_on_next_readback(&self) {
            *self.lose_on_readback.lock().unwrap() = true;
        }

        fn cancel_after_next_dispatch(&self, token: crate::scheduler::CancellationToken) {
            *self.cancel_after_dispatch.lock().unwrap() = Some(token);
        }

        fn create_buffer(
            &self,
            layout: GpuBufferLayout,
            bytes: Vec<u8>,
        ) -> crate::gpu::GpuBufferDescriptor {
            let mut next = self.next.lock().unwrap();
            let id = GpuBufferId(*next);
            *next += 1;
            self.buffers
                .lock()
                .unwrap()
                .insert(id, (layout, bytes.clone()));
            crate::gpu::GpuBufferDescriptor {
                id,
                adapter: AdapterId(1),
                layout,
                allocation_bytes: layout.byte_len().unwrap(),
            }
        }
    }

    impl GpuBackend for MockGpu {
        fn device_lost_error(&self) -> Option<GpuError> {
            self.device_lost
                .load(Ordering::SeqCst)
                .then(|| GpuError::DeviceLost("injected mock device loss".into()))
        }

        fn adapter_id(&self) -> AdapterId {
            AdapterId(1)
        }

        fn capabilities(&self) -> GpuCapabilities {
            GpuCapabilities {
                max_buffer_size: 1 << 20,
                max_storage_buffer_binding_size: 1 << 20,
                max_workgroups_per_dimension: 65_535,
                supports_f32_storage: true,
            }
        }

        fn allocate(
            &self,
            layout: GpuBufferLayout,
        ) -> Result<crate::gpu::GpuBufferDescriptor, GpuError> {
            self.allocations.fetch_add(1, Ordering::Relaxed);
            if std::mem::take(&mut *self.fail_allocate.lock().unwrap()) {
                return Err(GpuError::Backend("injected allocation failure".into()));
            }
            let len =
                usize::try_from(layout.tight_byte_len()?).map_err(|_| GpuError::SizeOverflow)?;
            Ok(self.create_buffer(layout, vec![0; len]))
        }

        fn release(&self, id: GpuBufferId) -> Result<(), GpuError> {
            self.releases.lock().unwrap().push(id);
            self.buffers.lock().unwrap().remove(&id);
            Ok(())
        }

        fn upload(
            &self,
            layout: GpuBufferLayout,
            bytes: &[u8],
        ) -> Result<crate::gpu::GpuBufferDescriptor, GpuError> {
            self.uploads.fetch_add(1, Ordering::Relaxed);
            let expected =
                usize::try_from(layout.tight_byte_len()?).map_err(|_| GpuError::SizeOverflow)?;
            if bytes.len() != expected {
                return Err(GpuError::InvalidReadbackLength {
                    expected,
                    actual: bytes.len(),
                });
            }
            Ok(self.create_buffer(layout, bytes.to_vec()))
        }

        fn readback(&self, id: GpuBufferId) -> Result<GpuReadback, GpuError> {
            self.readbacks.fetch_add(1, Ordering::Relaxed);
            if std::mem::take(&mut *self.lose_on_readback.lock().unwrap()) {
                self.device_lost.store(true, Ordering::SeqCst);
                return Err(GpuError::DeviceLost(
                    "injected mock device loss during readback".into(),
                ));
            }
            if std::mem::take(&mut *self.fail_readback.lock().unwrap()) {
                return Err(GpuError::Backend("injected readback failure".into()));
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
            params: GpuKernelParameters,
        ) -> Result<GpuSubmission, GpuError> {
            self.dispatches.fetch_add(1, Ordering::Relaxed);
            let stops = match params {
                GpuKernelParameters::Exposure { stops } => stops,
            };
            params.validate()?;
            let multiplier = 2.0_f32.powf(stops);
            let mut buffers = self.buffers.lock().unwrap();
            let (_, bytes) = buffers
                .get_mut(&id)
                .ok_or_else(|| GpuError::Backend("unknown buffer".into()))?;
            apply_exposure_bytes(bytes, multiplier)?;
            Ok(GpuSubmission {
                sequence: u64::try_from(self.next_submission.fetch_add(1, Ordering::Relaxed))
                    .map_err(|_| GpuError::SizeOverflow)?,
            })
        }

        fn dispatch_into(
            &self,
            input: GpuBufferId,
            output: GpuBufferId,
            params: GpuKernelParameters,
        ) -> Result<GpuSubmission, GpuError> {
            self.dispatches.fetch_add(1, Ordering::Relaxed);
            let dispatch_into_call = self.dispatch_into_calls.fetch_add(1, Ordering::Relaxed) + 1;
            let lose_on_number = {
                let mut configured = self.lose_on_dispatch_into_number.lock().unwrap();
                if configured.is_some_and(|number| number == dispatch_into_call) {
                    configured.take().is_some()
                } else {
                    false
                }
            };
            if std::mem::take(&mut *self.lose_on_dispatch_into.lock().unwrap()) || lose_on_number {
                self.device_lost.store(true, Ordering::SeqCst);
                return Err(GpuError::DeviceLost("injected mock device loss".into()));
            }
            if std::mem::take(&mut *self.fail_dispatch_into.lock().unwrap()) {
                return Err(GpuError::Backend("injected dispatch_into failure".into()));
            }
            if input == output {
                return Err(GpuError::Backend("input and output must differ".into()));
            }
            let stops = match params {
                GpuKernelParameters::Exposure { stops } => stops,
            };
            params.validate()?;
            let multiplier = 2.0_f32.powf(stops);
            let mut buffers = self.buffers.lock().unwrap();
            let (input_layout, input_bytes) = buffers
                .get(&input)
                .cloned()
                .ok_or_else(|| GpuError::Backend("unknown input".into()))?;
            let (output_layout, output_bytes) = buffers
                .get_mut(&output)
                .ok_or_else(|| GpuError::Backend("unknown output".into()))?;
            if input_layout != *output_layout || input_bytes.len() != output_bytes.len() {
                return Err(GpuError::Backend("layout mismatch".into()));
            }
            let (source, sr) = input_bytes.as_chunks::<16>();
            let (dest, dr) = output_bytes.as_chunks_mut::<16>();
            if !sr.is_empty() || !dr.is_empty() {
                return Err(GpuError::Backend("invalid RGBA32F payload".into()));
            }
            for (s, d) in source.iter().zip(dest) {
                for channel in 0..3 {
                    let offset = channel * 4;
                    let v =
                        f32::from_le_bytes(s[offset..offset + 4].try_into().unwrap()) * multiplier;
                    d[offset..offset + 4].copy_from_slice(&v.to_le_bytes());
                }
                d[12..16].copy_from_slice(&s[12..16]);
            }
            let submission = GpuSubmission {
                sequence: u64::try_from(self.next_submission.fetch_add(1, Ordering::Relaxed))
                    .map_err(|_| GpuError::SizeOverflow)?,
            };
            drop(buffers);
            if let Some(token) = self.cancel_after_dispatch.lock().unwrap().take() {
                token.cancel();
            }
            Ok(submission)
        }

        fn synchronize(&self, submission: GpuSubmission) -> Result<(), GpuError> {
            self.synchronizations.lock().unwrap().push(submission);
            Ok(())
        }
    }

    fn apply_exposure_bytes(bytes: &mut [u8], multiplier: f32) -> Result<(), GpuError> {
        let (chunks, rest) = bytes.as_chunks_mut::<16>();
        if !rest.is_empty() {
            return Err(GpuError::Backend("invalid RGBA32F payload".into()));
        }
        for chunk in chunks {
            for channel in 0..3 {
                let offset = channel * 4;
                let v =
                    f32::from_le_bytes(chunk[offset..offset + 4].try_into().unwrap()) * multiplier;
                chunk[offset..offset + 4].copy_from_slice(&v.to_le_bytes());
            }
        }
        Ok(())
    }

    struct Exposure;
    impl crate::gpu::GpuGraphOperation for Exposure {
        fn operation_id(&self) -> &'static str {
            "exposure"
        }
        fn kernel(&self) -> GpuKernel {
            GpuKernel::ExposureRgba32Float
        }
    }

    fn roi() -> Roi {
        Roi {
            x: 0,
            y: 0,
            width: 2,
            height: 1,
            scale_milli: 1000,
        }
    }

    fn exposure_node() -> Node {
        Node {
            id: NodeId(2),
            inputs: vec![NodeId(1)],
            operation: "exposure".into(),
            parameter_fingerprint: [2; 32],
            algorithm_version: 1,
            enabled: true,
            input_halo: crate::graph::RoiHalo::default(),
        }
    }

    #[test]
    fn separate_output_dispatch_preserves_input_for_fan_out_and_reads_back_expected_pixels() {
        let backend = MockGpu::new();
        let device = test_device(&backend);
        let tile =
            TileRgba32f::new(roi(), vec![[0.25, 0.5, 1.0, 0.3], [0.1, 0.2, 0.3, 0.7]]).unwrap();
        let mut input = GpuResidentTile::upload(&device, &tile).unwrap();
        let input_id = input.allocation.descriptor().id;
        let mut output = input.allocate_output().unwrap();
        let output_id = output.allocation.descriptor().id;

        let mut registry = GpuOperationRegistry::new();
        registry.register(Arc::new(Exposure)).unwrap();
        let node = exposure_node();
        let mut parameters = GpuGraphParameters::default();
        parameters
            .insert(
                node.id,
                GpuNodeParameters::new(
                    node.parameter_fingerprint,
                    GpuKernelParameters::Exposure { stops: 1.0 },
                )
                .unwrap(),
            )
            .unwrap();

        input
            .dispatch_into(&mut output, &node, &registry, &parameters)
            .unwrap();

        assert_ne!(input_id, output_id);
        assert_eq!(
            backend.buffer(input_id),
            tile.to_le_bytes().unwrap().to_vec()
        );
        let result = output.readback().unwrap();
        assert_eq!(
            result.pixels(),
            &[[0.5, 1.0, 2.0, 0.3], [0.2, 0.4, 0.6, 0.7]]
        );
        assert!(!backend.releases.lock().unwrap().contains(&input_id));
        drop(input);
        assert!(backend.releases.lock().unwrap().contains(&input_id));
    }

    #[test]
    fn resident_snapshot_preserves_allocation_for_later_gpu_work() {
        let backend = MockGpu::new();
        let device = test_device(&backend);
        let tile = TileRgba32f::new(roi(), vec![[0.25, 0.5, 1.0, 0.3]; 2]).unwrap();
        let mut resident = GpuResidentTile::upload(&device, &tile).unwrap();
        let buffer_id = resident.allocation.descriptor().id;

        let first_snapshot = resident.readback_snapshot().unwrap();
        assert_eq!(first_snapshot, tile);
        assert!(!backend.releases.lock().unwrap().contains(&buffer_id));

        resident.dispatch_exposure(1.0).unwrap();
        let second_snapshot = resident.readback_snapshot().unwrap();
        assert_eq!(second_snapshot.pixels(), &[[0.5, 1.0, 2.0, 0.3]; 2]);
        assert!(!backend.releases.lock().unwrap().contains(&buffer_id));

        let final_readback = resident.readback().unwrap();
        assert_eq!(final_readback, second_snapshot);
        assert!(backend.releases.lock().unwrap().contains(&buffer_id));
    }

    #[test]
    fn failed_gpu_dispatch_keeps_input_valid_and_releases_temporary_output() {
        let backend = MockGpu::new();
        let device = test_device(&backend);
        let tile = TileRgba32f::new(roi(), vec![[0.25, 0.5, 1.0, 0.3]; 2]).unwrap();
        let mut input = GpuResidentTile::upload(&device, &tile).unwrap();
        let input_id = input.allocation.descriptor().id;
        let mut output = input.allocate_output().unwrap();
        let output_id = output.allocation.descriptor().id;

        let mut registry = GpuOperationRegistry::new();
        registry.register(Arc::new(Exposure)).unwrap();
        let node = exposure_node();
        let mut parameters = GpuGraphParameters::default();
        parameters
            .insert(
                node.id,
                GpuNodeParameters::new(
                    node.parameter_fingerprint,
                    GpuKernelParameters::Exposure { stops: 1.0 },
                )
                .unwrap(),
            )
            .unwrap();

        backend.fail_next_dispatch_into();
        assert!(input
            .dispatch_into(&mut output, &node, &registry, &parameters)
            .is_err());

        assert_eq!(
            backend.buffer(input_id),
            tile.to_le_bytes().unwrap().to_vec()
        );
        assert!(!backend.releases.lock().unwrap().contains(&input_id));
        drop(output);
        assert!(backend.releases.lock().unwrap().contains(&output_id));
        assert_eq!(
            *backend.synchronizations.lock().unwrap(),
            Vec::<GpuSubmission>::new()
        );
        drop(input);
        assert!(backend.releases.lock().unwrap().contains(&input_id));
    }

    #[test]
    fn dropping_input_after_dispatch_into_synchronizes_before_releasing_input() {
        let backend = MockGpu::new();
        let device = test_device(&backend);
        let tile = TileRgba32f::new(roi(), vec![[1.0, 2.0, 3.0, 1.0]; 2]).unwrap();
        let input = GpuResidentTile::upload(&device, &tile).unwrap();
        let input_id = input.allocation.descriptor().id;
        let output = input.allocate_output().unwrap();
        let output_id = output.allocation.descriptor().id;
        let submission = GpuSubmission { sequence: 10 };
        input.allocation.record_submission(submission).unwrap();
        output.allocation.record_submission(submission).unwrap();

        drop(input);

        assert_eq!(*backend.synchronizations.lock().unwrap(), vec![submission]);
        assert_eq!(*backend.releases.lock().unwrap(), vec![input_id]);
        assert!(!backend.releases.lock().unwrap().contains(&output_id));
        drop(output);
    }

    #[test]
    fn dropping_pending_output_synchronizes_before_releasing_it() {
        let backend = MockGpu::new();
        let device = test_device(&backend);
        let tile = TileRgba32f::new(roi(), vec![[1.0, 2.0, 3.0, 1.0]; 2]).unwrap();
        let input = GpuResidentTile::upload(&device, &tile).unwrap();
        let output = input.allocate_output().unwrap();
        let output_id = output.allocation.descriptor().id;
        let submission = GpuSubmission { sequence: 9 };
        output.allocation.record_submission(submission).unwrap();
        drop(output);

        assert_eq!(*backend.synchronizations.lock().unwrap(), vec![submission]);
        assert_eq!(*backend.releases.lock().unwrap(), vec![output_id]);
    }

    #[test]
    fn accepted_submission_tracking_failure_quarantines_both_allocations() {
        let backend = MockGpu::new();
        let device = test_device(&backend);
        let tile = TileRgba32f::new(roi(), vec![[1.0, 2.0, 3.0, 1.0]; 2]).unwrap();
        let input = GpuResidentTile::upload(&device, &tile).unwrap();
        let output = input.allocate_output().unwrap();
        let input_id = input.allocation.descriptor().id;
        let output_id = output.allocation.descriptor().id;
        let submission = GpuSubmission { sequence: 91 };

        let mut registry = GpuOperationRegistry::new();
        registry.register(Arc::new(Exposure)).unwrap();
        let node = exposure_node();
        let mut parameters = GpuGraphParameters::default();
        parameters
            .insert(
                node.id,
                GpuNodeParameters::new(
                    node.parameter_fingerprint,
                    GpuKernelParameters::Exposure { stops: 1.0 },
                )
                .unwrap(),
            )
            .unwrap();

        // Simulate an accepted command followed by a failed input registration.
        input.allocation.quarantine_submission(submission).unwrap();
        assert_eq!(
            input.allocation.record_submission(submission),
            Err(ResidencyError::DuplicateSubmissionRegistration(submission))
        );
        // Explicit quarantine markers remain visible until retirement has
        // synchronized the queue sequence successfully.
        drop(output);
        drop(input);
        assert!(backend
            .synchronizations
            .lock()
            .unwrap()
            .contains(&submission));
        assert!(backend.releases.lock().unwrap().contains(&input_id));
        assert!(backend.releases.lock().unwrap().contains(&output_id));
    }

    #[test]
    fn retiring_input_rejects_gpu_dispatch_before_queue_submission() {
        let backend = MockGpu::new();
        let device = test_device(&backend);
        let tile = TileRgba32f::new(roi(), vec![[1.0, 2.0, 3.0, 1.0]; 2]).unwrap();
        let mut input = GpuResidentTile::upload(&device, &tile).unwrap();
        let mut output = input.allocate_output().unwrap();
        let mut registry = GpuOperationRegistry::new();
        registry.register(Arc::new(Exposure)).unwrap();
        let node = exposure_node();
        let mut parameters = GpuGraphParameters::default();
        parameters
            .insert(
                node.id,
                GpuNodeParameters::new(
                    node.parameter_fingerprint,
                    GpuKernelParameters::Exposure { stops: 1.0 },
                )
                .unwrap(),
            )
            .unwrap();

        input.allocation.prepare_readback().unwrap();
        assert!(input
            .dispatch_into(&mut output, &node, &registry, &parameters)
            .is_err());
        assert_eq!(backend.dispatches.load(Ordering::Relaxed), 0);
        drop(output);
        drop(input);
    }

    #[test]
    fn invalidated_owner_rejects_submission_through_stale_tile() {
        let backend = MockGpu::new();
        let device = test_device(&backend);
        let tile = TileRgba32f::new(roi(), vec![[0.25, 0.5, 1.0, 0.3]; 2]).unwrap();
        let mut resident = GpuResidentTile::upload(&device, &tile).unwrap();

        device.invalidate();
        assert!(resident.dispatch_exposure(1.0).is_err());
        assert_eq!(backend.dispatches.load(Ordering::Relaxed), 0);
        // Retirement remains allowed so invalidated allocations can be drained.
        assert!(resident.retire(&device).is_ok());
        let _ = device.poll_retirements();
    }

    #[test]
    fn resident_tile_and_output_can_be_retired_through_the_device_owner() {
        let backend = MockGpu::new();
        let backend_trait: Arc<dyn GpuBackend> = backend.clone();
        let device = GpuDeviceOwner::new(Arc::clone(&backend_trait));
        let tile = TileRgba32f::new(roi(), vec![[0.25, 0.5, 1.0, 0.3]; 2]).unwrap();

        let input = GpuResidentTile::upload(&device, &tile).unwrap();
        let output = input.allocate_output().unwrap();
        let input_id = input.allocation.descriptor().id;
        let output_id = output.allocation.descriptor().id;
        let submission = GpuSubmission { sequence: 101 };
        input.allocation.record_submission(submission).unwrap();

        let input_ticket = input
            .retire(&device)
            .unwrap_or_else(|(_, error)| panic!("input retirement failed: {error}"));
        let output_ticket = output
            .retire(&device)
            .unwrap_or_else(|(_, error)| panic!("output retirement failed: {error}"));

        assert_eq!(device.pending_retirements().unwrap(), 2);
        assert!(backend.releases.lock().unwrap().is_empty());

        let poll = device.poll_retirements().unwrap();
        assert_eq!(poll.completed_allocations, 2);
        assert!(device.is_retired(input_ticket).unwrap());
        assert!(device.is_retired(output_ticket).unwrap());
        assert_eq!(*backend.synchronizations.lock().unwrap(), vec![submission]);
        assert_eq!(*backend.releases.lock().unwrap(), vec![input_id, output_id]);
    }

    fn two_pass_graph() -> (ProcessingGraph, Node, Node) {
        let source = Node {
            id: NodeId(1),
            inputs: vec![],
            operation: "source".into(),
            parameter_fingerprint: [1; 32],
            algorithm_version: 1,
            enabled: true,
            input_halo: crate::graph::RoiHalo::default(),
        };
        let first = Node {
            id: NodeId(2),
            inputs: vec![NodeId(1)],
            operation: "exposure".into(),
            parameter_fingerprint: [2; 32],
            algorithm_version: 1,
            enabled: true,
            input_halo: crate::graph::RoiHalo::default(),
        };
        let second = Node {
            id: NodeId(3),
            inputs: vec![NodeId(2)],
            operation: "exposure".into(),
            parameter_fingerprint: [3; 32],
            algorithm_version: 1,
            enabled: true,
            input_halo: crate::graph::RoiHalo::default(),
        };
        let mut graph = ProcessingGraph::default();
        graph.insert(source).unwrap();
        graph.insert(first.clone()).unwrap();
        graph.insert(second.clone()).unwrap();
        (graph, first, second)
    }

    fn two_pass_parameters(first: &Node, second: &Node) -> GpuGraphParameters {
        let mut parameters = GpuGraphParameters::default();
        parameters
            .insert(
                first.id,
                GpuNodeParameters::new(
                    first.parameter_fingerprint,
                    GpuKernelParameters::Exposure { stops: 0.5 },
                )
                .unwrap(),
            )
            .unwrap();
        parameters
            .insert(
                second.id,
                GpuNodeParameters::new(
                    second.parameter_fingerprint,
                    GpuKernelParameters::Exposure { stops: 1.0 },
                )
                .unwrap(),
            )
            .unwrap();
        parameters
    }

    #[test]
    fn linear_chain_uses_one_upload_no_intermediate_readback_and_one_terminal_readback() {
        let backend = MockGpu::new();
        let device = test_device(&backend);
        let (graph, first, second) = two_pass_graph();
        let parameters = two_pass_parameters(&first, &second);
        let source = TileRgba32f::new(roi(), vec![[0.1, 0.2, 0.3, 0.7]; 2]).unwrap();
        let original = source.clone();
        let mut registry = GpuOperationRegistry::new();
        registry.register(Arc::new(Exposure)).unwrap();

        let executor = GpuLinearChainExecutor::new(device);
        let result = executor
            .execute(&graph, NodeId(3), roi(), &source, &registry, &parameters)
            .unwrap();

        let multiplier = 2.0_f32.powf(0.5) * 2.0;
        for pixel in result.pixels() {
            assert!((pixel[0] - 0.1 * multiplier).abs() < 1e-6);
            assert!((pixel[1] - 0.2 * multiplier).abs() < 1e-6);
            assert!((pixel[2] - 0.3 * multiplier).abs() < 1e-6);
            assert_eq!(pixel[3], 0.7);
        }
        assert_eq!(source, original);
        assert_eq!(backend.uploads.load(Ordering::Relaxed), 1);
        assert_eq!(backend.allocations.load(Ordering::Relaxed), 2);
        assert_eq!(backend.dispatches.load(Ordering::Relaxed), 2);
        assert_eq!(backend.readbacks.load(Ordering::Relaxed), 1);
        assert_eq!(backend.buffers.lock().unwrap().len(), 0);
    }

    #[test]
    fn pre_cancelled_linear_chain_does_not_touch_gpu_backend() {
        let backend = MockGpu::new();
        let device = test_device(&backend);
        let (graph, first, second) = two_pass_graph();
        let parameters = two_pass_parameters(&first, &second);
        let source = TileRgba32f::new(roi(), vec![[0.1, 0.2, 0.3, 0.7]; 2]).unwrap();
        let mut registry = GpuOperationRegistry::new();
        registry.register(Arc::new(Exposure)).unwrap();
        let executor = GpuLinearChainExecutor::new(device);
        let cancellation = crate::scheduler::CancellationToken::default();
        assert!(cancellation.cancel());

        assert_eq!(
            executor.execute_cancellable(
                &graph,
                NodeId(3),
                roi(),
                &source,
                &registry,
                &parameters,
                cancellation,
            ),
            Err(GpuLinearChainError::Execution(
                TileExecutionError::Cancelled
            ))
        );
        assert_eq!(backend.uploads.load(Ordering::Relaxed), 0);
        assert_eq!(backend.allocations.load(Ordering::Relaxed), 0);
        assert_eq!(backend.dispatches.load(Ordering::Relaxed), 0);
        assert_eq!(backend.readbacks.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn cancellation_after_accepted_dispatch_synchronizes_before_releasing_resources() {
        let backend = MockGpu::new();
        let device = test_device(&backend);
        let (graph, first, second) = two_pass_graph();
        let parameters = two_pass_parameters(&first, &second);
        let source = TileRgba32f::new(roi(), vec![[0.1, 0.2, 0.3, 0.7]; 2]).unwrap();
        let mut registry = GpuOperationRegistry::new();
        registry.register(Arc::new(Exposure)).unwrap();
        let executor = GpuLinearChainExecutor::new(device);
        let cancellation = crate::scheduler::CancellationToken::default();
        backend.cancel_after_next_dispatch(cancellation.clone());

        assert_eq!(
            executor.execute_cancellable(
                &graph,
                NodeId(3),
                roi(),
                &source,
                &registry,
                &parameters,
                cancellation,
            ),
            Err(GpuLinearChainError::Execution(
                TileExecutionError::Cancelled
            ))
        );
        assert_eq!(backend.uploads.load(Ordering::Relaxed), 1);
        assert_eq!(backend.allocations.load(Ordering::Relaxed), 1);
        assert_eq!(backend.dispatches.load(Ordering::Relaxed), 1);
        assert_eq!(backend.readbacks.load(Ordering::Relaxed), 0);
        assert_eq!(backend.synchronizations.lock().unwrap().len(), 2);
        assert!(backend.buffers.lock().unwrap().is_empty());
    }

    #[test]
    fn aliased_fan_out_is_rejected_before_gpu_backend_work() {
        let backend = MockGpu::new();
        let device = test_device(&backend);
        let mut graph = ProcessingGraph::default();
        let source_node = Node {
            id: NodeId(1),
            inputs: vec![],
            operation: "source".into(),
            parameter_fingerprint: [1; 32],
            algorithm_version: 1,
            enabled: true,
            input_halo: crate::graph::RoiHalo::default(),
        };
        let first = Node {
            id: NodeId(2),
            inputs: vec![NodeId(1)],
            operation: "exposure".into(),
            parameter_fingerprint: [2; 32],
            algorithm_version: 1,
            enabled: true,
            input_halo: crate::graph::RoiHalo::default(),
        };
        let alias = Node {
            id: NodeId(3),
            inputs: vec![NodeId(2)],
            operation: "exposure".into(),
            parameter_fingerprint: [3; 32],
            algorithm_version: 1,
            enabled: false,
            input_halo: crate::graph::RoiHalo::default(),
        };
        let branch = Node {
            id: NodeId(4),
            inputs: vec![NodeId(2)],
            operation: "exposure".into(),
            parameter_fingerprint: [4; 32],
            algorithm_version: 1,
            enabled: true,
            input_halo: crate::graph::RoiHalo::default(),
        };
        let join = Node {
            id: NodeId(5),
            inputs: vec![NodeId(3), NodeId(4)],
            operation: "combine".into(),
            parameter_fingerprint: [5; 32],
            algorithm_version: 1,
            enabled: true,
            input_halo: crate::graph::RoiHalo::default(),
        };
        for node in [source_node, first.clone(), alias, branch.clone(), join] {
            graph.insert(node).unwrap();
        }

        let mut registry = GpuOperationRegistry::new();
        registry.register(Arc::new(Exposure)).unwrap();
        let mut parameters = GpuGraphParameters::default();
        for node in [&first, &branch] {
            parameters
                .insert(
                    node.id,
                    GpuNodeParameters::new(
                        node.parameter_fingerprint,
                        GpuKernelParameters::Exposure { stops: 0.5 },
                    )
                    .unwrap(),
                )
                .unwrap();
        }
        let source = TileRgba32f::new(roi(), vec![[0.2, 0.3, 0.4, 1.0]; 2]).unwrap();
        let executor = GpuLinearChainExecutor::new(device);

        assert!(matches!(
            executor.execute(&graph, NodeId(5), roi(), &source, &registry, &parameters,),
            Err(GpuLinearChainError::Preflight(
                crate::gpu_graph::GpuPreflightError::NotLinearChain(_)
            ))
        ));
        assert_eq!(backend.uploads.load(Ordering::Relaxed), 0);
        assert_eq!(backend.allocations.load(Ordering::Relaxed), 0);
        assert_eq!(backend.dispatches.load(Ordering::Relaxed), 0);
        assert_eq!(backend.readbacks.load(Ordering::Relaxed), 0);
        assert!(backend.buffers.lock().unwrap().is_empty());
    }

    #[test]
    fn rejected_graph_does_not_touch_gpu_backend() {
        let backend = MockGpu::new();
        let device = test_device(&backend);
        let mut graph = ProcessingGraph::default();
        graph
            .insert(Node {
                id: NodeId(1),
                inputs: vec![],
                operation: "source".into(),
                parameter_fingerprint: [1; 32],
                algorithm_version: 1,
                enabled: true,
                input_halo: crate::graph::RoiHalo::default(),
            })
            .unwrap();
        graph
            .insert(Node {
                id: NodeId(2),
                inputs: vec![NodeId(1)],
                operation: "unsupported".into(),
                parameter_fingerprint: [2; 32],
                algorithm_version: 1,
                enabled: true,
                input_halo: crate::graph::RoiHalo::default(),
            })
            .unwrap();

        let source = TileRgba32f::new(roi(), vec![[0.2, 0.3, 0.4, 1.0]; 2]).unwrap();
        let mut registry = GpuOperationRegistry::new();
        registry.register(Arc::new(Exposure)).unwrap();
        let parameters = GpuGraphParameters::default();
        let executor = GpuLinearChainExecutor::new(device);

        assert!(matches!(
            executor.execute(&graph, NodeId(2), roi(), &source, &registry, &parameters),
            Err(GpuLinearChainError::Preflight(_))
        ));
        assert_eq!(backend.uploads.load(Ordering::Relaxed), 0);
        assert_eq!(backend.allocations.load(Ordering::Relaxed), 0);
        assert_eq!(backend.dispatches.load(Ordering::Relaxed), 0);
        assert_eq!(backend.readbacks.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn failed_chain_dispatch_releases_temporaries_without_readback() {
        let backend = MockGpu::new();
        let device = test_device(&backend);
        let (graph, first, second) = two_pass_graph();
        let parameters = two_pass_parameters(&first, &second);
        let source = TileRgba32f::new(roi(), vec![[0.1, 0.2, 0.3, 0.7]; 2]).unwrap();
        let mut registry = GpuOperationRegistry::new();
        registry.register(Arc::new(Exposure)).unwrap();
        backend.fail_next_dispatch_into();

        let executor = GpuLinearChainExecutor::new(device);
        assert!(matches!(
            executor.execute(&graph, NodeId(3), roi(), &source, &registry, &parameters),
            Err(GpuLinearChainError::Execution(_))
        ));
        assert_eq!(backend.uploads.load(Ordering::Relaxed), 1);
        assert_eq!(backend.allocations.load(Ordering::Relaxed), 1);
        assert_eq!(backend.dispatches.load(Ordering::Relaxed), 1);
        assert_eq!(backend.readbacks.load(Ordering::Relaxed), 0);
        assert_eq!(backend.buffers.lock().unwrap().len(), 0);
    }

    #[test]
    fn allocation_failure_releases_source_without_dispatch_or_readback() {
        let backend = MockGpu::new();
        let device = test_device(&backend);
        let (graph, first, second) = two_pass_graph();
        let parameters = two_pass_parameters(&first, &second);
        let source = TileRgba32f::new(roi(), vec![[0.1, 0.2, 0.3, 0.7]; 2]).unwrap();
        let mut registry = GpuOperationRegistry::new();
        registry.register(Arc::new(Exposure)).unwrap();
        backend.fail_next_allocate();

        let executor = GpuLinearChainExecutor::new(device);
        assert!(matches!(
            executor.execute(&graph, NodeId(3), roi(), &source, &registry, &parameters),
            Err(GpuLinearChainError::Execution(_))
        ));
        assert_eq!(backend.uploads.load(Ordering::Relaxed), 1);
        assert_eq!(backend.allocations.load(Ordering::Relaxed), 1);
        assert_eq!(backend.dispatches.load(Ordering::Relaxed), 0);
        assert_eq!(backend.readbacks.load(Ordering::Relaxed), 0);
        assert_eq!(backend.buffers.lock().unwrap().len(), 0);
    }

    #[test]
    fn readback_failure_releases_terminal_resource_after_synchronization() {
        let backend = MockGpu::new();
        let device = test_device(&backend);
        let (graph, first, second) = two_pass_graph();
        let parameters = two_pass_parameters(&first, &second);
        let source = TileRgba32f::new(roi(), vec![[0.1, 0.2, 0.3, 0.7]; 2]).unwrap();
        let mut registry = GpuOperationRegistry::new();
        registry.register(Arc::new(Exposure)).unwrap();
        backend.fail_next_readback();

        let executor = GpuLinearChainExecutor::new(device);
        assert!(matches!(
            executor.execute(&graph, NodeId(3), roi(), &source, &registry, &parameters),
            Err(GpuLinearChainError::Execution(_))
        ));
        assert_eq!(backend.uploads.load(Ordering::Relaxed), 1);
        assert_eq!(backend.allocations.load(Ordering::Relaxed), 2);
        assert_eq!(backend.dispatches.load(Ordering::Relaxed), 2);
        assert_eq!(backend.readbacks.load(Ordering::Relaxed), 1);
        assert_eq!(backend.buffers.lock().unwrap().len(), 0);
    }

    struct ParityTileSource {
        tile: TileRgba32f,
        calls: AtomicUsize,
    }

    impl TileSource for ParityTileSource {
        fn load(
            &self,
            _: &Node,
            roi: Roi,
            cancellation: &crate::scheduler::CancellationToken,
        ) -> Result<TileRgba32f, TileExecutionError> {
            if cancellation.is_cancelled() {
                return Err(TileExecutionError::Cancelled);
            }
            self.calls.fetch_add(1, Ordering::Relaxed);
            self.tile.crop_to(roi)
        }
    }

    struct CpuExposureReference {
        stops: BTreeMap<NodeId, f32>,
    }

    impl TileOperation for CpuExposureReference {
        fn process(
            &self,
            node: &Node,
            output_roi: Roi,
            inputs: &[TileInput],
            cancellation: &crate::scheduler::CancellationToken,
        ) -> Result<TileRgba32f, TileExecutionError> {
            let input = inputs.first().ok_or_else(|| {
                TileExecutionError::Operation("CPU parity reference is missing its input".into())
            })?;
            let stops = *self.stops.get(&node.id).ok_or_else(|| {
                TileExecutionError::Operation(format!(
                    "CPU parity reference has no exposure for node {}",
                    node.id.0
                ))
            })?;
            let multiplier = 2.0_f32.powf(stops);
            let mut pixels = Vec::with_capacity(tile_pixel_count(output_roi)?);
            for y in output_roi.y..output_roi.y + output_roi.height {
                for x in output_roi.x..output_roi.x + output_roi.width {
                    if cancellation.is_cancelled() {
                        return Err(TileExecutionError::Cancelled);
                    }
                    let mut pixel = input.image.pixel_at(x, y).ok_or_else(|| {
                        TileExecutionError::Operation(
                            "CPU parity reference input does not cover output ROI".into(),
                        )
                    })?;
                    for sample in &mut pixel[..3] {
                        *sample *= multiplier;
                    }
                    pixels.push(pixel);
                }
            }
            TileRgba32f::new(output_roi, pixels)
        }
    }

    #[test]
    fn cached_linear_chain_matches_deterministic_cpu_reference() {
        let backend = MockGpu::new();
        let device = test_device(&backend);
        let (graph, first, second) = two_pass_graph();
        let parameters = two_pass_parameters(&first, &second);
        let source =
            TileRgba32f::new(roi(), vec![[0.1, 0.2, 0.3, 0.7], [0.25, 0.5, 1.0, 0.3]]).unwrap();
        let source_before = source.clone();
        let identity = GpuLinearChainCacheIdentity {
            source_fingerprint: [19; 32],
            upstream_fingerprints: BTreeMap::from([
                (NodeId(1), [17; 32]),
                (first.id, [18; 32]),
                (second.id, [20; 32]),
            ]),
            quality: crate::graph::Quality::Preview,
            color_context_fingerprint: [21; 32],
        };

        let cpu_operation = Arc::new(CpuExposureReference {
            stops: BTreeMap::from([(first.id, 0.5), (second.id, 1.0)]),
        });
        let cpu_executor = GraphTileExecutor::new(
            Arc::new(CpuScheduler::new(1).unwrap()),
            Arc::new(Mutex::new(TileCache::new(1024 * 1024))),
            Arc::new(ParityTileSource {
                tile: source.clone(),
                calls: AtomicUsize::new(0),
            }),
            BTreeMap::from([("exposure".into(), cpu_operation as Arc<dyn TileOperation>)]),
        );
        let cpu_result = cpu_executor
            .execute(
                Arc::new(graph.clone()),
                GraphTileRequest {
                    output: second.id,
                    image_width: roi().width,
                    image_height: roi().height,
                    roi: roi(),
                    tile_width: roi().width,
                    tile_height: roi().height,
                    quality: identity.quality,
                    priority: TaskPriority::Interactive,
                    source_fingerprint: identity.source_fingerprint,
                    color_context_fingerprint: identity.color_context_fingerprint,
                    upstream_fingerprints: identity.upstream_fingerprints.clone(),
                },
            )
            .unwrap();
        assert_eq!(cpu_result.tiles.len(), 1);
        let cpu_pixels = cpu_result.tiles[0].pixels();

        let mut registry = GpuOperationRegistry::new();
        registry.register(Arc::new(Exposure)).unwrap();
        let gpu_executor = GpuLinearChainExecutor::with_cache_capacity(device, 1024 * 1024);
        let gpu_result = gpu_executor
            .execute_cached(
                &graph,
                second.id,
                roi(),
                &source,
                &registry,
                &parameters,
                &identity,
            )
            .unwrap();

        assert_eq!(gpu_result.pixels().len(), cpu_pixels.len());
        for (index, (gpu, cpu)) in gpu_result.pixels().iter().zip(cpu_pixels).enumerate() {
            for channel in 0..3 {
                assert!(
                    (gpu[channel] - cpu[channel]).abs() <= 1e-6,
                    "RGB mismatch at pixel {index}, channel {channel}: GPU={} CPU={}",
                    gpu[channel],
                    cpu[channel],
                );
            }
            assert_eq!(gpu[3], cpu[3], "alpha mismatch at pixel {index}");
        }
        assert_eq!(backend.uploads.load(Ordering::Relaxed), 1);
        assert_eq!(backend.dispatches.load(Ordering::Relaxed), 2);
        assert_eq!(backend.readbacks.load(Ordering::Relaxed), 1);
        assert_eq!(
            source, source_before,
            "GPU execution must not mutate the CPU source tile"
        );
    }

    #[test]
    fn cancellation_during_downstream_dispatch_releases_cached_read_lease() {
        let backend = MockGpu::new();
        let device = test_device(&backend);
        let (graph, first, second) = two_pass_graph();
        let parameters = two_pass_parameters(&first, &second);
        let source =
            TileRgba32f::new(roi(), vec![[0.1, 0.2, 0.3, 0.7], [0.25, 0.5, 1.0, 0.3]]).unwrap();
        let identity = GpuLinearChainCacheIdentity {
            source_fingerprint: [59; 32],
            upstream_fingerprints: BTreeMap::from([
                (NodeId(1), [57; 32]),
                (first.id, [58; 32]),
                (second.id, [60; 32]),
            ]),
            quality: crate::graph::Quality::Preview,
            color_context_fingerprint: [61; 32],
        };
        let mut registry = GpuOperationRegistry::new();
        registry.register(Arc::new(Exposure)).unwrap();
        let executor = GpuLinearChainExecutor::with_cache_capacity(device, 1024 * 1024);

        // Populate the cache with the first node so the full chain acquires a
        // cache pin and read lease before dispatching its downstream node.
        // The cancellation below is injected only after downstream submission.
        executor
            .execute_cached(
                &graph,
                first.id,
                roi(),
                &source,
                &registry,
                &parameters,
                &identity,
            )
            .unwrap();
        assert_eq!(executor.cache.lock().unwrap().stats().entries, 1);
        assert_eq!(backend.readbacks.load(Ordering::Relaxed), 1);

        let cancellation = crate::scheduler::CancellationToken::default();
        backend.cancel_after_next_dispatch(cancellation.clone());
        assert_eq!(
            executor.execute_cancellable_cached(
                &graph,
                second.id,
                roi(),
                &source,
                &registry,
                &parameters,
                &identity,
                cancellation,
            ),
            Err(GpuLinearChainError::Execution(
                TileExecutionError::Cancelled
            ))
        );

        // Cancellation is observed after the accepted downstream submission has
        // synchronized. The cached intermediate is not read back or discarded.
        assert_eq!(backend.dispatches.load(Ordering::Relaxed), 2);
        assert_eq!(backend.readbacks.load(Ordering::Relaxed), 1);
        // Includes synchronization of the cached upstream read and accepted downstream work.
        assert_eq!(backend.synchronizations.lock().unwrap().len(), 3);
        assert_eq!(executor.cache.lock().unwrap().stats().entries, 1);

        // Clearing the cache after execute returns must now retire the allocation:
        // no read lease or cache pin may remain held by the cancelled execution.
        executor.clear_cache().unwrap();
        executor.device.poll_retirements().unwrap();
        assert_eq!(executor.cache.lock().unwrap().stats().entries, 0);
        assert_eq!(executor.retirement.pending_count().unwrap(), 0);
        assert!(backend.buffers.lock().unwrap().is_empty());
    }

    #[test]
    fn device_loss_after_first_cached_pass_falls_back_and_retires_stale_cache() {
        let backend = MockGpu::new();
        let device = test_device(&backend);
        let (graph, first, second) = two_pass_graph();
        let parameters = two_pass_parameters(&first, &second);
        let source =
            TileRgba32f::new(roi(), vec![[0.1, 0.2, 0.3, 0.7], [0.25, 0.5, 1.0, 0.3]]).unwrap();
        let identity = GpuLinearChainCacheIdentity {
            source_fingerprint: [49; 32],
            upstream_fingerprints: BTreeMap::from([
                (NodeId(1), [47; 32]),
                (first.id, [48; 32]),
                (second.id, [50; 32]),
            ]),
            quality: crate::graph::Quality::Preview,
            color_context_fingerprint: [51; 32],
        };
        let cpu_source = Arc::new(ParityTileSource {
            tile: source.clone(),
            calls: AtomicUsize::new(0),
        });
        let cpu_executor = GraphTileExecutor::new(
            Arc::new(CpuScheduler::new(1).unwrap()),
            Arc::new(Mutex::new(TileCache::new(1024 * 1024))),
            cpu_source.clone(),
            BTreeMap::from([(
                "exposure".into(),
                Arc::new(CpuExposureReference {
                    stops: BTreeMap::from([(first.id, 0.5), (second.id, 1.0)]),
                }) as Arc<dyn TileOperation>,
            )]),
        );
        let cpu_request = GraphTileRequest {
            output: second.id,
            image_width: roi().width,
            image_height: roi().height,
            roi: roi(),
            tile_width: roi().width,
            tile_height: roi().height,
            quality: identity.quality,
            priority: TaskPriority::Interactive,
            source_fingerprint: identity.source_fingerprint,
            color_context_fingerprint: identity.color_context_fingerprint,
            upstream_fingerprints: identity.upstream_fingerprints.clone(),
        };
        let mut registry = GpuOperationRegistry::new();
        registry.register(Arc::new(Exposure)).unwrap();
        // Dispatch #1 completes and is cached. Dispatch #2 then reports terminal
        // device loss; the CPU graph must render the original ROI exactly once.
        backend.lose_device_on_dispatch_into_number(2);
        let gpu_executor = GpuLinearChainExecutor::with_cache_capacity(device, 1024 * 1024);
        let result = gpu_executor
            .execute_with_cpu_fallback(
                Arc::new(graph),
                second.id,
                roi(),
                &source,
                &registry,
                &parameters,
                &identity,
                &cpu_executor,
                cpu_request,
                crate::scheduler::CancellationToken::default(),
            )
            .unwrap();

        assert_eq!(result.source, GpuFallbackSource::CpuAfterDeviceLoss);
        assert_eq!(cpu_source.calls.load(Ordering::Relaxed), 1);
        assert_eq!(backend.dispatches.load(Ordering::Relaxed), 2);
        assert_eq!(backend.readbacks.load(Ordering::Relaxed), 0);

        // Device-loss fallback invalidates and retires stale cache entries itself.
        assert_eq!(gpu_executor.cache.lock().unwrap().stats().entries, 0);
        assert_eq!(gpu_executor.retirement.pending_count().unwrap(), 0);
        assert_eq!(backend.buffers.lock().unwrap().len(), 0);
        assert!(gpu_executor.device.refresh_device_state().is_some());
    }

    #[test]
    fn device_loss_during_final_readback_falls_back_and_retires_stale_cache() {
        let backend = MockGpu::new();
        let device = test_device(&backend);
        let (graph, first, second) = two_pass_graph();
        let parameters = two_pass_parameters(&first, &second);
        let source =
            TileRgba32f::new(roi(), vec![[0.1, 0.2, 0.3, 0.7], [0.25, 0.5, 1.0, 0.3]]).unwrap();
        let identity = GpuLinearChainCacheIdentity {
            source_fingerprint: [69; 32],
            upstream_fingerprints: BTreeMap::from([
                (NodeId(1), [67; 32]),
                (first.id, [68; 32]),
                (second.id, [70; 32]),
            ]),
            quality: crate::graph::Quality::Preview,
            color_context_fingerprint: [71; 32],
        };
        let cpu_source = Arc::new(ParityTileSource {
            tile: source.clone(),
            calls: AtomicUsize::new(0),
        });
        let cpu_executor = GraphTileExecutor::new(
            Arc::new(CpuScheduler::new(1).unwrap()),
            Arc::new(Mutex::new(TileCache::new(1024 * 1024))),
            cpu_source.clone(),
            BTreeMap::from([(
                "exposure".into(),
                Arc::new(CpuExposureReference {
                    stops: BTreeMap::from([(first.id, 0.5), (second.id, 1.0)]),
                }) as Arc<dyn TileOperation>,
            )]),
        );
        let cpu_request = GraphTileRequest {
            output: second.id,
            image_width: roi().width,
            image_height: roi().height,
            roi: roi(),
            tile_width: roi().width,
            tile_height: roi().height,
            quality: identity.quality,
            priority: TaskPriority::Interactive,
            source_fingerprint: identity.source_fingerprint,
            color_context_fingerprint: identity.color_context_fingerprint,
            upstream_fingerprints: identity.upstream_fingerprints.clone(),
        };
        let mut registry = GpuOperationRegistry::new();
        registry.register(Arc::new(Exposure)).unwrap();
        // Both GPU passes complete and enter the cache; terminal loss occurs only
        // when the final resident output is snapshotted for the caller.
        backend.lose_device_on_next_readback();
        let gpu_executor = GpuLinearChainExecutor::with_cache_capacity(device, 1024 * 1024);
        let result = gpu_executor
            .execute_with_cpu_fallback(
                Arc::new(graph),
                second.id,
                roi(),
                &source,
                &registry,
                &parameters,
                &identity,
                &cpu_executor,
                cpu_request,
                crate::scheduler::CancellationToken::default(),
            )
            .unwrap();

        assert_eq!(result.source, GpuFallbackSource::CpuAfterDeviceLoss);
        assert_eq!(cpu_source.calls.load(Ordering::Relaxed), 1);
        assert_eq!(backend.dispatches.load(Ordering::Relaxed), 2);
        assert_eq!(backend.readbacks.load(Ordering::Relaxed), 1);

        // Both cached intermediates are retired by the fallback path itself.
        assert_eq!(gpu_executor.cache.lock().unwrap().stats().entries, 0);
        assert_eq!(gpu_executor.retirement.pending_count().unwrap(), 0);
        assert!(backend.buffers.lock().unwrap().is_empty());
        assert!(gpu_executor.device.refresh_device_state().is_some());
    }

    #[test]
    fn terminal_device_loss_runs_cpu_graph_fallback_exactly_once() {
        let backend = MockGpu::new();
        let device = test_device(&backend);
        let (graph, first, second) = two_pass_graph();
        let parameters = two_pass_parameters(&first, &second);
        let source =
            TileRgba32f::new(roi(), vec![[0.1, 0.2, 0.3, 0.7], [0.25, 0.5, 1.0, 0.3]]).unwrap();
        let identity = GpuLinearChainCacheIdentity {
            source_fingerprint: [19; 32],
            upstream_fingerprints: BTreeMap::from([
                (NodeId(1), [17; 32]),
                (first.id, [18; 32]),
                (second.id, [20; 32]),
            ]),
            quality: crate::graph::Quality::Preview,
            color_context_fingerprint: [21; 32],
        };
        let cpu_source = Arc::new(ParityTileSource {
            tile: source.clone(),
            calls: AtomicUsize::new(0),
        });
        let cpu_executor = GraphTileExecutor::new(
            Arc::new(CpuScheduler::new(1).unwrap()),
            Arc::new(Mutex::new(TileCache::new(1024 * 1024))),
            cpu_source.clone(),
            BTreeMap::from([(
                "exposure".into(),
                Arc::new(CpuExposureReference {
                    stops: BTreeMap::from([(first.id, 0.5), (second.id, 1.0)]),
                }) as Arc<dyn TileOperation>,
            )]),
        );
        let cpu_request = GraphTileRequest {
            output: second.id,
            image_width: roi().width,
            image_height: roi().height,
            roi: roi(),
            tile_width: 1,
            tile_height: 1,
            quality: identity.quality,
            priority: TaskPriority::Interactive,
            source_fingerprint: identity.source_fingerprint,
            color_context_fingerprint: identity.color_context_fingerprint,
            upstream_fingerprints: identity.upstream_fingerprints.clone(),
        };
        let mut registry = GpuOperationRegistry::new();
        registry.register(Arc::new(Exposure)).unwrap();
        backend.lose_device_on_next_dispatch_into();
        let gpu_executor = GpuLinearChainExecutor::with_cache_capacity(device, 1024 * 1024);

        let result = gpu_executor
            .execute_with_cpu_fallback(
                Arc::new(graph),
                second.id,
                roi(),
                &source,
                &registry,
                &parameters,
                &identity,
                &cpu_executor,
                cpu_request,
                crate::scheduler::CancellationToken::default(),
            )
            .unwrap();

        assert_eq!(result.source, GpuFallbackSource::CpuAfterDeviceLoss);
        assert_eq!(result.tile.roi, roi());
        assert_eq!(cpu_source.calls.load(Ordering::Relaxed), 1);
        assert_eq!(backend.uploads.load(Ordering::Relaxed), 1);
        assert_eq!(backend.dispatches.load(Ordering::Relaxed), 1);
        assert_eq!(backend.readbacks.load(Ordering::Relaxed), 0);
        let expected_multiplier = 2.0_f32.powf(0.5) * 2.0;
        for (actual, input) in result.tile.pixels().iter().zip(source.pixels()) {
            for channel in 0..3 {
                assert!((actual[channel] - input[channel] * expected_multiplier).abs() < 1e-6);
            }
            assert_eq!(actual[3], input[3]);
        }
    }

    #[test]
    fn generic_gpu_failure_does_not_run_cpu_fallback() {
        let backend = MockGpu::new();
        let device = test_device(&backend);
        let (graph, first, second) = two_pass_graph();
        let parameters = two_pass_parameters(&first, &second);
        let source = TileRgba32f::new(roi(), vec![[0.1, 0.2, 0.3, 0.7]; 2]).unwrap();
        let identity = GpuLinearChainCacheIdentity {
            source_fingerprint: [29; 32],
            upstream_fingerprints: BTreeMap::from([
                (NodeId(1), [27; 32]),
                (first.id, [28; 32]),
                (second.id, [30; 32]),
            ]),
            quality: crate::graph::Quality::Preview,
            color_context_fingerprint: [31; 32],
        };
        let cpu_source = Arc::new(ParityTileSource {
            tile: source.clone(),
            calls: AtomicUsize::new(0),
        });
        let cpu_executor = GraphTileExecutor::new(
            Arc::new(CpuScheduler::new(1).unwrap()),
            Arc::new(Mutex::new(TileCache::new(1024 * 1024))),
            cpu_source.clone(),
            BTreeMap::from([(
                "exposure".into(),
                Arc::new(CpuExposureReference {
                    stops: BTreeMap::from([(first.id, 0.5), (second.id, 1.0)]),
                }) as Arc<dyn TileOperation>,
            )]),
        );
        let cpu_request = GraphTileRequest {
            output: second.id,
            image_width: roi().width,
            image_height: roi().height,
            roi: roi(),
            tile_width: roi().width,
            tile_height: roi().height,
            quality: identity.quality,
            priority: TaskPriority::Interactive,
            source_fingerprint: identity.source_fingerprint,
            color_context_fingerprint: identity.color_context_fingerprint,
            upstream_fingerprints: identity.upstream_fingerprints.clone(),
        };
        let mut registry = GpuOperationRegistry::new();
        registry.register(Arc::new(Exposure)).unwrap();
        backend.fail_next_dispatch_into();
        let gpu_executor = GpuLinearChainExecutor::with_cache_capacity(device, 1024 * 1024);

        let error = gpu_executor
            .execute_with_cpu_fallback(
                Arc::new(graph),
                second.id,
                roi(),
                &source,
                &registry,
                &parameters,
                &identity,
                &cpu_executor,
                cpu_request,
                crate::scheduler::CancellationToken::default(),
            )
            .unwrap_err();

        assert!(matches!(
            error,
            GpuFallbackError::Gpu(GpuLinearChainError::Execution(TileExecutionError::Gpu(
                GpuError::Backend(_)
            )))
        ));
        assert_eq!(cpu_source.calls.load(Ordering::Relaxed), 0);
        assert_eq!(backend.dispatches.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn cancelled_fallback_request_does_not_run_cpu_executor() {
        let backend = MockGpu::new();
        let device = test_device(&backend);
        let (graph, first, second) = two_pass_graph();
        let parameters = two_pass_parameters(&first, &second);
        let source = TileRgba32f::new(roi(), vec![[0.1, 0.2, 0.3, 0.7]; 2]).unwrap();
        let identity = GpuLinearChainCacheIdentity {
            source_fingerprint: [39; 32],
            upstream_fingerprints: BTreeMap::from([
                (NodeId(1), [37; 32]),
                (first.id, [38; 32]),
                (second.id, [40; 32]),
            ]),
            quality: crate::graph::Quality::Preview,
            color_context_fingerprint: [41; 32],
        };
        let cpu_source = Arc::new(ParityTileSource {
            tile: source.clone(),
            calls: AtomicUsize::new(0),
        });
        let cpu_executor = GraphTileExecutor::new(
            Arc::new(CpuScheduler::new(1).unwrap()),
            Arc::new(Mutex::new(TileCache::new(1024 * 1024))),
            cpu_source.clone(),
            BTreeMap::from([(
                "exposure".into(),
                Arc::new(CpuExposureReference {
                    stops: BTreeMap::from([(first.id, 0.5), (second.id, 1.0)]),
                }) as Arc<dyn TileOperation>,
            )]),
        );
        let cpu_request = GraphTileRequest {
            output: second.id,
            image_width: roi().width,
            image_height: roi().height,
            roi: roi(),
            tile_width: roi().width,
            tile_height: roi().height,
            quality: identity.quality,
            priority: TaskPriority::Interactive,
            source_fingerprint: identity.source_fingerprint,
            color_context_fingerprint: identity.color_context_fingerprint,
            upstream_fingerprints: identity.upstream_fingerprints.clone(),
        };
        let mut registry = GpuOperationRegistry::new();
        registry.register(Arc::new(Exposure)).unwrap();
        let cancellation = crate::scheduler::CancellationToken::default();
        cancellation.cancel();
        let gpu_executor = GpuLinearChainExecutor::with_cache_capacity(device, 1024 * 1024);

        let error = gpu_executor
            .execute_with_cpu_fallback(
                Arc::new(graph),
                second.id,
                roi(),
                &source,
                &registry,
                &parameters,
                &identity,
                &cpu_executor,
                cpu_request,
                cancellation,
            )
            .unwrap_err();

        assert!(matches!(
            error,
            GpuFallbackError::Gpu(GpuLinearChainError::Execution(
                TileExecutionError::Cancelled
            ))
        ));
        assert_eq!(cpu_source.calls.load(Ordering::Relaxed), 0);
        assert_eq!(backend.uploads.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn cached_execution_evicts_lru_entries_before_budgeted_output_allocation() {
        let backend = MockGpu::new();
        // Keep only one tile of physical budget. The first operator output is
        // live while the terminal output is allocated, forcing the cache to
        // evict the previous entry without breaking the active chain consumer.
        let device = test_device_with_budget(&backend, 32);
        let executor = GpuLinearChainExecutor::with_cache_capacity(device, 1024);
        let (graph, first, second) = two_pass_graph();
        let parameters = two_pass_parameters(&first, &second);
        let source = TileRgba32f::new(roi(), vec![[0.1, 0.2, 0.3, 0.7]; 2]).unwrap();
        let mut registry = GpuOperationRegistry::new();
        registry.register(Arc::new(Exposure)).unwrap();

        let identity = GpuLinearChainCacheIdentity {
            source_fingerprint: [10; 32],
            upstream_fingerprints: BTreeMap::from([
                (NodeId(1), [11; 32]),
                (first.id, [12; 32]),
                (second.id, [13; 32]),
            ]),
            quality: crate::graph::Quality::Preview,
            color_context_fingerprint: [14; 32],
        };

        // This graph cannot hold its live source and an output simultaneously
        // under a one-tile budget, so a safe failure is expected before dispatch.
        let error = executor
            .execute_cached(
                &graph,
                second.id,
                roi(),
                &source,
                &registry,
                &parameters,
                &identity,
            )
            .unwrap_err();
        assert!(matches!(
            error,
            GpuLinearChainError::Execution(TileExecutionError::Operation(message))
                if message.contains("GPU allocation budget exhausted")
        ));
        assert_eq!(executor.device.allocation_budget().used_bytes().unwrap(), 0);
        assert_eq!(executor.cache.lock().unwrap().stats().entries, 0);
    }

    #[test]
    fn budget_pressure_does_not_release_pinned_cache_entries() {
        let backend = MockGpu::new();
        let device = test_device_with_budget(&backend, 4 * 32);
        let executor = GpuLinearChainExecutor::with_cache_capacity(device, 1024);
        let (graph, first, second) = two_pass_graph();
        let parameters = two_pass_parameters(&first, &second);
        let source = TileRgba32f::new(roi(), vec![[0.1, 0.2, 0.3, 0.7]; 2]).unwrap();
        let mut registry = GpuOperationRegistry::new();
        registry.register(Arc::new(Exposure)).unwrap();

        let identity = GpuLinearChainCacheIdentity {
            source_fingerprint: [30; 32],
            upstream_fingerprints: BTreeMap::from([
                (NodeId(1), [31; 32]),
                (first.id, [32; 32]),
                (second.id, [33; 32]),
            ]),
            quality: crate::graph::Quality::Preview,
            color_context_fingerprint: [34; 32],
        };

        executor
            .execute_cached(
                &graph,
                second.id,
                roi(),
                &source,
                &registry,
                &parameters,
                &identity,
            )
            .unwrap();

        let first_key = CacheKey {
            source_fingerprint: identity.source_fingerprint,
            node: first.id,
            upstream_fingerprint: identity.upstream_fingerprints[&first.id],
            parameter_fingerprint: first.parameter_fingerprint,
            algorithm_version: first.algorithm_version,
            roi: roi(),
            quality: identity.quality,
            color_context_fingerprint: identity.color_context_fingerprint,
        };
        let second_key = CacheKey {
            source_fingerprint: identity.source_fingerprint,
            node: second.id,
            upstream_fingerprint: identity.upstream_fingerprints[&second.id],
            parameter_fingerprint: second.parameter_fingerprint,
            algorithm_version: second.algorithm_version,
            roi: roi(),
            quality: identity.quality,
            color_context_fingerprint: identity.color_context_fingerprint,
        };

        // Keep explicit pins and read leases alive outside the executor. LRU
        // removal may drop cache ownership, but retirement must not release
        // either physical allocation until these independent owners are gone.
        let (first_pin, second_pin, first_lease, second_lease) = {
            let mut cache = executor.cache.lock().unwrap();
            let (first_pin, first_lease) = cache.get_with_read_lease(&first_key).unwrap().unwrap();
            let (second_pin, second_lease) =
                cache.get_with_read_lease(&second_key).unwrap().unwrap();
            (first_pin, second_pin, first_lease, second_lease)
        };

        let first_evicted = executor
            .cache
            .lock()
            .unwrap()
            .remove(&first_key)
            .expect("first cache allocation exists");
        let second_evicted = executor
            .cache
            .lock()
            .unwrap()
            .remove(&second_key)
            .expect("second cache allocation exists");
        assert!(executor
            .retirement
            .retire_or_defer(&executor.device, first_evicted)
            .unwrap()
            .is_none());
        assert!(executor
            .retirement
            .retire_or_defer(&executor.device, second_evicted)
            .unwrap()
            .is_none());
        assert_eq!(executor.retirement.pending_count().unwrap(), 2);
        executor.device.poll_retirements().unwrap();
        assert_eq!(
            executor.device.allocation_budget().used_bytes().unwrap(),
            64
        );

        drop(first_lease);
        drop(second_lease);
        drop(first_pin);
        drop(second_pin);

        let retried = executor.retirement.retry_pending(&executor.device).unwrap();
        assert_eq!(retried.deferred, 0);
        assert_eq!(retried.submitted.len(), 2);
        executor.device.poll_retirements().unwrap();
        assert_eq!(executor.device.allocation_budget().used_bytes().unwrap(), 0);
    }

    #[test]
    fn cached_linear_chain_reuses_intermediates_without_reupload_or_dispatch() {
        let backend = MockGpu::new();
        let device = test_device(&backend);
        let (graph, first, second) = two_pass_graph();
        let parameters = two_pass_parameters(&first, &second);
        let source = TileRgba32f::new(roi(), vec![[0.1, 0.2, 0.3, 0.7]; 2]).unwrap();
        let mut registry = GpuOperationRegistry::new();
        registry.register(Arc::new(Exposure)).unwrap();
        let identity = GpuLinearChainCacheIdentity {
            source_fingerprint: [9; 32],
            upstream_fingerprints: BTreeMap::from([(first.id, [8; 32]), (second.id, [7; 32])]),
            quality: crate::graph::Quality::Preview,
            color_context_fingerprint: [6; 32],
        };
        let executor = GpuLinearChainExecutor::with_cache_capacity(device, 1024 * 1024);

        let first_result = executor
            .execute_cached(
                &graph,
                NodeId(3),
                roi(),
                &source,
                &registry,
                &parameters,
                &identity,
            )
            .unwrap();
        let expected = 0.1 * 2.0_f32.powf(0.5) * 2.0;
        assert!((first_result.pixels()[0][0] - expected).abs() < 1e-6);
        assert_eq!(backend.uploads.load(Ordering::Relaxed), 1);
        assert_eq!(backend.allocations.load(Ordering::Relaxed), 2);
        assert_eq!(backend.dispatches.load(Ordering::Relaxed), 2);
        assert_eq!(backend.readbacks.load(Ordering::Relaxed), 1);
        assert_eq!(backend.buffers.lock().unwrap().len(), 2);

        let second_result = executor
            .execute_cached(
                &graph,
                NodeId(3),
                roi(),
                &source,
                &registry,
                &parameters,
                &identity,
            )
            .unwrap();
        assert_eq!(first_result, second_result);
        assert_eq!(backend.uploads.load(Ordering::Relaxed), 1);
        assert_eq!(backend.allocations.load(Ordering::Relaxed), 2);
        assert_eq!(backend.dispatches.load(Ordering::Relaxed), 2);
        assert_eq!(backend.readbacks.load(Ordering::Relaxed), 2);
        assert_eq!(backend.buffers.lock().unwrap().len(), 2);
    }
    #[test]
    fn generation_manager_retires_cached_allocations_through_their_original_owner() {
        let manager = GpuExecutorGenerationManager::new(1024 * 1024);
        let first_backend = MockGpu::new();
        let first_owner = Arc::new(test_device(&first_backend));
        let first_executor = manager.install(Arc::clone(&first_owner)).unwrap();

        let (graph, first, second) = two_pass_graph();
        let parameters = two_pass_parameters(&first, &second);
        let source = TileRgba32f::new(roi(), vec![[0.1, 0.2, 0.3, 0.7]; 2]).unwrap();
        let mut registry = GpuOperationRegistry::new();
        registry.register(Arc::new(Exposure)).unwrap();
        let identity = GpuLinearChainCacheIdentity {
            source_fingerprint: [71; 32],
            upstream_fingerprints: BTreeMap::from([
                (NodeId(1), [72; 32]),
                (first.id, [73; 32]),
                (second.id, [74; 32]),
            ]),
            quality: crate::graph::Quality::Preview,
            color_context_fingerprint: [75; 32],
        };

        first_executor
            .execute_cached(
                &graph,
                second.id,
                roi(),
                &source,
                &registry,
                &parameters,
                &identity,
            )
            .unwrap();
        let final_key = CacheKey {
            source_fingerprint: identity.source_fingerprint,
            node: second.id,
            upstream_fingerprint: identity.upstream_fingerprints[&second.id],
            parameter_fingerprint: second.parameter_fingerprint,
            algorithm_version: second.algorithm_version,
            roi: roi(),
            quality: identity.quality,
            color_context_fingerprint: identity.color_context_fingerprint,
        };
        let (external_pin, external_lease) = first_executor
            .cache
            .lock()
            .unwrap()
            .get_with_read_lease(&final_key)
            .unwrap()
            .unwrap();
        assert_eq!(first_executor.cache.lock().unwrap().stats().entries, 2);

        first_owner.invalidate();
        assert!(manager.active().unwrap().is_none());

        let second_backend = MockGpu::new();
        let second_owner = Arc::new(test_device(&second_backend));
        let second_executor = manager.install(Arc::clone(&second_owner)).unwrap();

        assert!(!first_executor.device.is_valid());
        assert!(second_executor.device.is_valid());
        assert!(Arc::ptr_eq(
            &manager.active().unwrap().unwrap(),
            &second_executor
        ));
        assert_ne!(
            first_executor.device.generation(),
            second_executor.device.generation()
        );
        assert_eq!(first_executor.cache.lock().unwrap().stats().entries, 0);
        assert_eq!(second_executor.cache.lock().unwrap().stats().entries, 0);
        assert_eq!(first_executor.retirement.pending_count().unwrap(), 1);

        // The outstanding consumer lease prevents native release after the old
        // cache is detached. Once it is dropped, the old queue can retire the
        // allocation; the replacement generation remains independent.
        first_executor.device.poll_retirements().unwrap();
        drop(external_lease);
        drop(external_pin);
        let retried = first_executor
            .retirement
            .retry_pending(&first_executor.device)
            .unwrap();
        assert_eq!(retried.deferred, 0);
        assert_eq!(retried.submitted.len(), 1);
        first_executor.device.poll_retirements().unwrap();
        assert_eq!(
            first_executor
                .device
                .allocation_budget()
                .used_bytes()
                .unwrap(),
            0
        );
        assert!(second_executor.device.is_valid());

        manager.clear().unwrap();
        assert!(manager.active().unwrap().is_none());
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{graph::RoiHalo, scheduler::CancellationToken};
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
                    let mut pixel = input.image.pixel_at(x, y).ok_or_else(|| {
                        TileExecutionError::Operation("input ROI misses output".into())
                    })?;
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
        graph
            .insert(Node {
                id: NodeId(1),
                inputs: vec![],
                operation: "source".into(),
                parameter_fingerprint: [1; 32],
                algorithm_version: 1,
                enabled: true,
                input_halo: RoiHalo::default(),
            })
            .unwrap();
        graph
            .insert(Node {
                id: NodeId(2),
                inputs: vec![NodeId(1)],
                operation: "double-rgb".into(),
                parameter_fingerprint: [2; 32],
                algorithm_version: 1,
                enabled: true,
                input_halo: RoiHalo {
                    left: 1,
                    top: 1,
                    right: 1,
                    bottom: 1,
                },
            })
            .unwrap();
        Arc::new(graph)
    }

    fn request() -> GraphTileRequest {
        GraphTileRequest {
            output: NodeId(2),
            image_width: 5,
            image_height: 3,
            roi: Roi {
                x: 0,
                y: 0,
                width: 5,
                height: 3,
                scale_milli: 1000,
            },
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
            BTreeMap::from([(
                "double-rgb".into(),
                Arc::new(DoubleRgb) as Arc<dyn TileOperation>,
            )]),
        )
    }

    #[test]
    fn schedules_roi_tiles_crops_halo_and_caches_intermediates() {
        let source = Arc::new(ConstantSource {
            calls: AtomicUsize::new(0),
        });
        let executor = executor(Arc::clone(&source));
        let graph = test_graph();
        let first = executor.execute(Arc::clone(&graph), request()).unwrap();
        assert_eq!(first.tiles.len(), 6);
        assert_eq!(source.calls.load(Ordering::Relaxed), 6);
        // Six source-node tiles plus six output-operation tiles were computed.
        assert_eq!(first.computed_tiles, 12);
        for tile in &first.tiles {
            assert_eq!(tile.pixels().len(), (tile.width() * tile.height()) as usize);
            assert!(tile.pixels().iter().all(|p| *p == [0.4, 0.8, 3.0, 0.25]));
        }
        let second = executor.execute(graph, request()).unwrap();
        assert_eq!(second.tiles, first.tiles);
        // Each cached output tile short-circuits traversal of its upstream nodes.
        assert_eq!(second.cache_hits, 6);
        assert_eq!(source.calls.load(Ordering::Relaxed), 6);
    }

    struct GradientSource;

    impl TileSource for GradientSource {
        fn load(
            &self,
            _: &Node,
            roi: Roi,
            cancellation: &CancellationToken,
        ) -> Result<TileRgba32f, TileExecutionError> {
            if cancellation.is_cancelled() {
                return Err(TileExecutionError::Cancelled);
            }
            let mut pixels = Vec::with_capacity(tile_pixel_count(roi)?);
            for y in roi.y..roi.y + roi.height {
                for x in roi.x..roi.x + roi.width {
                    let value = (x + 10 * y) as f32;
                    pixels.push([value, value * 0.5, value * 0.25, 0.75]);
                }
            }
            TileRgba32f::new(roi, pixels)
        }
    }

    struct Mean3x3 {
        saw_expanded_input: std::sync::atomic::AtomicBool,
    }

    impl TileOperation for Mean3x3 {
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
            if input.image.roi.x < output_roi.x
                || input.image.roi.y < output_roi.y
                || input.image.roi.width > output_roi.width
                || input.image.roi.height > output_roi.height
            {
                self.saw_expanded_input.store(true, Ordering::Relaxed);
            }

            let image_right = output_roi.x + output_roi.width;
            let image_bottom = output_roi.y + output_roi.height;
            let mut output = Vec::with_capacity(tile_pixel_count(output_roi)?);
            for y in output_roi.y..image_bottom {
                for x in output_roi.x..image_right {
                    if cancellation.is_cancelled() {
                        return Err(TileExecutionError::Cancelled);
                    }
                    let mut sum = [0.0_f32; 3];
                    let mut samples = 0.0_f32;
                    for sample_y in y.saturating_sub(1)..=y.saturating_add(1) {
                        for sample_x in x.saturating_sub(1)..=x.saturating_add(1) {
                            if let Some(pixel) = input.image.valid_pixel_at(sample_x, sample_y) {
                                for channel in 0..3 {
                                    sum[channel] += pixel[channel];
                                }
                                samples += 1.0;
                            }
                        }
                    }
                    output.push([sum[0] / samples, sum[1] / samples, sum[2] / samples, 0.75]);
                }
            }
            TileRgba32f::new(output_roi, output)
        }
    }

    fn neighborhood_graph() -> Arc<ProcessingGraph> {
        let mut graph = ProcessingGraph::default();
        graph
            .insert(Node {
                id: NodeId(10),
                inputs: vec![],
                operation: "gradient-source".into(),
                parameter_fingerprint: [10; 32],
                algorithm_version: 1,
                enabled: true,
                input_halo: RoiHalo::default(),
            })
            .unwrap();
        graph
            .insert(Node {
                id: NodeId(11),
                inputs: vec![NodeId(10)],
                operation: "mean-3x3".into(),
                parameter_fingerprint: [11; 32],
                algorithm_version: 1,
                enabled: true,
                input_halo: RoiHalo {
                    left: 1,
                    top: 1,
                    right: 1,
                    bottom: 1,
                },
            })
            .unwrap();
        Arc::new(graph)
    }

    fn neighborhood_request(tile_width: u32, tile_height: u32) -> GraphTileRequest {
        GraphTileRequest {
            output: NodeId(11),
            image_width: 5,
            image_height: 4,
            roi: Roi {
                x: 0,
                y: 0,
                width: 5,
                height: 4,
                scale_milli: 1000,
            },
            tile_width,
            tile_height,
            quality: Quality::Preview,
            priority: TaskPriority::Interactive,
            source_fingerprint: [12; 32],
            color_context_fingerprint: [13; 32],
            upstream_fingerprints: BTreeMap::from([(NodeId(10), [14; 32]), (NodeId(11), [15; 32])]),
        }
    }

    fn collect_pixels(result: &GraphTileResult, width: u32, height: u32) -> Vec<[f32; 4]> {
        let mut pixels = Vec::with_capacity((width * height) as usize);
        for y in 0..height {
            for x in 0..width {
                let pixel = result
                    .tiles
                    .iter()
                    .find_map(|tile| tile.pixel_at(x, y))
                    .expect("rendered tiles cover the requested ROI exactly");
                pixels.push(pixel);
            }
        }
        pixels
    }

    struct MaskedCenterSource;

    impl TileSource for MaskedCenterSource {
        fn load(
            &self,
            _: &Node,
            roi: Roi,
            _: &CancellationToken,
        ) -> Result<TileRgba32f, TileExecutionError> {
            let mut pixels = Vec::with_capacity(tile_pixel_count(roi)?);
            let mut validity = Vec::with_capacity(tile_pixel_count(roi)?);
            for y in roi.y..roi.y + roi.height {
                for x in roi.x..roi.x + roi.width {
                    let is_masked = x == 1 && y == 1;
                    let value = if is_masked { 1000.0 } else { 1.0 };
                    pixels.push([value, value, value, 1.0]);
                    validity.push(u8::from(!is_masked));
                }
            }
            TileRgba32f::new_with_validity(roi, pixels, validity)
        }
    }

    #[test]
    fn neighborhood_filter_excludes_masked_samples_from_its_kernel() {
        let operation = Arc::new(Mean3x3 {
            saw_expanded_input: std::sync::atomic::AtomicBool::new(false),
        });
        let executor = GraphTileExecutor::new(
            Arc::new(CpuScheduler::new(1).unwrap()),
            Arc::new(Mutex::new(TileCache::new(1_000_000))),
            Arc::new(MaskedCenterSource),
            BTreeMap::from([("mean-3x3".into(), operation as Arc<dyn TileOperation>)]),
        );
        let request = GraphTileRequest {
            output: NodeId(11),
            image_width: 3,
            image_height: 3,
            roi: Roi {
                x: 1,
                y: 1,
                width: 1,
                height: 1,
                scale_milli: 1000,
            },
            tile_width: 1,
            tile_height: 1,
            quality: Quality::Preview,
            priority: TaskPriority::Interactive,
            source_fingerprint: [21; 32],
            color_context_fingerprint: [22; 32],
            upstream_fingerprints: BTreeMap::from([(NodeId(10), [23; 32]), (NodeId(11), [24; 32])]),
        };
        let result = executor.execute(neighborhood_graph(), request).unwrap();
        let tile = &result.tiles[0];
        assert_eq!(tile.pixels()[0][0], 1.0);
        assert_eq!(tile.validity(), &[0]);
    }

    #[test]
    fn neighborhood_halos_produce_identical_pixels_across_tile_seams() {
        let operation = Arc::new(Mean3x3 {
            saw_expanded_input: std::sync::atomic::AtomicBool::new(false),
        });
        let operations = BTreeMap::from([(
            "mean-3x3".into(),
            Arc::clone(&operation) as Arc<dyn TileOperation>,
        )]);
        let tiled = GraphTileExecutor::new(
            Arc::new(CpuScheduler::new(3).unwrap()),
            Arc::new(Mutex::new(TileCache::new(1_000_000))),
            Arc::new(GradientSource),
            operations.clone(),
        )
        .execute(neighborhood_graph(), neighborhood_request(2, 2))
        .unwrap();

        let full = GraphTileExecutor::new(
            Arc::new(CpuScheduler::new(1).unwrap()),
            Arc::new(Mutex::new(TileCache::new(1_000_000))),
            Arc::new(GradientSource),
            operations,
        )
        .execute(neighborhood_graph(), neighborhood_request(5, 4))
        .unwrap();

        assert_eq!(collect_pixels(&tiled, 5, 4), collect_pixels(&full, 5, 4));
        assert!(operation.saw_expanded_input.load(Ordering::Relaxed));
        assert_eq!(tiled.tiles.len(), 6);
        for tile in &tiled.tiles {
            assert!(tile.roi.width <= 2 && tile.roi.height <= 2);
        }
    }

    #[test]
    fn cancelled_generation_is_not_reported_as_a_successful_render() {
        let source = Arc::new(ConstantSource {
            calls: AtomicUsize::new(0),
        });
        let executor = executor(source);
        let token = CancellationToken::default();
        token.cancel();
        assert_eq!(
            executor.execute_cancellable(test_graph(), request(), token),
            Err(TileExecutionError::Cancelled)
        );
    }

    #[test]
    fn crop_to_rejects_out_of_bounds_and_incompatible_scale() {
        let tile = TileRgba32f::new(
            Roi {
                x: 5,
                y: 7,
                width: 3,
                height: 2,
                scale_milli: 1000,
            },
            vec![[1.0, 2.0, 3.0, 1.0]; 6],
        )
        .unwrap();
        let cropped = tile
            .crop_to(Roi {
                x: 6,
                y: 7,
                width: 2,
                height: 2,
                scale_milli: 1000,
            })
            .unwrap();
        assert_eq!(cropped.width(), 2);
        assert!(matches!(
            tile.crop_to(Roi {
                x: 4,
                y: 7,
                width: 2,
                height: 1,
                scale_milli: 1000
            }),
            Err(TileExecutionError::InvalidTileRegion { .. })
        ));
        assert!(matches!(
            tile.crop_to(Roi {
                x: 5,
                y: 7,
                width: 1,
                height: 1,
                scale_milli: 500
            }),
            Err(TileExecutionError::InvalidTileRegion { .. })
        ));
    }

    #[test]
    fn rejects_missing_canonical_fingerprints_before_scheduling() {
        let source = Arc::new(ConstantSource {
            calls: AtomicUsize::new(0),
        });
        let executor = executor(Arc::clone(&source));
        let mut req = request();
        req.upstream_fingerprints.remove(&NodeId(1));
        assert_eq!(
            executor.execute(test_graph(), req).err(),
            Some(TileExecutionError::MissingNodeFingerprint(NodeId(1)))
        );
        assert_eq!(source.calls.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn tile_validity_survives_cache_roundtrip_and_roi_crop() {
        let roi = Roi {
            x: 10,
            y: 20,
            width: 3,
            height: 2,
            scale_milli: 1000,
        };
        let tile = TileRgba32f::new_with_validity(
            roi,
            vec![[0.0, 0.0, 0.0, 1.0]; 6],
            vec![1, 0, 1, 1, 1, 0],
        )
        .unwrap();
        let cropped = tile
            .crop_to(Roi {
                x: 11,
                y: 20,
                width: 2,
                height: 2,
                scale_milli: 1000,
            })
            .unwrap();
        assert_eq!(cropped.validity(), &[0, 1, 1, 0]);
        let encoded = cropped.to_cache_bytes().unwrap();
        let decoded = TileRgba32f::from_cache_bytes(cropped.roi, &encoded).unwrap();
        assert_eq!(decoded.validity(), cropped.validity());
        assert_eq!(decoded.pixels(), cropped.pixels());
    }

    #[test]
    fn cpu_graph_propagates_invalidity_from_inputs_to_output() {
        let roi = Roi {
            x: 0,
            y: 0,
            width: 2,
            height: 1,
            scale_milli: 1000,
        };
        let source =
            TileRgba32f::new_with_validity(roi, vec![[0.2, 0.3, 0.4, 1.0]; 2], vec![1, 0]).unwrap();
        let mut output = TileRgba32f::new(roi, vec![[0.4, 0.6, 0.8, 1.0]; 2]).unwrap();
        let input = TileInput {
            node: NodeId(1),
            image: source,
        };
        output.apply_input_validity(&[input]).unwrap();
        assert_eq!(output.validity(), &[1, 0]);
        assert_eq!(output.is_pixel_valid(1, 0), Some(false));
    }

    #[test]
    fn validity_plane_rejects_malformed_length_and_values() {
        let roi = Roi {
            x: 0,
            y: 0,
            width: 2,
            height: 1,
            scale_milli: 1000,
        };
        assert!(matches!(
            TileRgba32f::new_with_validity(roi, vec![[0.0; 4]; 2], vec![1]),
            Err(TileExecutionError::InvalidValidityLength { .. })
        ));
        assert_eq!(
            TileRgba32f::new_with_validity(roi, vec![[0.0; 4]; 2], vec![1, 2]).unwrap_err(),
            TileExecutionError::InvalidValidityValue
        );
    }
}

#[cfg(all(test, feature = "gpu-wgpu"))]
mod wgpu_residency_tests {
    use super::*;
    use crate::gpu::{GpuGraphOperation, GpuKernel, GpuKernelParameters};
    use crate::gpu_graph::{GpuGraphParameters, GpuNodeParameters, GpuOperationRegistry};
    use crate::gpu_wgpu::WgpuBackend;

    use crate::gpu_retirement::GpuDeviceOwner;

    fn test_device(backend: &Arc<WgpuBackend>) -> GpuDeviceOwner {
        let backend: Arc<dyn crate::gpu::GpuBackend> = backend.clone();
        GpuDeviceOwner::new(backend)
    }

    struct ExposureGpu;

    impl GpuGraphOperation for ExposureGpu {
        fn operation_id(&self) -> &'static str {
            "exposure"
        }

        fn kernel(&self) -> GpuKernel {
            GpuKernel::ExposureRgba32Float
        }
    }

    fn gpu_node(id: u64, input: u64, fingerprint: [u8; 32]) -> Node {
        Node {
            id: NodeId(id),
            inputs: vec![NodeId(input)],
            operation: "exposure".into(),
            parameter_fingerprint: fingerprint,
            algorithm_version: 1,
            enabled: true,
            input_halo: crate::graph::RoiHalo::default(),
        }
    }

    fn test_roi() -> Roi {
        Roi {
            x: 0,
            y: 0,
            width: 2,
            height: 2,
            scale_milli: 1000,
        }
    }

    fn request_backend() -> Option<Arc<WgpuBackend>> {
        match WgpuBackend::request(true) {
            Ok(backend) => Some(backend),
            Err(GpuError::AdapterUnavailable) => None,
            Err(error) => panic!("GPU initialization failed: {error}"),
        }
    }

    #[test]
    fn repeated_gpu_dispatches_keep_intermediate_tile_resident_until_readback() {
        let Some(backend) = request_backend() else {
            return;
        };
        let device = test_device(&backend);
        let source = TileRgba32f::new(test_roi(), vec![[0.1, 0.2, 2.0, 0.25]; 4]).unwrap();
        let mut resident = GpuResidentTile::upload(&device, &source).unwrap();
        resident.dispatch_exposure(1.0).unwrap();
        resident.dispatch_exposure(1.0).unwrap();
        let output = resident.readback().unwrap();
        assert_eq!(output.pixels(), &[[0.4, 0.8, 8.0, 0.25]; 4]);
    }

    #[test]
    fn strict_chain_executor_matches_cpu_math_on_fallback_adapter() {
        let Some(backend) = request_backend() else {
            return;
        };
        let device = test_device(&backend);
        let source = TileRgba32f::new(test_roi(), vec![[0.1, 0.2, 2.0, 0.25]; 4]).unwrap();
        let first = gpu_node(2, 1, [2; 32]);
        let second = gpu_node(3, 2, [3; 32]);
        let mut graph = ProcessingGraph::default();
        graph
            .insert(Node {
                id: NodeId(1),
                inputs: vec![],
                operation: "source".into(),
                parameter_fingerprint: [1; 32],
                algorithm_version: 1,
                enabled: true,
                input_halo: crate::graph::RoiHalo::default(),
            })
            .unwrap();
        graph.insert(first.clone()).unwrap();
        graph.insert(second.clone()).unwrap();

        let mut registry = GpuOperationRegistry::new();
        registry.register(Arc::new(ExposureGpu)).unwrap();
        let mut parameters = GpuGraphParameters::default();
        parameters
            .insert(
                first.id,
                GpuNodeParameters::new(
                    first.parameter_fingerprint,
                    GpuKernelParameters::Exposure { stops: 0.5 },
                )
                .unwrap(),
            )
            .unwrap();
        parameters
            .insert(
                second.id,
                GpuNodeParameters::new(
                    second.parameter_fingerprint,
                    GpuKernelParameters::Exposure { stops: 1.0 },
                )
                .unwrap(),
            )
            .unwrap();

        let executor = GpuLinearChainExecutor::new(device);
        let result = executor
            .execute(
                &graph,
                NodeId(3),
                test_roi(),
                &source,
                &registry,
                &parameters,
            )
            .unwrap();

        let multiplier = 2.0_f32.powf(0.5) * 2.0;
        for pixel in result.pixels() {
            assert!((pixel[0] - 0.1 * multiplier).abs() <= 1e-5);
            assert!((pixel[1] - 0.2 * multiplier).abs() <= 1e-5);
            assert!((pixel[2] - 2.0 * multiplier).abs() <= 1e-5);
            assert!((pixel[3] - 0.25).abs() <= 1e-5);
        }
        assert_eq!(source.pixels(), &[[0.1, 0.2, 2.0, 0.25]; 4]);
    }

    #[test]
    fn graph_parameters_drive_two_distinct_out_of_place_gpu_passes() {
        let Some(backend) = request_backend() else {
            return;
        };
        let device = test_device(&backend);
        let source = TileRgba32f::new(test_roi(), vec![[0.1, 0.2, 2.0, 0.25]; 4]).unwrap();
        let mut first_input = GpuResidentTile::upload(&device, &source).unwrap();
        let mut registry = GpuOperationRegistry::new();
        registry.register(Arc::new(ExposureGpu)).unwrap();

        let first = gpu_node(2, 1, [2; 32]);
        let second = gpu_node(3, 2, [3; 32]);
        let mut parameters = GpuGraphParameters::default();
        parameters
            .insert(
                first.id,
                GpuNodeParameters::new(
                    first.parameter_fingerprint,
                    GpuKernelParameters::Exposure { stops: 0.5 },
                )
                .unwrap(),
            )
            .unwrap();
        parameters
            .insert(
                second.id,
                GpuNodeParameters::new(
                    second.parameter_fingerprint,
                    GpuKernelParameters::Exposure { stops: 1.0 },
                )
                .unwrap(),
            )
            .unwrap();

        let mut first_output = first_input.allocate_output().unwrap();
        first_input
            .dispatch_into(&mut first_output, &first, &registry, &parameters)
            .unwrap();

        let mut second_output = first_output.allocate_output().unwrap();
        first_output
            .dispatch_into(&mut second_output, &second, &registry, &parameters)
            .unwrap();

        let result = second_output.readback().unwrap();
        let first_result = 2.0_f32.powf(0.5);
        let multiplier = first_result * 2.0;
        for pixel in result.pixels() {
            assert!((pixel[0] - 0.1 * multiplier).abs() <= 1e-6);
            assert!((pixel[1] - 0.2 * multiplier).abs() <= 1e-6);
            assert!((pixel[2] - 2.0 * multiplier).abs() <= 1e-6);
            assert!((pixel[3] - 0.25).abs() <= 1e-6);
        }
    }
}
