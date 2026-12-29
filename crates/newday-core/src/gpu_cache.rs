//! Bounded, device-generation-scoped cache for GPU-resident allocations.
//!
//! The cache owns one explicit cache pin per entry. Eviction removes that pin
//! and returns the allocation to the caller; the caller must transfer it to the
//! device retirement queue. Read leases and in-flight submissions remain governed
//! by the allocation's residency state and cannot be bypassed by cache eviction.

use crate::{
    gpu_residency::{
        GpuResidentAllocation, GpuResidentCachePin, GpuResidentReadLease, ResidencyError,
    },
    gpu_retirement::{GpuDeviceGeneration, GpuDeviceOwner, RetirementQueueError, RetirementTicket},
    graph::CacheKey,
};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::Mutex,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuResidentCacheError {
    WrongDeviceGeneration,
    EntryTooLarge {
        allocation_bytes: u64,
        capacity_bytes: u64,
    },
    Residency(ResidencyError),
}

impl std::fmt::Display for GpuResidentCacheError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{self:?}")
    }
}

impl std::error::Error for GpuResidentCacheError {}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GpuResidentCacheStats {
    pub capacity_bytes: u64,
    pub resident_bytes: u64,
    pub entries: usize,
    pub hits: u64,
    pub misses: u64,
    pub evictions: u64,
}

struct Entry {
    allocation: GpuResidentAllocation,
    _cache_pin: GpuResidentCachePin,
    allocation_bytes: u64,
    stamp: u64,
}

/// Deterministic LRU cache for resident allocations from exactly one device
/// generation. Evicted allocations are returned for explicit safe retirement.
pub struct GpuResidentCache {
    generation: GpuDeviceGeneration,
    capacity_bytes: u64,
    resident_bytes: u64,
    clock: u64,
    entries: BTreeMap<CacheKey, Entry>,
    lru: VecDeque<(CacheKey, u64)>,
    hits: u64,
    misses: u64,
    evictions: u64,
}

