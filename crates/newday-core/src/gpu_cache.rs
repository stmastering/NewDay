//! Bounded, device-generation-scoped cache for GPU-resident allocations.
//!
//! The cache owns one explicit cache pin per entry. Eviction removes that pin
//! and returns the allocation to the caller; the caller must transfer it to the
//! device retirement queue. Read leases and in-flight submissions remain governed
//! by the allocation's residency state and cannot be bypassed by cache eviction.

use crate::{
    gpu_residency::{GpuResidentAllocation, GpuResidentCachePin, ResidencyError},
    gpu_retirement::GpuDeviceGeneration,
    graph::CacheKey,
};
use std::collections::{BTreeMap, VecDeque};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuResidentCacheError {
    WrongDeviceGeneration,
    EntryTooLarge { allocation_bytes: u64, capacity_bytes: u64 },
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

    /// Return a fresh cache pin for a hit. The returned pin keeps the native
    /// allocation alive even if its entry is subsequently evicted.
    pub fn get(
        &mut self,
        key: &CacheKey,
    ) -> Result<Option<GpuResidentCachePin>, GpuResidentCacheError> {
        let stamp = self.next_stamp();
        let Some(entry) = self.entries.get_mut(key) else {
            self.misses = self.misses.saturating_add(1);
            return Ok(None);
        };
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

    fn evict_oldest(&mut self) -> Option<GpuResidentAllocation> {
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

