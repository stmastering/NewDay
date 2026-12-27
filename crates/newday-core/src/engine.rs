//! Reference CPU image primitives. These contracts are deliberately independent
//! of the eventual UI, RAW decoder and GPU backend.

use std::fmt;

/// ICC node adapter for profile-encoded RGB tiles. It is intentionally separate
/// from `LinearRgbImage`: ICC input values are in the source profile's device
/// coordinates and are not assumed to be scene-linear sRGB.
#[cfg(feature = "icc-lcms2")]
pub mod icc {
    use crate::icc::{IccError, RenderingIntent, RgbFloatTransform};

    pub struct IccTransformNode {
        transform: RgbFloatTransform,
    }

    impl IccTransformNode {
        pub fn new(
            source_profile: &[u8],
            destination_profile: &[u8],
            intent: RenderingIntent,
        ) -> Result<Self, IccError> {
            Ok(Self {
                transform: RgbFloatTransform::from_icc(
                    source_profile,
                    destination_profile,
                    intent,
                )?,
            })
        }

        /// Process one source-profile-encoded RGB tile into caller-owned output.
        pub fn apply_tile(
            &self,
            source: &[[f32; 3]],
            destination: &mut [[f32; 3]],
        ) -> Result<(), IccError> {
            self.transform.transform_into(source, destination)
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn node_transforms_encoded_rgb_tiles_without_full_frame_clone() {
            let context = lcms2::ThreadContext::new();
            let profile = lcms2::Profile::new_srgb_context(&context).icc().unwrap();
            let node =
                IccTransformNode::new(&profile, &profile, RenderingIntent::RelativeColorimetric)
                    .unwrap();

            let source = [[0.1, 0.2, 0.3], [1.2, -0.1, 0.5]];
            let mut output = [[0.0; 3]; 2];
            node.apply_tile(&source, &mut output).unwrap();
            for (actual, expected) in output.iter().flatten().zip(source.iter().flatten()) {
                assert!((*actual - *expected).abs() < 1e-4);
            }
        }
    }
}

/// Bounded byte cache for rendered tiles. The cache owns immutable shared payloads;
/// callers can keep an Arc alive after eviction without pinning the cache entry.
pub mod cache {
    use crate::graph::CacheKey;
    use std::collections::{BTreeMap, VecDeque};
    use std::sync::Arc;

    #[derive(Debug, Clone)]
    struct Entry {
        bytes: Arc<[u8]>,
        stamp: u64,
    }

    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    pub struct CacheStats {
        pub capacity_bytes: usize,
        pub resident_bytes: usize,
        pub entries: usize,
        pub hits: u64,
        pub misses: u64,
        pub evictions: u64,
    }

    /// Deterministic LRU cache with a strict resident-byte budget.
    ///
    /// Eviction removes cache ownership only; outstanding Arc handles remain valid.
    /// Oversized entries are returned to the caller but are not retained.
    #[derive(Debug)]
    pub struct TileCache {
        capacity_bytes: usize,
        resident_bytes: usize,
        clock: u64,
        entries: BTreeMap<CacheKey, Entry>,
        lru: VecDeque<(CacheKey, u64)>,
        hits: u64,
        misses: u64,
        evictions: u64,
    }

    impl TileCache {
        pub fn new(capacity_bytes: usize) -> Self {
            Self {
                capacity_bytes,
                resident_bytes: 0,
                clock: 0,
                entries: BTreeMap::new(),
                lru: VecDeque::new(),
                hits: 0,
                misses: 0,
                evictions: 0,
            }
        }

        fn next_stamp(&mut self) -> u64 {
            self.clock = self.clock.saturating_add(1);
            self.clock
        }

        // Hits append a new recency record. Periodic compaction bounds stale queue
        // records even when one hot entry is read indefinitely without evictions.
        fn compact_lru_if_needed(&mut self) {
            let threshold = self.entries.len().saturating_mul(4).saturating_add(64);
            if self.lru.len() > threshold {
                let mut ordered: Vec<_> = self
                    .entries
                    .iter()
                    .map(|(key, entry)| (entry.stamp, key.clone()))
                    .collect();
                ordered.sort_by_key(|(stamp, _)| *stamp);
                self.lru = ordered
                    .into_iter()
                    .map(|(stamp, key)| (key, stamp))
                    .collect();
            }
        }

        pub fn get(&mut self, key: &CacheKey) -> Option<Arc<[u8]>> {
            let stamp = self.next_stamp();
            match self.entries.get_mut(key) {
                Some(entry) => {
                    entry.stamp = stamp;
                    let bytes = Arc::clone(&entry.bytes);
                    self.lru.push_back((key.clone(), stamp));
                    self.hits = self.hits.saturating_add(1);
                    self.compact_lru_if_needed();
                    Some(bytes)
                }
                None => {
                    self.misses = self.misses.saturating_add(1);
                    None
                }
            }
        }