impl GpuResidentCache {
    pub fn new(generation: GpuDeviceGeneration, capacity_bytes: u64) -> Self {
        Self {
            generation,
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

    /// Remove entries after the owning device generation has become invalid.
    ///
    /// Removed allocations are returned in deterministic LRU order. The caller
    /// must transfer each allocation to the matching device retirement queue;
    /// invalidation never silently drops allocation ownership.
    pub fn invalidate_stale(
        &mut self,
        device: &GpuDeviceOwner,
    ) -> Result<Vec<GpuResidentAllocation>, GpuResidentCacheError> {
        if device.generation() != self.generation {
            return Err(GpuResidentCacheError::WrongDeviceGeneration);
        }
        if device.is_valid() {
            return Ok(Vec::new());
        }
        Ok(self.clear())
    }

    /// Return a fresh cache pin only while the owning device generation is active.
    /// A loss-triggered miss leaves the stale entry owned by this cache; call
    /// `invalidate_stale` to extract it for explicit retirement.
    pub fn get(
        &mut self,
        key: &CacheKey,
    ) -> Result<Option<GpuResidentCachePin>, GpuResidentCacheError> {
        let stamp = self.next_stamp();
        let Some(entry) = self.entries.get_mut(key) else {
            self.misses = self.misses.saturating_add(1);
            return Ok(None);
        };
        if !entry.allocation.device_activity().is_valid() {
            self.misses = self.misses.saturating_add(1);
            return Ok(None);
        }
        let pin = entry
            .allocation
            .acquire_cache_pin()
            .map_err(GpuResidentCacheError::Residency)?;
        entry.stamp = stamp;
        self.lru.push_back((key.clone(), stamp));
        self.hits = self.hits.saturating_add(1);
        self.compact_lru_if_needed();
        Ok(Some(pin))
    }

    /// Return a cache pin and read lease for an active-generation cache hit.
    /// Keep both values alive for the complete consumer lifetime.
    pub fn get_with_read_lease(
        &mut self,
        key: &CacheKey,
    ) -> Result<Option<(GpuResidentCachePin, GpuResidentReadLease)>, GpuResidentCacheError> {
        let Some(pin) = self.get(key)? else {
            return Ok(None);
        };
        let lease = pin
            .allocation()
            .acquire_read_lease()
            .map_err(GpuResidentCacheError::Residency)?;
        Ok(Some((pin, lease)))
    }

    /// Insert an allocation. On success, returns entries evicted to satisfy the
    /// cache capacity; callers must retire every returned allocation. On error,
    /// ownership of the rejected allocation is returned unchanged.
    pub fn insert(
        &mut self,
        key: CacheKey,
        allocation: GpuResidentAllocation,
    ) -> Result<Vec<GpuResidentAllocation>, (GpuResidentAllocation, GpuResidentCacheError)> {
        if allocation.device_generation() != self.generation {
            return Err((allocation, GpuResidentCacheError::WrongDeviceGeneration));
        }
        let allocation_bytes = allocation.descriptor().allocation_bytes;
        if allocation_bytes == 0 || allocation_bytes > self.capacity_bytes {
            return Err((
                allocation,
                GpuResidentCacheError::EntryTooLarge {
                    allocation_bytes,
                    capacity_bytes: self.capacity_bytes,
                },
            ));
        }
        let cache_pin = match allocation.acquire_cache_pin() {
            Ok(pin) => pin,
            Err(error) => {
                return Err((allocation, GpuResidentCacheError::Residency(error)));
            }
        };

        let mut evicted = Vec::new();
        if let Some(previous) = self.remove_entry(&key) {
            evicted.push(previous);
        }
        let stamp = self.next_stamp();
        self.resident_bytes = self.resident_bytes.saturating_add(allocation_bytes);
        self.entries.insert(
            key.clone(),
            Entry {
                allocation,
                _cache_pin: cache_pin,
                allocation_bytes,
                stamp,
            },
        );
        self.lru.push_back((key, stamp));
        while self.resident_bytes > self.capacity_bytes {
            if let Some(allocation) = self.evict_oldest() {
                evicted.push(allocation);
            } else {
                break;
            }
        }
        self.compact_lru_if_needed();
        Ok(evicted)
    }

    /// Remove one entry and release its cache pin. The returned allocation is
    /// not yet retired; pass it to the matching GpuDeviceOwner.
    pub fn remove(&mut self, key: &CacheKey) -> Option<GpuResidentAllocation> {
        let allocation = self.remove_entry(key);
        self.compact_lru_if_needed();
        allocation
    }

    /// Evict all entries in deterministic least-recently-used order.
    pub fn clear(&mut self) -> Vec<GpuResidentAllocation> {
        let mut evicted = Vec::with_capacity(self.entries.len());
        while let Some(allocation) = self.evict_oldest() {
            evicted.push(allocation);
        }
        self.lru.clear();
        evicted
    }

    fn remove_entry(&mut self, key: &CacheKey) -> Option<GpuResidentAllocation> {
        let entry = self.entries.remove(key)?;
        self.resident_bytes = self.resident_bytes.saturating_sub(entry.allocation_bytes);
        let Entry {
            allocation,
            _cache_pin,
            ..
        } = entry;
        drop(_cache_pin);
        Some(allocation)
    }

    /// Evict and return the least-recently-used allocation, if any.
    ///
    /// The caller must pass the returned allocation to the matching device
    /// retirement queue. Removing the cache pin does not imply native release:
    /// external pins, read leases and in-flight submissions remain authoritative.
    pub fn evict_oldest(&mut self) -> Option<GpuResidentAllocation> {
        while let Some((key, stamp)) = self.lru.pop_front() {
            let is_current = self
                .entries
                .get(&key)
                .is_some_and(|entry| entry.stamp == stamp);
            if is_current {
                self.evictions = self.evictions.saturating_add(1);
                return self.remove_entry(&key);
            }
        }
        None
    }

    pub fn stats(&self) -> GpuResidentCacheStats {
        GpuResidentCacheStats {
            capacity_bytes: self.capacity_bytes,
            resident_bytes: self.resident_bytes,
            entries: self.entries.len(),
            hits: self.hits,
            misses: self.misses,
            evictions: self.evictions,
        }
    }
}

/// Errors that prevent a cache eviction from entering its retirement backlog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuCacheRetirementError {
    WrongDeviceGeneration,
    QueuePoisoned,
}

/// Result of retrying allocations retained after a retirement attempt was blocked.
#[derive(Debug, Default)]
pub struct GpuCacheRetirementPoll {
    pub submitted: Vec<RetirementTicket>,
    pub deferred: usize,
    pub errors: Vec<RetirementQueueError>,
}

/// Holds evicted allocations until the device owner can accept them for retirement.
/// A failed enqueue retains ownership and is retried on the next explicit poll.
pub struct GpuCacheRetirementQueue {
    generation: GpuDeviceGeneration,
    pending: Mutex<VecDeque<GpuResidentAllocation>>,
}

impl GpuCacheRetirementQueue {
    pub fn new(generation: GpuDeviceGeneration) -> Self {
        Self {
            generation,
            pending: Mutex::new(VecDeque::new()),
        }
    }

