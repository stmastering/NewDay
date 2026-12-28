//! Shared lifetime accounting for GPU-resident physical allocations.
//!
//! This backend-neutral layer decides when a physical allocation is eligible
//! for retirement. The device owner remains responsible for confirming GPU
//! completion and releasing the native buffer.
use crate::gpu::GpuSubmission;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ResidencyId(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResidencyError {
    Retired,
    UnknownSubmission(GpuSubmission),
}

/// Accounting state for one physical allocation shared by graph consumers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuResidency {
    id: ResidencyId,
    read_leases: usize,
    cache_pins: usize,
    in_flight: BTreeMap<u64, usize>,
    retired: bool,
}

impl GpuResidency {
    pub fn new(id: ResidencyId) -> Self {
        Self {
            id,
            read_leases: 0,
            cache_pins: 0,
            in_flight: BTreeMap::new(),
            retired: false,
        }
    }

    pub fn id(&self) -> ResidencyId {
        self.id
    }

    pub fn read_leases(&self) -> usize {
        self.read_leases
    }

    pub fn cache_pins(&self) -> usize {
        self.cache_pins
    }

    pub fn in_flight(&self) -> impl Iterator<Item = GpuSubmission> + '_ {
        self.in_flight.keys().copied().map(|sequence| GpuSubmission { sequence })
    }

    /// Create one owned graph-reader reference.
    pub fn acquire_read_lease(&mut self) -> Result<ReadLease<'_>, ResidencyError> {
        self.ensure_live()?;
        self.read_leases = self
            .read_leases
            .checked_add(1)
            .expect("read lease count overflow");
        Ok(ReadLease { residency: self })
    }

    /// Create one cache reference, independent from graph consumers.
    pub fn acquire_cache_pin(&mut self) -> Result<CachePin<'_>, ResidencyError> {
        self.ensure_live()?;
        self.cache_pins = self
            .cache_pins
            .checked_add(1)
            .expect("cache pin count overflow");
        Ok(CachePin { residency: self })
    }

    /// Record every queue submission which may still access this allocation.
    /// A submission is not complete until explicitly acknowledged by the
    /// device owner after its backend synchronization/completion operation.
    pub fn record_submission(&mut self, submission: GpuSubmission) -> Result<(), ResidencyError> {
        self.ensure_live()?;
        let uses = self.in_flight.entry(submission.sequence).or_default();
        *uses = uses.checked_add(1).expect("GPU submission use count overflow");
        Ok(())
    }

    pub fn complete_submission(&mut self, submission: GpuSubmission) -> Result<(), ResidencyError> {
        self.ensure_live()?;
        let Some(uses) = self.in_flight.get_mut(&submission.sequence) else {
            return Err(ResidencyError::UnknownSubmission(submission));
        };
        *uses -= 1;
        if *uses == 0 {
            self.in_flight.remove(&submission.sequence);
        }
        Ok(())
    }

    /// True only when graph readers, GPU submissions and cache pins are all gone.
    /// This does not itself release a backend allocation.
    pub fn is_retirable(&self) -> bool {
        !self.retired && self.read_leases == 0 && self.cache_pins == 0 && self.in_flight.is_empty()
    }

    /// Mark retirement after the device owner has actually released the buffer.
    pub fn mark_retired(&mut self) -> Result<(), ResidencyError> {
        self.ensure_live()?;
        if !self.is_retirable() {
            return Err(ResidencyError::Retired);
        }
        self.retired = true;
        Ok(())
    }

    pub fn is_retired(&self) -> bool {
        self.retired
    }

    fn ensure_live(&self) -> Result<(), ResidencyError> {
        if self.retired {
            Err(ResidencyError::Retired)
        } else {
            Ok(())
        }
    }
}

/// Scoped graph-reader reference. Dropping it releases one logical lease.
pub struct ReadLease<'a> {
    residency: &'a mut GpuResidency,
}

impl Drop for ReadLease<'_> {
    fn drop(&mut self) {
        debug_assert!(self.residency.read_leases > 0);
        self.residency.read_leases -= 1;
    }
}

