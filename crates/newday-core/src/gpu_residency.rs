//! Shared lifetime accounting for GPU-resident physical allocations.
//!
//! This module is deliberately backend-neutral. It decides when an allocation
//! becomes eligible for retirement; the device owner remains responsible for
//! waiting for the recorded submissions and releasing the native buffer.
use crate::gpu::GpuSubmission;
use std::collections::BTreeSet;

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
    in_flight: BTreeSet<GpuSubmission>,
    retired: bool,
}

impl GpuResidency {
    pub fn new(id: ResidencyId, read_leases: usize) -> Self {
        Self {
            id,
            read_leases,
            cache_pins: 0,
            in_flight: BTreeSet::new(),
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
        self.in_flight.iter().copied()
    }

    /// Record a use before releasing its read lease. A submission is not treated
    /// as complete until the device owner explicitly acknowledges its completion.
    pub fn record_submission(&mut self, submission: GpuSubmission) -> Result<(), ResidencyError> {
        self.ensure_live()?;
        self.in_flight.insert(submission);
        Ok(())
    }

    pub fn complete_submission(
        &mut self,
        submission: GpuSubmission,
    ) -> Result<(), ResidencyError> {
        self.ensure_live()?;
        if !self.in_flight.remove(&submission) {
            return Err(ResidencyError::UnknownSubmission(submission));
        }
        Ok(())
    }

    pub fn acquire_read_lease(&mut self) -> Result<ReadLease<'_>, ResidencyError> {
        self.ensure_live()?;
        self.read_leases = self.read_leases.saturating_add(1);
        Ok(ReadLease { residency: self })
    }

    pub fn acquire_cache_pin(&mut self) -> Result<CachePin<'_>, ResidencyError> {
        self.ensure_live()?;
        self.cache_pins = self.cache_pins.saturating_add(1);
        Ok(CachePin { residency: self })
    }

    /// Returns true only when every graph reader, GPU use and cache pin is gone.
    /// Calling this method does not release a backend allocation.
    pub fn is_retirable(&self) -> bool {
        !self.retired
            && self.read_leases == 0
            && self.cache_pins == 0
            && self.in_flight.is_empty()
    }

    /// Mark retirement exactly once after the backend owner has released the buffer.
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

    fn release_read_lease(&mut self) {
        debug_assert!(self.read_leases > 0);
        self.read_leases = self.read_leases.saturating_sub(1);
    }

    fn release_cache_pin(&mut self) {
        debug_assert!(self.cache_pins > 0);
        self.cache_pins = self.cache_pins.saturating_sub(1);
    }
}

/// Scoped graph-reader reference. Dropping it releases only the logical lease.
pub struct ReadLease<'a> {
    residency: &'a mut GpuResidency,
}

impl Drop for ReadLease<'_> {
    fn drop(&mut self) {
        self.residency.release_read_lease();
    }
}

/// Scoped cache ownership, independent from graph consumer references.
pub struct CachePin<'a> {
    residency: &'a mut GpuResidency,
}

impl Drop for CachePin<'_> {
    fn drop(&mut self) {
        self.residency.release_cache_pin();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn submission(sequence: u64) -> GpuSubmission {
        GpuSubmission { sequence }
    }

    #[test]
    fn allocation_waits_for_all_readers_and_all_gpu_submissions() {
        let mut residency = GpuResidency::new(ResidencyId(7), 2);
        residency.record_submission(submission(11)).unwrap();
        residency.record_submission(submission(12)).unwrap();

        // Simulate one branch completing while the other reader is still live.
        {
            let _branch = residency.acquire_read_lease().unwrap();
        }
        residency.complete_submission(submission(12)).unwrap();
        assert_eq!(residency.read_leases(), 2);
        assert!(!residency.is_retirable());

        // The second submission completes out of order; both must be acknowledged.
        residency.complete_submission(submission(11)).unwrap();
        assert!(!residency.is_retirable());

        // Release the two graph-owned references explicitly.
        residency.read_leases = 0;
        assert!(residency.is_retirable());
        residency.mark_retired().unwrap();
        assert!(residency.is_retired());
    }

    #[test]
    fn cache_pin_keeps_allocation_alive_after_graph_consumers_finish() {
        let mut residency = GpuResidency::new(ResidencyId(8), 0);
        {
            let _pin = residency.acquire_cache_pin().unwrap();
            assert_eq!(residency.cache_pins(), 1);
            assert!(!residency.is_retirable());
        }
        assert_eq!(residency.cache_pins(), 0);
        assert!(residency.is_retirable());
    }

    #[test]
    fn unknown_completion_does_not_change_pending_uses() {
        let mut residency = GpuResidency::new(ResidencyId(9), 0);
        residency.record_submission(submission(3)).unwrap();
        assert_eq!(
            residency.complete_submission(submission(4)),
            Err(ResidencyError::UnknownSubmission(submission(4)))
        );
        assert_eq!(residency.in_flight().collect::<Vec<_>>(), vec![submission(3)]);
    }

    #[test]
    fn retired_residency_rejects_new_ownership_or_completion() {
        let mut residency = GpuResidency::new(ResidencyId(10), 0);
        residency.mark_retired().unwrap();
        assert_eq!(residency.record_submission(submission(1)), Err(ResidencyError::Retired));
        assert_eq!(residency.acquire_cache_pin().err(), Some(ResidencyError::Retired));
    }

    #[test]
    fn multiple_consumers_are_counted_without_assuming_submission_order() {
        let mut residency = GpuResidency::new(ResidencyId(11), 3);
        for sequence in [40, 4, 17] {
            residency.record_submission(submission(sequence)).unwrap();
        }
        for sequence in [17, 40] {
            residency.complete_submission(submission(sequence)).unwrap();
        }
        assert!(!residency.is_retirable());
        residency.complete_submission(submission(4)).unwrap();
        assert!(!residency.is_retirable());
        residency.read_leases = 0;
        assert!(residency.is_retirable());
    }
}