    /// Transfer an evicted allocation, or retain it for a later retry.
    /// Ok(None) means ownership was retained; native release has not occurred.
    pub fn retire_or_defer(
        &self,
        device: &GpuDeviceOwner,
        allocation: GpuResidentAllocation,
    ) -> Result<Option<RetirementTicket>, (GpuResidentAllocation, GpuCacheRetirementError)> {
        if device.generation() != self.generation
            || allocation.device_generation() != self.generation
        {
            return Err((allocation, GpuCacheRetirementError::WrongDeviceGeneration));
        }
        match device.retire(allocation) {
            Ok(ticket) => Ok(Some(ticket)),
            Err((allocation, _error)) => {
                let mut pending = match self.pending.lock() {
                    Ok(pending) => pending,
                    Err(_) => return Err((allocation, GpuCacheRetirementError::QueuePoisoned)),
                };
                pending.push_back(allocation);
                Ok(None)
            }
        }
    }

    /// Retry every allocation currently retained by this queue exactly once.
    pub fn retry_pending(
        &self,
        device: &GpuDeviceOwner,
    ) -> Result<GpuCacheRetirementPoll, GpuCacheRetirementError> {
        if device.generation() != self.generation {
            return Err(GpuCacheRetirementError::WrongDeviceGeneration);
        }
        let mut pending = self
            .pending
            .lock()
            .map_err(|_| GpuCacheRetirementError::QueuePoisoned)?;
        let attempts = pending.len();
        let mut result = GpuCacheRetirementPoll::default();
        for _ in 0..attempts {
            let Some(allocation) = pending.pop_front() else {
                break;
            };
            match device.retire(allocation) {
                Ok(ticket) => result.submitted.push(ticket),
                Err((allocation, error)) => {
                    pending.push_back(allocation);
                    result.deferred += 1;
                    result.errors.push(error);
                }
            }
        }
        Ok(result)
    }

    pub fn pending_count(&self) -> Result<usize, GpuCacheRetirementError> {
        self.pending
            .lock()
            .map(|pending| pending.len())
            .map_err(|_| GpuCacheRetirementError::QueuePoisoned)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        gpu::{
            AdapterId, GpuBackend, GpuBufferDescriptor, GpuBufferId, GpuBufferLayout,
            GpuCapabilities, GpuError, GpuKernelParameters, GpuPixelFormat, GpuReadback,
            GpuSubmission,
        },
        gpu_allocation_budget::GpuAllocationKind,
        gpu_retirement::GpuDeviceOwner,
        graph::{NodeId, Quality, Roi},
    };
    use std::sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    };

    struct MockBackend {
        next_id: AtomicU64,
        device_lost: std::sync::atomic::AtomicBool,
    }

    impl MockBackend {
        fn new() -> Self {
            Self {
                next_id: AtomicU64::new(1),
                device_lost: std::sync::atomic::AtomicBool::new(false),
            }
        }
    }