        pub fn insert(&mut self, key: CacheKey, bytes: Arc<[u8]>) {
            if let Some(previous) = self.entries.remove(&key) {
                self.resident_bytes = self.resident_bytes.saturating_sub(previous.bytes.len());
            }
            if bytes.is_empty() || bytes.len() > self.capacity_bytes || self.capacity_bytes == 0 {
                return;
            }

            let stamp = self.next_stamp();
            self.resident_bytes = self.resident_bytes.saturating_add(bytes.len());
            self.entries.insert(key.clone(), Entry { bytes, stamp });
            self.lru.push_back((key, stamp));
            self.evict_to_budget();
            self.compact_lru_if_needed();
        }

        fn evict_to_budget(&mut self) {
            while self.resident_bytes > self.capacity_bytes {
                let Some((key, stamp)) = self.lru.pop_front() else {
                    break;
                };
                let is_current = self
                    .entries
                    .get(&key)
                    .is_some_and(|entry| entry.stamp == stamp);
                if is_current {
                    if let Some(entry) = self.entries.remove(&key) {
                        self.resident_bytes = self.resident_bytes.saturating_sub(entry.bytes.len());
                        self.evictions = self.evictions.saturating_add(1);
                    }
                }
            }
        }

        pub fn remove(&mut self, key: &CacheKey) -> bool {
            let removed = if let Some(entry) = self.entries.remove(key) {
                self.resident_bytes = self.resident_bytes.saturating_sub(entry.bytes.len());
                true
            } else {
                false
            };
            self.compact_lru_if_needed();
            removed
        }

        pub fn clear(&mut self) {
            self.entries.clear();
            self.lru.clear();
            self.resident_bytes = 0;
        }

        pub fn stats(&self) -> CacheStats {
            CacheStats {
                capacity_bytes: self.capacity_bytes,
                resident_bytes: self.resident_bytes,
                entries: self.entries.len(),
                hits: self.hits,
                misses: self.misses,
                evictions: self.evictions,
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::graph::{NodeId, Quality, Roi};

        fn key(id: u64) -> CacheKey {
            CacheKey {
                source_fingerprint: [1; 32],
                node: NodeId(id),
                upstream_fingerprint: [2; 32],
                parameter_fingerprint: [3; 32],
                algorithm_version: 1,
                roi: Roi {
                    x: 0,
                    y: 0,
                    width: 16,
                    height: 16,
                    scale_milli: 1000,
                },
                quality: Quality::Preview,
                color_context_fingerprint: [4; 32],
            }
        }

        #[test]
        fn enforces_budget_with_least_recently_used_eviction() {
            let mut cache = TileCache::new(6);
            cache.insert(key(1), Arc::from([1_u8, 1, 1]));
            cache.insert(key(2), Arc::from([2_u8, 2, 2]));
            assert_eq!(cache.get(&key(1)).as_deref(), Some(&[1, 1, 1][..]));
            cache.insert(key(3), Arc::from([3_u8, 3, 3]));
            assert!(cache.get(&key(2)).is_none());
            assert!(cache.get(&key(1)).is_some());
            assert!(cache.get(&key(3)).is_some());
            let stats = cache.stats();
            assert_eq!(stats.resident_bytes, 6);
            assert_eq!(stats.entries, 2);
            assert_eq!(stats.evictions, 1);
        }

        #[test]
        fn replacing_entry_updates_accounting_and_oversized_data_is_not_cached() {
            let mut cache = TileCache::new(4);
            cache.insert(key(1), Arc::from([1_u8, 2, 3]));
            cache.insert(key(1), Arc::from([4_u8, 5]));
            assert_eq!(cache.stats().resident_bytes, 2);
            cache.insert(key(2), Arc::from([0_u8; 5]));
            assert!(cache.get(&key(2)).is_none());
            assert_eq!(cache.stats().resident_bytes, 2);
        }

        #[test]
        fn outstanding_handles_survive_eviction_and_clear() {
            let mut cache = TileCache::new(2);
            cache.insert(key(1), Arc::from([7_u8, 8]));
            let handle = cache.get(&key(1)).unwrap();
            cache.insert(key(2), Arc::from([9_u8, 10]));
            cache.clear();
            assert_eq!(&*handle, &[7, 8]);
            assert_eq!(cache.stats().resident_bytes, 0);
            assert_eq!(cache.stats().entries, 0);
        }

        #[test]
        fn zero_capacity_never_retains_entries() {
            let mut cache = TileCache::new(0);
            cache.insert(key(1), Arc::from([1_u8]));
            assert_eq!(cache.stats().entries, 0);
            assert_eq!(cache.stats().resident_bytes, 0);
        }

        #[test]
        fn repeated_removal_does_not_accumulate_stale_lru_records() {
            let mut cache = TileCache::new(1_000_000);
            for id in 0..10_000 {
                cache.insert(key(id), Arc::from([1_u8]));
                assert!(cache.remove(&key(id)));
            }
            assert!(cache.lru.len() <= cache.entries.len() * 4 + 64);
            assert_eq!(cache.stats().resident_bytes, 0);
        }

        #[test]
        fn empty_entries_are_rejected_and_hot_access_does_not_grow_lru_unbounded() {
            let mut cache = TileCache::new(8);
            cache.insert(key(1), Arc::from([]));
            assert_eq!(cache.stats().entries, 0);
            cache.insert(key(2), Arc::from([1_u8]));
            for _ in 0..10_000 {
                assert!(cache.get(&key(2)).is_some());
            }
            assert!(cache.lru.len() <= cache.entries.len() * 4 + 64);
        }
    }
}

/// Half-open image rectangle: [x, x + width) × [y, y + height).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Rect {
    pub fn right(self) -> u64 {
        u64::from(self.x) + u64::from(self.width)
    }
    pub fn bottom(self) -> u64 {
        u64::from(self.y) + u64::from(self.height)
    }