/// Scoped cache ownership. Dropping it releases one cache pin.
pub struct CachePin<'a> {
    residency: &'a mut GpuResidency,
}

impl Drop for CachePin<'_> {
    fn drop(&mut self) {
        debug_assert!(self.residency.cache_pins > 0);
        self.residency.cache_pins -= 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn submission(sequence: u64) -> GpuSubmission {
        GpuSubmission { sequence }
    }

    #[test]
    fn allocation_waits_for_each_reader_and_each_submission() {
        let mut residency = GpuResidency::new(ResidencyId(7));
        let first = residency.acquire_read_lease().unwrap();
        let second = residency.acquire_read_lease().unwrap();
        assert_eq!(residency.read_leases(), 2);

        residency.record_submission(submission(11)).unwrap();
        residency.record_submission(submission(12)).unwrap();
        residency.complete_submission(submission(12)).unwrap();
        assert!(!residency.is_retirable());

        // The outstanding submission finishes out of order.
        residency.complete_submission(submission(11)).unwrap();
        assert!(!residency.is_retirable());

        drop(first);
        assert_eq!(residency.read_leases(), 1);
        assert!(!residency.is_retirable());
        drop(second);
        assert!(residency.is_retirable());
        residency.mark_retired().unwrap();
        assert!(residency.is_retired());
    }

    #[test]
    fn cache_pin_keeps_allocation_alive_after_graph_consumers_finish() {
        let mut residency = GpuResidency::new(ResidencyId(8));
        let lease = residency.acquire_read_lease().unwrap();
        let pin = residency.acquire_cache_pin().unwrap();
        drop(lease);
        assert_eq!(residency.read_leases(), 0);
        assert_eq!(residency.cache_pins(), 1);
        assert!(!residency.is_retirable());
        drop(pin);
        assert!(residency.is_retirable());
    }

    #[test]
    fn unknown_completion_does_not_change_pending_uses() {
        let mut residency = GpuResidency::new(ResidencyId(9));
        residency.record_submission(submission(3)).unwrap();
        assert_eq!(
            residency.complete_submission(submission(4)),
            Err(ResidencyError::UnknownSubmission(submission(4)))
        );
        assert_eq!(
            residency.in_flight().collect::<Vec<_>>(),
            vec![submission(3)]
        );
    }

    #[test]
    fn repeated_buffer_uses_with_same_submission_are_counted_separately() {
        let mut residency = GpuResidency::new(ResidencyId(12));
        let submission = submission(5);
        residency.record_submission(submission).unwrap();
        residency.record_submission(submission).unwrap();

        residency.complete_submission(submission).unwrap();
        assert_eq!(residency.in_flight().collect::<Vec<_>>(), vec![submission]);
        assert!(!residency.is_retirable());

        residency.complete_submission(submission).unwrap();
        assert!(residency.is_retirable());
    }

    #[test]
    fn retired_residency_rejects_new_ownership_or_completion() {
        let mut residency = GpuResidency::new(ResidencyId(10));
        residency.mark_retired().unwrap();
        assert_eq!(
            residency.record_submission(submission(1)),
            Err(ResidencyError::Retired)
        );
        assert_eq!(
            residency.acquire_cache_pin().err(),
            Some(ResidencyError::Retired)
        );
    }

    #[test]
    fn independent_readers_do_not_assume_submission_order() {
        let mut residency = GpuResidency::new(ResidencyId(11));
        let first = residency.acquire_read_lease().unwrap();
        let second = residency.acquire_read_lease().unwrap();
        let third = residency.acquire_read_lease().unwrap();

        for sequence in [40, 4, 17] {
            residency.record_submission(submission(sequence)).unwrap();
        }
        for sequence in [17, 40] {
            residency.complete_submission(submission(sequence)).unwrap();
        }
        assert!(!residency.is_retirable());
        residency.complete_submission(submission(4)).unwrap();
        drop(first);
        drop(second);
        assert!(!residency.is_retirable());
        drop(third);
        assert!(residency.is_retirable());
    }
}