    impl GpuBackend for MockBackend {
        fn device_lost_error(&self) -> Option<GpuError> {
            self.device_lost
                .load(Ordering::SeqCst)
                .then(|| GpuError::DeviceLost("injected cache-test device loss".into()))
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

        fn allocate(&self, layout: GpuBufferLayout) -> Result<GpuBufferDescriptor, GpuError> {
            Ok(GpuBufferDescriptor {
                id: GpuBufferId(self.next_id.fetch_add(1, Ordering::Relaxed)),
                adapter: self.adapter_id(),
                layout,
                allocation_bytes: layout.byte_len()?,
            })
        }

        fn release(&self, _buffer: GpuBufferId) -> Result<(), GpuError> {
            Ok(())
        }

        fn upload(
            &self,
            layout: GpuBufferLayout,
            _bytes: &[u8],
        ) -> Result<GpuBufferDescriptor, GpuError> {
            self.allocate(layout)
        }

        fn readback(&self, _buffer: GpuBufferId) -> Result<GpuReadback, GpuError> {
            Err(GpuError::Backend("readback not used by cache tests".into()))
        }

        fn dispatch(
            &self,
            _buffer: GpuBufferId,
            _parameters: GpuKernelParameters,
        ) -> Result<GpuSubmission, GpuError> {
            Err(GpuError::Backend("dispatch not used by cache tests".into()))
        }

        fn dispatch_into(
            &self,
            _input: GpuBufferId,
            _output: GpuBufferId,
            _parameters: GpuKernelParameters,
        ) -> Result<GpuSubmission, GpuError> {
            Err(GpuError::Backend("dispatch not used by cache tests".into()))
        }

        fn synchronize(&self, _submission: GpuSubmission) -> Result<(), GpuError> {
            Ok(())
        }
    }

    fn key(node: u64) -> CacheKey {
        CacheKey {
            source_fingerprint: [1; 32],
            node: NodeId(node),
            upstream_fingerprint: [2; 32],
            parameter_fingerprint: [3; 32],
            algorithm_version: 1,
            roi: Roi {
                x: 0,
                y: 0,
                width: 1,
                height: 1,
                scale_milli: 1000,
            },
            quality: Quality::Preview,
            color_context_fingerprint: [4; 32],
        }
    }

    fn allocation(device: &GpuDeviceOwner) -> GpuResidentAllocation {
        let layout = GpuBufferLayout::tight(1, 1, GpuPixelFormat::Rgba32Float).unwrap();
        let mut reservation = device
            .reserve_allocation(layout, GpuAllocationKind::Buffer)
            .unwrap();
        let descriptor = device.backend().allocate(layout).unwrap();
        reservation.reconcile_descriptor(&descriptor).unwrap();
        device.create_allocation(descriptor, reservation.into_resource_charge())
    }

    #[test]
    fn cache_evicts_least_recently_used_and_returns_ownership() {
        let backend = Arc::new(MockBackend::new());
        let device = GpuDeviceOwner::with_allocation_budget(backend, 1024);
        let mut cache = GpuResidentCache::new(device.generation(), 32);
        cache.insert(key(1), allocation(&device)).unwrap();
        cache.insert(key(2), allocation(&device)).unwrap();

        let hit = cache.get(&key(1)).unwrap().unwrap();
        drop(hit);
        let evicted = cache.insert(key(3), allocation(&device)).unwrap();

        assert_eq!(evicted.len(), 1);
        assert_eq!(cache.stats().entries, 2);
        assert_eq!(cache.stats().resident_bytes, 32);
        assert_eq!(cache.stats().evictions, 1);
        assert!(cache.get(&key(2)).unwrap().is_none());

        let retired = evicted.into_iter().next().unwrap();
        let ticket = device.retire(retired).unwrap();
        device.poll_retirements().unwrap();
        assert!(device.is_retired(ticket).unwrap());
    }

    #[test]
    fn outstanding_cache_hit_pin_blocks_retirement_after_eviction() {
        let backend = Arc::new(MockBackend::new());
        let device = GpuDeviceOwner::with_allocation_budget(backend, 1024);
        let mut cache = GpuResidentCache::new(device.generation(), 16);
        cache.insert(key(1), allocation(&device)).unwrap();
        let hit = cache.get(&key(1)).unwrap().unwrap();
        let allocation = cache.remove(&key(1)).unwrap();

        let (allocation, error) = device.retire(allocation).unwrap_err();
        assert!(matches!(
            error,
            crate::gpu_retirement::RetirementQueueError::Allocation(_)
        ));
        drop(hit);
        let ticket = device.retire(allocation).unwrap();
        device.poll_retirements().unwrap();
        assert!(device.is_retired(ticket).unwrap());
    }