    pub fn intersect(self, bounds: Self) -> Self {
        let x0 = self.x.max(bounds.x);
        let y0 = self.y.max(bounds.y);
        let x1 = self.right().min(bounds.right()).max(u64::from(x0));
        let y1 = self.bottom().min(bounds.bottom()).max(u64::from(y0));
        Self {
            x: x0,
            y: y0,
            width: (x1 - u64::from(x0)) as u32,
            height: (y1 - u64::from(y0)) as u32,
        }
    }

    pub fn expand(self, halo: Halo, bounds: Self) -> Self {
        let x0 = self.x.saturating_sub(halo.left);
        let y0 = self.y.saturating_sub(halo.top);
        let x1 = self
            .right()
            .saturating_add(u64::from(halo.right))
            .min(u64::from(u32::MAX)) as u32;
        let y1 = self
            .bottom()
            .saturating_add(u64::from(halo.bottom))
            .min(u64::from(u32::MAX)) as u32;
        Self {
            x: x0,
            y: y0,
            width: x1.saturating_sub(x0),
            height: y1.saturating_sub(y0),
        }
        .intersect(bounds)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Halo {
    pub left: u32,
    pub top: u32,
    pub right: u32,
    pub bottom: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tile {
    /// Region written by this operation.
    pub output: Rect,
    /// Region the operation must read, including its neighborhood requirement.
    pub input: Rect,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineError {
    EmptyImage,
    ZeroTileSize,
    InvalidBufferLength { expected: usize, actual: usize },
    NonFiniteSample { index: usize, channel: usize },
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for EngineError {}

/// Deterministic row-major tile planner. Each output pixel belongs to exactly one tile;
/// input regions may overlap to satisfy convolution/demosaic neighborhood requirements.
pub fn plan_tiles(
    width: u32,
    height: u32,
    tile_width: u32,
    tile_height: u32,
    halo: Halo,
) -> Result<Vec<Tile>, EngineError> {
    if width == 0 || height == 0 {
        return Err(EngineError::EmptyImage);
    }
    if tile_width == 0 || tile_height == 0 {
        return Err(EngineError::ZeroTileSize);
    }
    let bounds = Rect {
        x: 0,
        y: 0,
        width,
        height,
    };
    let mut tiles = Vec::new();
    let mut y = 0;
    while y < height {
        let h = tile_height.min(height - y);
        let mut x = 0;
        while x < width {
            let w = tile_width.min(width - x);
            let output = Rect {
                x,
                y,
                width: w,
                height: h,
            };
            tiles.push(Tile {
                output,
                input: output.expand(halo, bounds),
            });
            x += w;
        }
        y += h;
    }
    Ok(tiles)
}

/// Scene-linear, interleaved RGB float image. Values are intentionally not clamped:
/// negative intermediate values and highlights above 1.0 are representable.
#[derive(Debug, Clone, PartialEq)]
pub struct LinearRgbImage {
    width: u32,
    height: u32,
    pixels: Vec<[f32; 3]>,
}

impl LinearRgbImage {
    pub fn new(width: u32, height: u32, pixels: Vec<[f32; 3]>) -> Result<Self, EngineError> {
        if width == 0 || height == 0 {
            return Err(EngineError::EmptyImage);
        }
        let expected = (width as usize)
            .checked_mul(height as usize)
            .ok_or(EngineError::EmptyImage)?;
        if pixels.len() != expected {
            return Err(EngineError::InvalidBufferLength {
                expected,
                actual: pixels.len(),
            });
        }
        for (index, pixel) in pixels.iter().enumerate() {
            for (channel, value) in pixel.iter().enumerate() {
                if !value.is_finite() {
                    return Err(EngineError::NonFiniteSample { index, channel });
                }
            }
        }
        Ok(Self {
            width,
            height,
            pixels,
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }
    pub fn height(&self) -> u32 {
        self.height
    }
    pub fn pixels(&self) -> &[[f32; 3]] {
        &self.pixels
    }
    pub fn pixels_mut(&mut self) -> &mut [[f32; 3]] {
        &mut self.pixels
    }

    /// Scene-referred exposure adjustment. No display encoding, tone mapping or clipping.
    pub fn apply_exposure(&mut self, stops: f32) -> Result<(), EngineError> {
        if !stops.is_finite() {
            return Err(EngineError::NonFiniteSample {
                index: 0,
                channel: 0,
            });
        }
        let multiplier = 2.0_f32.powf(stops);
        if !multiplier.is_finite() {
            return Err(EngineError::NonFiniteSample {
                index: 0,
                channel: 0,
            });
        }

        // Validate the complete result before mutating anything. A failed operation
        // must not leave a half-updated image in the document graph.
        for (index, pixel) in self.pixels.iter().enumerate() {
            for (channel, value) in pixel.iter().enumerate() {
                if !(*value * multiplier).is_finite() {
                    return Err(EngineError::NonFiniteSample { index, channel });
                }
            }
        }
        for pixel in &mut self.pixels {
            for value in pixel {
                *value *= multiplier;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tile_plan_covers_image_once_in_row_major_order() {
        let tiles = plan_tiles(5, 3, 2, 2, Halo::default()).unwrap();
        assert_eq!(tiles.len(), 6);
        assert_eq!(
            tiles[0].output,
            Rect {
                x: 0,
                y: 0,
                width: 2,
                height: 2
            }
        );
        assert_eq!(
            tiles[1].output,
            Rect {
                x: 2,
                y: 0,
                width: 2,
                height: 2
            }
        );
        assert_eq!(
            tiles[2].output,
            Rect {
                x: 4,
                y: 0,
                width: 1,
                height: 2
            }
        );
        let area: u64 = tiles
            .iter()
            .map(|t| u64::from(t.output.width) * u64::from(t.output.height))
            .sum();
        assert_eq!(area, 15);
    }

    #[test]
    fn halo_expands_reads_but_is_clipped_to_image() {
        let tiles = plan_tiles(
            8,
            8,
            4,
            4,
            Halo {
                left: 1,
                top: 1,
                right: 2,
                bottom: 2,
            },
        )
        .unwrap();
        assert_eq!(
            tiles[0].input,
            Rect {
                x: 0,
                y: 0,
                width: 6,
                height: 6
            }
        );
        assert_eq!(
            tiles[3].input,
            Rect {
                x: 3,
                y: 3,
                width: 5,
                height: 5
            }
        );
    }

    #[test]
    fn rejects_zero_tile_dimensions() {
        assert_eq!(
            plan_tiles(10, 10, 0, 4, Halo::default()),
            Err(EngineError::ZeroTileSize)
        );
    }

    #[test]
    fn exposure_preserves_hdr_and_does_not_clamp() {
        let mut image = LinearRgbImage::new(1, 1, vec![[0.18, 1.0, 2.0]]).unwrap();
        image.apply_exposure(1.0).unwrap();
        assert_eq!(image.pixels(), &[[0.36, 2.0, 4.0]]);
    }

    #[test]
    fn failed_exposure_is_transactional() {
        let mut image =
            LinearRgbImage::new(2, 1, vec![[1.0, 2.0, 3.0], [f32::MAX, 1.0, 1.0]]).unwrap();
        let original = image.clone();
        assert!(image.apply_exposure(1.0).is_err());
        assert_eq!(image, original);
    }

    #[test]
    fn rejects_nan_input() {
        assert!(matches!(
            LinearRgbImage::new(1, 1, vec![[f32::NAN, 0.0, 0.0]]),
            Err(EngineError::NonFiniteSample { .. })
        ));
    }
}

#[cfg(test)]
mod gpu_contract_tests {
    use super::*;

    #[test]
    fn packed_float_rgba_exposure_reference_preserves_alpha_and_hdr() {
        let source = [[0.18_f32, 0.5, 2.0], [-0.25, 1.25, 4.0]];
        let mut image = LinearRgbImage::new(2, 1, source.to_vec()).unwrap();
        image.apply_exposure(1.0).unwrap();
        assert_eq!(image.pixels(), &[[0.36, 1.0, 4.0], [-0.5, 2.5, 8.0]]);
    }
}
