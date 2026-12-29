//! Device-generation-scoped admission for physical GPU allocations.
//!
//! This policy layer is backend-neutral. Callers must reserve before a native
//! allocation, reconcile the returned descriptor, and transfer the charge into
//! the exact owner that performs final native release.

use crate::gpu::{GpuBufferDescriptor, GpuBufferLayout, GpuError};
use crate::gpu_budget::{GpuMemoryBudget, GpuMemoryBudgetError, GpuMemoryReservation};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuAllocationKind {
    Buffer,
    Upload,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GpuAllocationAdmissionError {
    Layout(GpuError),
    Budget(GpuMemoryBudgetError),
    DescriptorLayoutMismatch,
    DescriptorHasNoPhysicalSize,
}

impl std::fmt::Display for GpuAllocationAdmissionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for GpuAllocationAdmissionError {}

impl From<GpuMemoryBudgetError> for GpuAllocationAdmissionError {
    fn from(value: GpuMemoryBudgetError) -> Self {
        Self::Budget(value)
    }
}

impl From<GpuError> for GpuAllocationAdmissionError {
    fn from(value: GpuError) -> Self {
        Self::Layout(value)
    }
}

/// Shared budget for one device lifetime. Clone it into all allocation owners
/// for that device; create a new instance after device recreation.
#[derive(Debug, Clone)]
pub struct GpuAllocationBudget {
    budget: GpuMemoryBudget,
}

impl GpuAllocationBudget {
    pub fn new(limit_bytes: u64) -> Self {
        Self {
            budget: GpuMemoryBudget::new(limit_bytes),
        }
    }

    pub fn limit_bytes(&self) -> u64 {
        self.budget.limit_bytes()
    }

    pub fn used_bytes(&self) -> Result<u64, GpuMemoryBudgetError> {
        self.budget.used_bytes()
    }

    pub fn available_bytes(&self) -> Result<u64, GpuMemoryBudgetError> {
        self.budget.available_bytes()
    }

    pub fn reserve_layout(
        &self,
        layout: GpuBufferLayout,
        kind: GpuAllocationKind,
    ) -> Result<GpuAllocationReservation, GpuAllocationAdmissionError> {
        let requested = layout.byte_len()?;
        let reservation = self.budget.reserve(requested)?;
        Ok(GpuAllocationReservation {
            reservation,
            expected_layout: layout,
            kind,
        })
    }
}

/// Reservation acquired before calling backend allocate/upload.
#[derive(Debug)]
pub struct GpuAllocationReservation {
    reservation: GpuMemoryReservation,
    expected_layout: GpuBufferLayout,
    kind: GpuAllocationKind,
}

impl GpuAllocationReservation {
    pub fn kind(&self) -> GpuAllocationKind {
        self.kind
    }

    pub fn reserved_bytes(&self) -> u64 {
        self.reservation.bytes()
    }

    /// Reconcile estimate against physical bytes from the backend descriptor.
    /// Failed growth is atomic and keeps the original charge.
    pub fn reconcile_descriptor(
        &mut self,
        descriptor: &GpuBufferDescriptor,
    ) -> Result<(), GpuAllocationAdmissionError> {
        if descriptor.layout != self.expected_layout {
            return Err(GpuAllocationAdmissionError::DescriptorLayoutMismatch);
        }
        if descriptor.allocation_bytes == 0 {
            return Err(GpuAllocationAdmissionError::DescriptorHasNoPhysicalSize);
        }
        self.reservation.resize(descriptor.allocation_bytes)?;
        Ok(())
    }

    /// Move the charge into the backend resource's final-release owner.
    pub fn into_resource_charge(self) -> GpuResourceCharge {
        GpuResourceCharge {
            reservation: Some(self.reservation),
            kind: self.kind,
        }
    }
}

/// This charge stays with a native resource until confirmed release. Dropping
/// without confirmation intentionally retains the reservation in the budget state.
#[derive(Debug)]
pub struct GpuResourceCharge {
    reservation: Option<GpuMemoryReservation>,
    kind: GpuAllocationKind,
}

impl GpuResourceCharge {
    pub fn bytes(&self) -> u64 {
        self.reservation
            .as_ref()
            .map_or(0, GpuMemoryReservation::bytes)
    }

    pub fn kind(&self) -> GpuAllocationKind {
        self.kind
    }

    /// Drop the charge only after backend release has returned success.
    pub fn release(mut self) {
        if let Some(reservation) = self.reservation.take() {
            reservation.release();
        }
    }
}

impl Drop for GpuResourceCharge {
    fn drop(&mut self) {
        // A charge without confirmed native release is intentionally retained.
        // Forgetting the reservation keeps the accounting charge in the shared
        // budget state instead of advertising ambiguous native memory as free.
        if let Some(reservation) = self.reservation.take() {
            std::mem::forget(reservation);
        }
    }
}

pub fn shared_allocation_budget(limit_bytes: u64) -> Arc<GpuAllocationBudget> {
    Arc::new(GpuAllocationBudget::new(limit_bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::{AdapterId, GpuBufferId, GpuPixelFormat};
    use std::{sync::Arc, thread};

    fn layout() -> GpuBufferLayout {
        GpuBufferLayout::tight(4, 4, GpuPixelFormat::Rgba32Float).unwrap()
    }

    fn descriptor(layout: GpuBufferLayout, bytes: u64) -> GpuBufferDescriptor {
        GpuBufferDescriptor {
            id: GpuBufferId(1),
            adapter: AdapterId(1),
            layout,
            allocation_bytes: bytes,
        }
    }

    #[test]
    fn reserve_precedes_native_allocation_and_rejects_overcommit() {
        let budget = GpuAllocationBudget::new(256);
        let held = budget
            .reserve_layout(layout(), GpuAllocationKind::Upload)
            .unwrap();
        assert_eq!(budget.used_bytes().unwrap(), 256);
        assert!(matches!(
            budget.reserve_layout(layout(), GpuAllocationKind::Buffer),
            Err(GpuAllocationAdmissionError::Budget(
                GpuMemoryBudgetError::CapacityExceeded { .. }
            ))
        ));
        drop(held);
        assert_eq!(budget.used_bytes().unwrap(), 0);
    }

    #[test]
    fn physical_descriptor_reconciles_exact_charge_until_confirmed_release() {
        let budget = GpuAllocationBudget::new(2048);
        let mut reservation = budget
            .reserve_layout(layout(), GpuAllocationKind::Buffer)
            .unwrap();
        reservation
            .reconcile_descriptor(&descriptor(layout(), 1536))
            .unwrap();
        assert_eq!(budget.used_bytes().unwrap(), 1536);

        let owner = reservation.into_resource_charge();
        assert_eq!(owner.bytes(), 1536);
        owner.release();
        assert_eq!(budget.used_bytes().unwrap(), 0);
    }

    #[test]
    fn dropping_charge_without_confirmed_release_keeps_budget_reserved() {
        let budget = GpuAllocationBudget::new(1024);
        let reservation = budget
            .reserve_layout(layout(), GpuAllocationKind::Buffer)
            .unwrap();
        let charge = reservation.into_resource_charge();
        drop(charge);
        assert_eq!(budget.used_bytes().unwrap(), 256);
        assert_eq!(budget.available_bytes().unwrap(), 768);
    }

    #[test]
    fn descriptor_errors_and_failed_growth_do_not_mutate_charge() {
        let budget = GpuAllocationBudget::new(512);
        let mut reservation = budget
            .reserve_layout(layout(), GpuAllocationKind::Buffer)
            .unwrap();
        assert_eq!(
            reservation.reconcile_descriptor(&descriptor(layout(), 0)),
            Err(GpuAllocationAdmissionError::DescriptorHasNoPhysicalSize)
        );
        assert!(matches!(
            reservation.reconcile_descriptor(&descriptor(layout(), 2049)),
            Err(GpuAllocationAdmissionError::Budget(
                GpuMemoryBudgetError::CapacityExceeded { .. }
            ))
        ));
        assert_eq!(reservation.reserved_bytes(), 256);
        assert_eq!(budget.used_bytes().unwrap(), 256);

        let other = GpuBufferLayout::tight(2, 4, GpuPixelFormat::Rgba32Float).unwrap();
        assert_eq!(
            reservation.reconcile_descriptor(&descriptor(other, 512)),
            Err(GpuAllocationAdmissionError::DescriptorLayoutMismatch)
        );
    }

    #[test]
    fn device_generations_have_independent_budget_instances() {
        let old = shared_allocation_budget(1024);
        let new = shared_allocation_budget(1024);
        let held = old
            .reserve_layout(layout(), GpuAllocationKind::Buffer)
            .unwrap();

        assert_eq!(old.used_bytes().unwrap(), 256);
        assert_eq!(new.used_bytes().unwrap(), 0);
        drop(held);
    }

    #[test]
    fn concurrent_admission_never_exceeds_device_limit() {
        let budget = shared_allocation_budget(1024);
        let workers: Vec<_> = (0..8)
            .map(|_| {
                let budget = Arc::clone(&budget);
                thread::spawn(move || {
                    budget
                        .reserve_layout(layout(), GpuAllocationKind::Buffer)
                        .ok()
                })
            })
            .collect();
        let held: Vec<_> = workers
            .into_iter()
            .filter_map(|worker| worker.join().unwrap())
            .collect();

        assert_eq!(held.len(), 4);
        assert_eq!(budget.used_bytes().unwrap(), 1024);
    }
}