    #[test]
    fn retirement_backlog_retries_after_cache_hit_pin_is_released() {
        let device = GpuDeviceOwner::with_allocation_budget(Arc::new(MockBackend::new()), 1024);
        let mut cache = GpuResidentCache::new(device.generation(), 16);
        cache.insert(key(1), allocation(&device)).unwrap();
        let (pin, lease) = cache.get_with_read_lease(&key(1)).unwrap().unwrap();
        let evicted = cache.remove(&key(1)).unwrap();
        let backlog = GpuCacheRetirementQueue::new(device.generation());

        assert!(backlog.retire_or_defer(&device, evicted).unwrap().is_none());
        assert_eq!(backlog.pending_count().unwrap(), 1);
        let blocked = backlog.retry_pending(&device).unwrap();
        assert_eq!(blocked.deferred, 1);
        assert!(blocked.submitted.is_empty());

        drop(lease);
        drop(pin);
        let retried = backlog.retry_pending(&device).unwrap();
        assert_eq!(retried.deferred, 0);
        assert_eq!(retried.submitted.len(), 1);
        device.poll_retirements().unwrap();
        assert!(device.is_retired(retried.submitted[0]).unwrap());
        assert_eq!(backlog.pending_count().unwrap(), 0);
    }

    #[test]
    fn lost_device_cache_hit_misses_and_invalidation_transfers_entries_for_retirement() {
        let backend = Arc::new(MockBackend::new());
        let device = GpuDeviceOwner::with_allocation_budget(backend.clone(), 1024);
        let mut cache = GpuResidentCache::new(device.generation(), 16);
        cache.insert(key(1), allocation(&device)).unwrap();
        assert!(cache.get(&key(1)).unwrap().is_some());

        backend.lose_device();
        assert!(cache.get(&key(1)).unwrap().is_none());
        assert_eq!(cache.stats().entries, 1);

        let stale = cache.invalidate_stale(&device).unwrap();
        assert_eq!(stale.len(), 1);
        assert_eq!(cache.stats().entries, 0);
        let ticket = device.retire(stale.into_iter().next().unwrap()).unwrap();
        let poll = device.poll_retirements().unwrap();
        assert_eq!(poll.completed_allocations, 1);
        assert!(device.is_retired(ticket).unwrap());
    }

    #[test]
    fn lost_device_cache_hit_misses_and_invalidation_transfers_entries_for_retirement() {
        let backend = Arc::new(MockBackend::new());
        let device = GpuDeviceOwner::with_allocation_budget(backend.clone(), 1024);
        let mut cache = GpuResidentCache::new(device.generation(), 16);
        cache.insert(key(1), allocation(&device)).unwrap();
        assert!(cache.get(&key(1)).unwrap().is_some());

        backend.device_lost.store(true, Ordering::SeqCst);
        assert!(cache.get(&key(1)).unwrap().is_none());
        assert_eq!(cache.stats().entries, 1);

        let stale = cache.invalidate_stale(&device).unwrap();
        assert_eq!(stale.len(), 1);
        assert_eq!(cache.stats().entries, 0);
        let ticket = device.retire(stale.into_iter().next().unwrap()).unwrap();
        let poll = device.poll_retirements().unwrap();
        assert_eq!(poll.completed_allocations, 1);
        assert!(device.is_retired(ticket).unwrap());
    }

    #[test]
    fn rejects_allocation_from_another_device_generation() {
        let first = GpuDeviceOwner::with_allocation_budget(Arc::new(MockBackend::new()), 1024);
        let second = GpuDeviceOwner::with_allocation_budget(Arc::new(MockBackend::new()), 1024);
        let mut cache = GpuResidentCache::new(first.generation(), 16);
        let allocation = allocation(&second);
        let (allocation, error) = cache.insert(key(1), allocation).unwrap_err();
        assert_eq!(error, GpuResidentCacheError::WrongDeviceGeneration);
        drop(allocation);
    }
}
