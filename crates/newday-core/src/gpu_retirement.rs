//! Device-owned retirement for GPU-resident allocations.
//!
//! The queue owns resources after they are sealed against new consumers. The
//! application/device owner drives `poll_retirements`; the queue never spawns
//! a hidden thread. Dropping the owner performs a final synchronous drain so a
//! native allocation is not silently abandoned while the backend is healthy.

use crate::{
    gpu::{GpuBackend, GpuBufferLayout, GpuError},
    gpu_allocation_budget::{GpuAllocationBudget, GpuAllocationKind, GpuResourceCharge},
    gpu_residency::{GpuResidentAllocation, ReleaseAttemptError, ResidencyError, RetirementOwner},
};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, RwLock, RwLockReadGuard,
    },
};

static NEXT_DEVICE_GENERATION: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GpuDeviceGeneration(pub u64);

/// Shared admission gate for operations bound to one native device lifetime.
pub(crate) struct GpuDeviceActivity {
    active: RwLock<bool>,
}

/// A read-side admission lease. Device invalidation waits until all such leases drop.
pub(crate) struct GpuDeviceWorkGuard<'a> {
    _guard: RwLockReadGuard<'a, bool>,
}

impl Default for GpuDeviceActivity {
    fn default() -> Self {
        Self::new()
    }
}

impl GpuDeviceActivity {
    pub(crate) fn new() -> Self {
        Self {
            active: RwLock::new(true),
        }
    }

    pub(crate) fn acquire(&self) -> Option<GpuDeviceWorkGuard<'_>> {
        let guard = self.active.read().ok()?;
        if !*guard {
            return None;
        }
        Some(GpuDeviceWorkGuard { _guard: guard })
    }

    pub(crate) fn is_valid(&self) -> bool {
        self.active.read().map(|guard| *guard).unwrap_or(false)
    }

    pub(crate) fn invalidate(&self) {
        if let Ok(mut active) = self.active.write() {
            *active = false;
        }
    }
}

impl GpuDeviceGeneration {
    fn next() -> Self {
        let generation = NEXT_DEVICE_GENERATION.fetch_add(1, Ordering::Relaxed);
        assert_ne!(generation, 0, "GPU device generation space exhausted");
        Self(generation)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RetirementTicket(u64);

impl RetirementTicket {
    pub fn sequence(self) -> u64 {
        self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RetirementPoll {
    pub completed_allocations: usize,
    pub pending_allocations: usize,
    pub failed_allocations: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RetirementQueueError {
    QueuePoisoned,
    DeviceMismatch,
    Allocation(GpuError),
    Residency(ResidencyError),
    Completion(GpuError),
    UnknownTicket(RetirementTicket),
}

impl std::fmt::Display for RetirementQueueError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::QueuePoisoned => formatter.write_str("GPU retirement queue lock is poisoned"),
            Self::DeviceMismatch => {
                formatter.write_str("GPU allocation belongs to a different device owner")
            }
            Self::Allocation(error) => {
                write!(formatter, "GPU allocation retirement failed: {error}")
            }
            Self::Residency(error) => {
                write!(formatter, "GPU residency transition failed: {error}")
            }
            Self::Completion(error) => {
                write!(formatter, "GPU completion polling failed: {error}")
            }
            Self::UnknownTicket(ticket) => {
                write!(
                    formatter,
                    "unknown GPU retirement ticket {}",
                    ticket.sequence()
                )
            }
        }
    }
}

impl std::error::Error for RetirementQueueError {}

struct PendingRetirement {
    ticket: RetirementTicket,
    owner: RetirementOwner,
    release_failure: Option<GpuError>,
}

#[derive(Default)]
struct QueueState {
    next_ticket: u64,
    pending: VecDeque<PendingRetirement>,
    completed: BTreeMap<u64, ()>,
    failed: BTreeMap<u64, GpuError>,
}

/// Queue state is intentionally private to the device owner. Each allocation
/// remains strongly owned until all normal and quarantined queue submissions
/// are completed and the native release succeeds.
struct GpuRetirementQueue {
    state: Mutex<QueueState>,
}

impl GpuRetirementQueue {
    fn new() -> Self {
        Self {
            state: Mutex::new(QueueState {
                next_ticket: 1,
                ..QueueState::default()
            }),
        }
    }

    fn enqueue(
        &self,
        allocation: GpuResidentAllocation,
    ) -> Result<RetirementTicket, (GpuResidentAllocation, RetirementQueueError)> {
        let mut state = match self.state.lock() {
            Ok(state) => state,
            Err(_) => {
                return Err((allocation, RetirementQueueError::QueuePoisoned));
            }
        };
        let Some(next_ticket) = state.next_ticket.checked_add(1) else {
            return Err((
                allocation,
                RetirementQueueError::Allocation(GpuError::SizeOverflow),
            ));
        };

        // This is the last fallible step before ownership is committed to the
        // queue. On failure it returns the still-active allocation to the caller.
        let owner = match allocation.enqueue_retirement() {
            Ok(owner) => owner,
            Err((allocation, error)) => {
                return Err((allocation, RetirementQueueError::Allocation(error)));
            }
        };

        let ticket = RetirementTicket(state.next_ticket);
        state.next_ticket = next_ticket;
        state.pending.push_back(PendingRetirement {
            ticket,
            owner,
            release_failure: None,
        });
        Ok(ticket)
    }

    fn poll(&self, backend: &dyn GpuBackend) -> Result<RetirementPoll, RetirementQueueError> {
        // A lost device cannot produce further completion receipts. In that terminal
        // state, sealed allocations may drop their submission bookkeeping and release
        // backend handles; normal devices still use explicit completion polling.
        let device_lost = backend.device_lost_error().is_some();
        if !device_lost {
            backend
                .poll_device()
                .map_err(RetirementQueueError::Completion)?;
        }

        let mut state = self
            .state
            .lock()
            .map_err(|_| RetirementQueueError::QueuePoisoned)?;
        let mut result = RetirementPoll::default();
        let initial_len = state.pending.len();

        for _ in 0..initial_len {
            let Some(mut pending) = state.pending.pop_front() else {
                break;
            };

            if pending.release_failure.is_some() {
                result.failed_allocations += 1;
                state.pending.push_back(pending);
                continue;
            }

            let submissions = if device_lost {
                if let Err(error) = pending.owner.abandon_submissions_after_device_loss() {
                    state.pending.push_front(pending);
                    return Err(RetirementQueueError::Residency(error));
                }
                Vec::new()
            } else {
                match pending.owner.pending_submissions() {
                    Ok(submissions) => submissions,
                    Err(error) => {
                        state.pending.push_front(pending);
                        return Err(RetirementQueueError::Residency(error));
                    }
                }
            };

            let mut has_incomplete_submission = false;
            for submission in submissions {
                match backend.is_submission_complete(submission) {
                    Ok(true) => {
                        if let Err(error) = pending.owner.acknowledge_completed(submission) {
                            state.pending.push_front(pending);
                            return Err(RetirementQueueError::Residency(error));
                        }
                    }
                    Ok(false) => {
                        // Continue checking other sequences: queue submissions
                        // may complete out of order on backend-neutral providers.
                        has_incomplete_submission = true;
                    }
                    Err(error) => {
                        state.pending.push_front(pending);
                        return Err(RetirementQueueError::Completion(error));
                    }
                }
            }

            if has_incomplete_submission {
                result.pending_allocations += 1;
                state.pending.push_back(pending);
                continue;
            }

            match pending.owner.finish() {
                Ok(()) => {
                    state.completed.insert(pending.ticket.sequence(), ());
                    result.completed_allocations += 1;
                }
                Err(ReleaseAttemptError::BeforeRelease(error)) => {
                    // A previously failed native release remains terminal; other
                    // pre-release failures preserve ownership for another poll.
                    if pending.owner.release_failed().unwrap_or(false) {
                        let error = GpuError::Backend(format!(
                            "GPU allocation reached terminal retirement state: {error}"
                        ));
                        pending.release_failure = Some(error.clone());
                        state.failed.insert(pending.ticket.sequence(), error);
                        result.failed_allocations += 1;
                        state.pending.push_back(pending);
                    } else {
                        state.pending.push_front(pending);
                        return Err(RetirementQueueError::Allocation(error));
                    }
                }
                Err(ReleaseAttemptError::Terminal(failure)) => {
                    // Native release either failed ambiguously or succeeded
                    // before final bookkeeping failed; do not retry that ID.
                    let error = GpuError::Backend(format!(
                        "GPU allocation reached terminal retirement state: {}",
                        failure.message()
                    ));
                    pending.release_failure = Some(error.clone());
                    state.failed.insert(pending.ticket.sequence(), error);
                    result.failed_allocations += 1;
                    state.pending.push_back(pending);
                }
            }
        }

        Ok(result)
    }

    fn is_complete(&self, ticket: RetirementTicket) -> Result<bool, RetirementQueueError> {
        let state = self
            .state
            .lock()
            .map_err(|_| RetirementQueueError::QueuePoisoned)?;
        Ok(state.completed.contains_key(&ticket.sequence()))
    }

    fn failure(&self, ticket: RetirementTicket) -> Result<Option<GpuError>, RetirementQueueError> {
        let state = self
            .state
            .lock()
            .map_err(|_| RetirementQueueError::QueuePoisoned)?;
        Ok(state.failed.get(&ticket.sequence()).cloned())
    }

    fn pending_count(&self) -> Result<usize, RetirementQueueError> {
        Ok(self
            .state
            .lock()
            .map_err(|_| RetirementQueueError::QueuePoisoned)?
            .pending
            .len())
    }

    /// Consume the terminal result for a ticket.
    ///
    /// Returns `None` while the allocation is still queued. A completed or
    /// failed result is removed from the device owner's status ledger.
    fn take_result(
        &self,
        ticket: RetirementTicket,
    ) -> Result<Option<Result<(), GpuError>>, RetirementQueueError> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| RetirementQueueError::QueuePoisoned)?;
        if state.completed.remove(&ticket.sequence()).is_some() {
            return Ok(Some(Ok(())));
        }
        if let Some(error) = state.failed.remove(&ticket.sequence()) {
            return Ok(Some(Err(error)));
        }
        if state.pending.iter().any(|pending| pending.ticket == ticket) {
            return Ok(None);
        }
        Err(RetirementQueueError::UnknownTicket(ticket))
    }
}

impl Drop for GpuRetirementQueue {
    fn drop(&mut self) {
        let state = match self.state.get_mut() {
            Ok(state) => state,
            Err(poisoned) => poisoned.into_inner(),
        };

        // Final-owner fallback: if the device owner itself is dropped before all
        // poll ticks complete, wait synchronously as a last resort. A failed
        // native release is terminal and is never attempted again.
        for pending in state.pending.drain(..) {
            if pending.release_failure.is_none() {
                let _ = pending.owner.synchronize_and_finish();
            }
        }
    }
}

/// Owns a GPU backend and its retirement queue.
///
/// Create one owner for each backend/device instance, use that same owner for
/// resources allocated by that backend, and call `poll_retirements` from the
/// application/device event loop. There is deliberately no background worker.
/// Owns the currently active GPU device generation and retains prior generations
/// until their retirement queues have been drained.
///
/// Device recreation installs a completely new owner. GPU allocations, cache entries,
/// budgets and submission receipts are never transferred between generations.
pub struct GpuDeviceManager {
    state: Mutex<GpuDeviceManagerState>,
}

struct GpuDeviceManagerState {
    active: Arc<GpuDeviceOwner>,
    retired: Vec<Arc<GpuDeviceOwner>>,
}

impl GpuDeviceManager {
    pub fn new(backend: Arc<dyn GpuBackend>) -> Self {
        Self::with_allocation_budget(backend, u64::MAX)
    }

    pub fn with_allocation_budget(backend: Arc<dyn GpuBackend>, limit_bytes: u64) -> Self {
        Self {
            state: Mutex::new(GpuDeviceManagerState {
                active: Arc::new(GpuDeviceOwner::with_allocation_budget(backend, limit_bytes)),
                retired: Vec::new(),
            }),
        }
    }

    /// Return a strong handle to the current generation. Existing handles remain valid
    /// snapshots of that generation and are not rewritten when a later generation installs.
    pub fn active_owner(&self) -> Result<Arc<GpuDeviceOwner>, GpuDeviceManagerError> {
        let state = self
            .state
            .lock()
            .map_err(|_| GpuDeviceManagerError::LockPoisoned)?;
        Ok(Arc::clone(&state.active))
    }

    /// Install a new backend generation after the caller has successfully requested
    /// a replacement native device. The previous owner is invalidated and retained
    /// so allocations already owned by it can still be safely retired.
    pub fn install_backend(
        &self,
        backend: Arc<dyn GpuBackend>,
    ) -> Result<GpuDeviceGeneration, GpuDeviceManagerError> {
        self.install_backend_with_budget(backend, u64::MAX)
    }

    pub fn install_backend_with_budget(
        &self,
        backend: Arc<dyn GpuBackend>,
        limit_bytes: u64,
    ) -> Result<GpuDeviceGeneration, GpuDeviceManagerError> {
        let replacement = Arc::new(GpuDeviceOwner::with_allocation_budget(backend, limit_bytes));
        let generation = replacement.generation();
        let mut state = self
            .state
            .lock()
            .map_err(|_| GpuDeviceManagerError::LockPoisoned)?;
        state.active.invalidate();
        let previous = std::mem::replace(&mut state.active, replacement);
        state.retired.push(previous);
        Ok(generation)
    }

    /// Poll all retained generations once and discard only owners whose retirement
    /// queue is empty. Failed or still-pending generations remain strongly owned.
    pub fn poll_retired(&self) -> Result<GpuDeviceManagerPoll, GpuDeviceManagerError> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| GpuDeviceManagerError::LockPoisoned)?;
        let mut result = GpuDeviceManagerPoll::default();
        let mut retained = Vec::with_capacity(state.retired.len());
        for owner in state.retired.drain(..) {
            match owner.poll_retirements() {
                Ok(poll) => {
                    result.completed_allocations += poll.completed_allocations;
                    result.pending_allocations += poll.pending_allocations;
                    result.failed_allocations += poll.failed_allocations;
                }
                Err(_error) => {
                    result.error_count += 1;
                }
            }
            match owner.pending_retirements() {
                Ok(0) => result.drained_generations += 1,
                Ok(_) | Err(_) => retained.push(owner),
            }
        }
        state.retired = retained;
        Ok(result)
    }

    pub fn retired_generation_count(&self) -> Result<usize, GpuDeviceManagerError> {
        self.state
            .lock()
            .map(|state| state.retired.len())
            .map_err(|_| GpuDeviceManagerError::LockPoisoned)
    }

    /// Convenience health check that also observes asynchronous backend loss.
    pub fn active_device_lost(&self) -> Result<Option<GpuError>, GpuDeviceManagerError> {
        let owner = self.active_owner()?;
        Ok(owner.refresh_device_state())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GpuDeviceManagerError {
    LockPoisoned,
}

impl std::fmt::Display for GpuDeviceManagerError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{self:?}")
    }
}

impl std::error::Error for GpuDeviceManagerError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct GpuDeviceManagerPoll {
    pub drained_generations: usize,
    pub completed_allocations: usize,
    pub pending_allocations: usize,
    pub failed_allocations: usize,
    pub error_count: usize,
}

pub struct GpuDeviceOwner {
    // Drop the queue before the owner-level backend handle. Each queued allocation
    // also retains its own backend Arc, including during the synchronous fallback.
    generation: GpuDeviceGeneration,
    active: Arc<GpuDeviceActivity>,
    retirement_queue: GpuRetirementQueue,
    backend: Arc<dyn GpuBackend>,
    allocation_budget: Arc<GpuAllocationBudget>,
}

impl GpuDeviceOwner {
    pub fn new(backend: Arc<dyn GpuBackend>) -> Self {
        Self::with_allocation_budget(backend, u64::MAX)
    }

    /// Create a device owner with an explicit hard budget for physical GPU allocations.
    /// The budget is scoped to this native device generation.
    pub fn with_allocation_budget(backend: Arc<dyn GpuBackend>, limit_bytes: u64) -> Self {
        Self {
            generation: GpuDeviceGeneration::next(),
            active: Arc::new(GpuDeviceActivity::new()),
            retirement_queue: GpuRetirementQueue::new(),
            backend,
            allocation_budget: Arc::new(GpuAllocationBudget::new(limit_bytes)),
        }
    }

    pub fn allocation_budget(&self) -> Arc<GpuAllocationBudget> {
        Arc::clone(&self.allocation_budget)
    }

    pub(crate) fn reserve_allocation(
        &self,
        layout: GpuBufferLayout,
        kind: GpuAllocationKind,
    ) -> Result<
        crate::gpu_allocation_budget::GpuAllocationReservation,
        crate::gpu_allocation_budget::GpuAllocationAdmissionError,
    > {
        self.allocation_budget.reserve_layout(layout, kind)
    }

    /// Mark this owner obsolete after native device loss or explicit recreation.
    /// Existing allocations remain retire-able, but cannot submit additional work.
    pub fn invalidate(&self) {
        self.active.invalidate();
    }

    /// Return the backend's terminal device-loss reason without changing owner state.
    pub fn device_lost_error(&self) -> Option<GpuError> {
        self.backend.device_lost_error()
    }

    /// Refresh the owner against the backend's asynchronous device-loss state.
    ///
    /// A reported loss permanently invalidates this generation. Existing allocations
    /// remain owned and can still enter retirement, but no new work guard is admitted.
    pub fn refresh_device_state(&self) -> Option<GpuError> {
        let error = self.backend.device_lost_error()?;
        self.active.invalidate();
        Some(error)
    }

    /// Whether this owner can accept new GPU work.
    ///
    /// Backend-reported device loss is observed here and makes the generation terminal.
    pub fn is_valid(&self) -> bool {
        self.refresh_device_state().is_none() && self.active.is_valid()
    }

    pub(crate) fn acquire_work_guard(&self) -> Option<GpuDeviceWorkGuard<'_>> {
        if self.refresh_device_state().is_some() {
            return None;
        }
        self.active.acquire()
    }

    /// Backend handle bound to this exact device lifetime.
    pub(crate) fn backend(&self) -> Arc<dyn GpuBackend> {
        Arc::clone(&self.backend)
    }

    /// Create a resident allocation stamped with this owner's generation.
    pub(crate) fn create_allocation(
        &self,
        descriptor: crate::gpu::GpuBufferDescriptor,
        charge: GpuResourceCharge,
    ) -> GpuResidentAllocation {
        GpuResidentAllocation::new_with_charge(
            Arc::clone(&self.backend),
            descriptor,
            self.generation,
            Arc::clone(&self.active),
            Arc::clone(&self.allocation_budget),
            Some(charge),
        )
    }

    /// Transfer a uniquely owned allocation into this device's retirement queue.
    ///
    /// On error the original allocation handle is returned unchanged.
    pub fn retire(
        &self,
        allocation: GpuResidentAllocation,
    ) -> Result<RetirementTicket, (GpuResidentAllocation, RetirementQueueError)> {
        if !allocation.is_managed_by(&self.backend)
            || allocation.device_generation() != self.generation
            || !Arc::ptr_eq(&self.active, allocation.device_activity())
        {
            return Err((allocation, RetirementQueueError::DeviceMismatch));
        }
        self.retirement_queue.enqueue(allocation)
    }

    /// Advance queued retirements without blocking for normal GPU work.
    ///
    /// If the backend reports terminal device loss, this also invalidates the owner
    /// generation and drains sealed allocations without waiting for impossible receipts.
    pub fn poll_retirements(&self) -> Result<RetirementPoll, RetirementQueueError> {
        self.refresh_device_state();
        self.retirement_queue.poll(self.backend.as_ref())
    }

    pub fn is_retired(&self, ticket: RetirementTicket) -> Result<bool, RetirementQueueError> {
        self.retirement_queue.is_complete(ticket)
    }

    pub fn retirement_failure(
        &self,
        ticket: RetirementTicket,
    ) -> Result<Option<GpuError>, RetirementQueueError> {
        self.retirement_queue.failure(ticket)
    }

    pub fn pending_retirements(&self) -> Result<usize, RetirementQueueError> {
        self.retirement_queue.pending_count()
    }

    /// Consume a terminal result, removing it from the device owner's ticket ledger.
    /// Returns `None` while the retirement is still pending.
    pub fn take_retirement_result(
        &self,
        ticket: RetirementTicket,
    ) -> Result<Option<Result<(), GpuError>>, RetirementQueueError> {
        self.retirement_queue.take_result(ticket)
    }

    /// Unique lifetime identity for this owner. Recreated devices get a new token.
    pub fn generation(&self) -> GpuDeviceGeneration {
        self.generation
    }

    pub fn adapter_id(&self) -> crate::gpu::AdapterId {
        self.backend.adapter_id()
    }
}

impl Drop for GpuDeviceOwner {
    fn drop(&mut self) {
        // Any handle that outlives its owner must stop submitting new work.
        // The shared activity gate waits for already-admitted host-side operations.
        self.active.invalidate();
    }
}

#[cfg(test)]
mod manager_tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Backend {
        adapter: crate::gpu::AdapterId,
        released: AtomicUsize,
    }

    impl Backend {
        fn new(adapter: u64) -> Arc<Self> {
            Arc::new(Self {
                adapter: crate::gpu::AdapterId(adapter),
                released: AtomicUsize::new(0),
            })
        }
    }

    impl GpuBackend for Backend {
        fn adapter_id(&self) -> crate::gpu::AdapterId { self.adapter }
        fn capabilities(&self) -> crate::gpu::GpuCapabilities {
            crate::gpu::GpuCapabilities {
                max_buffer_size: 1 << 20,
                max_storage_buffer_binding_size: 1 << 20,
                max_workgroups_per_dimension: 65_535,
                supports_f32_storage: true,
            }
        }
        fn allocate(&self, layout: GpuBufferLayout) -> Result<crate::gpu::GpuBufferDescriptor, GpuError> {
            Ok(crate::gpu::GpuBufferDescriptor {
                id: crate::gpu::GpuBufferId(1),
                adapter: self.adapter,
                layout,
                allocation_bytes: layout.byte_len()?,
            })
        }
        fn release(&self, _: crate::gpu::GpuBufferId) -> Result<(), GpuError> {
            self.released.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
        fn upload(&self, layout: GpuBufferLayout, _: &[u8]) -> Result<crate::gpu::GpuBufferDescriptor, GpuError> {
            self.allocate(layout)
        }
        fn readback(&self, _: crate::gpu::GpuBufferId) -> Result<crate::gpu::GpuReadback, GpuError> {
            Err(GpuError::Backend("unused readback".into()))
        }
        fn dispatch(&self, _: crate::gpu::GpuBufferId, _: GpuKernelParameters) -> Result<GpuSubmission, GpuError> {
            Err(GpuError::Backend("unused dispatch".into()))
        }
        fn dispatch_into(&self, _: crate::gpu::GpuBufferId, _: crate::gpu::GpuBufferId, _: GpuKernelParameters) -> Result<GpuSubmission, GpuError> {
            Err(GpuError::Backend("unused dispatch".into()))
        }
        fn synchronize(&self, _: GpuSubmission) -> Result<(), GpuError> { Ok(()) }
    }

    fn resident(owner: &GpuDeviceOwner) -> GpuResidentAllocation {
        let layout = GpuBufferLayout::tight(1, 1, crate::gpu::GpuPixelFormat::Rgba32Float).unwrap();
        let mut reservation = owner.reserve_allocation(layout, GpuAllocationKind::Buffer).unwrap();
        let descriptor = owner.backend().allocate(layout).unwrap();
        reservation.reconcile_descriptor(&descriptor).unwrap();
        owner.create_allocation(descriptor, reservation.into_resource_charge())
    }

    #[test]
    fn replacement_owner_has_new_generation_and_old_allocations_retire_with_old_backend() {
        let old_backend = Backend::new(1);
        let old_trait: Arc<dyn GpuBackend> = old_backend.clone();
        let manager = GpuDeviceManager::new(old_trait);
        let old_owner = manager.active_owner().unwrap();
        let old_generation = old_owner.generation();
        let allocation = resident(&old_owner);
        let ticket = old_owner.retire(allocation).unwrap();

        let new_backend = Backend::new(2);
        let new_trait: Arc<dyn GpuBackend> = new_backend.clone();
        let new_generation = manager.install_backend(new_trait).unwrap();
        let new_owner = manager.active_owner().unwrap();

        assert_ne!(old_generation, new_generation);
        assert_eq!(new_owner.generation(), new_generation);
        assert_eq!(new_owner.adapter_id(), new_backend.adapter);
        assert!(!old_owner.is_retired(ticket).unwrap());
        assert_eq!(manager.retired_generation_count().unwrap(), 1);

        let poll = manager.poll_retired().unwrap();
        assert_eq!(poll.completed_allocations, 1);
        assert_eq!(poll.drained_generations, 1);
        assert_eq!(manager.retired_generation_count().unwrap(), 0);
        assert_eq!(old_backend.released.load(Ordering::SeqCst), 1);
        assert_eq!(new_backend.released.load(Ordering::SeqCst), 0);
        assert!(!old_owner.is_valid());
        assert!(new_owner.is_valid());
    }

    #[test]
    fn manager_retains_retired_generation_until_pending_submission_completes() {
        let backend = Backend::new(3);
        let backend_trait: Arc<dyn GpuBackend> = backend.clone();
        let manager = GpuDeviceManager::new(backend_trait);
        let old_owner = manager.active_owner().unwrap();
        let allocation = resident(&old_owner);
        allocation.record_submission(GpuSubmission { sequence: 91 }).unwrap();
        let ticket = old_owner.retire(allocation).unwrap();

        let replacement = Backend::new(4);
        let replacement_trait: Arc<dyn GpuBackend> = replacement;
        manager.install_backend(replacement_trait).unwrap();

        let poll = manager.poll_retired().unwrap();
        assert_eq!(poll.pending_allocations, 1);
        assert_eq!(poll.drained_generations, 0);
        assert_eq!(manager.retired_generation_count().unwrap(), 1);
        assert_eq!(backend.released.load(Ordering::SeqCst), 0);
        assert!(!old_owner.is_retired(ticket).unwrap());

        backend.completed.insert(91);
        let poll = manager.poll_retired().unwrap();
        assert_eq!(poll.completed_allocations, 1);
        assert_eq!(poll.drained_generations, 1);
        assert_eq!(manager.retired_generation_count().unwrap(), 0);
        assert_eq!(backend.released.load(Ordering::SeqCst), 1);
        assert!(old_owner.is_retired(ticket).unwrap());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::{
        AdapterId, GpuBufferDescriptor, GpuBufferId, GpuBufferLayout, GpuCapabilities,
        GpuKernelParameters, GpuPixelFormat, GpuReadback, GpuSubmission,
    };
    use crate::gpu_residency::GpuResidentAllocation;
    use std::{
        collections::BTreeSet,
        sync::{
            atomic::{AtomicBool, AtomicUsize, Ordering},
            Mutex,
        },
    };

    struct MockBackend {
        completed: Mutex<BTreeSet<u64>>,
        fail_poll_sequence: Mutex<Option<u64>>,
        fail_next_release: AtomicBool,
        release_attempts: AtomicUsize,
        release_successes: AtomicUsize,
        synchronize_count: AtomicUsize,
        device_poll_count: AtomicUsize,
        device_lost: AtomicBool,
    }

    impl MockBackend {
        fn new() -> Self {
            Self {
                completed: Mutex::new(BTreeSet::new()),
                fail_poll_sequence: Mutex::new(None),
                fail_next_release: AtomicBool::new(false),
                release_attempts: AtomicUsize::new(0),
                release_successes: AtomicUsize::new(0),
                synchronize_count: AtomicUsize::new(0),
                device_poll_count: AtomicUsize::new(0),
                device_lost: AtomicBool::new(false),
            }
        }

        fn complete(&self, sequence: u64) {
            self.completed.lock().unwrap().insert(sequence);
        }

        fn fail_poll_once(&self, sequence: u64) {
            *self.fail_poll_sequence.lock().unwrap() = Some(sequence);
        }
    }

    impl GpuBackend for MockBackend {
        fn adapter_id(&self) -> AdapterId {
            AdapterId(1)
        }

        fn device_lost_error(&self) -> Option<GpuError> {
            self.device_lost
                .load(Ordering::SeqCst)
                .then(|| GpuError::DeviceLost("injected device loss".into()))
        }

        fn capabilities(&self) -> GpuCapabilities {
            GpuCapabilities {
                max_buffer_size: 1 << 20,
                max_storage_buffer_binding_size: 1 << 20,
                max_workgroups_per_dimension: 1,
                supports_f32_storage: true,
            }
        }

        fn allocate(&self, layout: GpuBufferLayout) -> Result<GpuBufferDescriptor, GpuError> {
            Ok(GpuBufferDescriptor {
                id: GpuBufferId(1),
                adapter: self.adapter_id(),
                allocation_bytes: layout.byte_len()?,
                layout,
            })
        }

        fn release(&self, _: GpuBufferId) -> Result<(), GpuError> {
            self.release_attempts.fetch_add(1, Ordering::SeqCst);
            if self.fail_next_release.swap(false, Ordering::SeqCst) {
                return Err(GpuError::Backend("injected native release failure".into()));
            }
            self.release_successes.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }

        fn upload(
            &self,
            layout: GpuBufferLayout,
            _: &[u8],
        ) -> Result<GpuBufferDescriptor, GpuError> {
            self.allocate(layout)
        }

        fn readback(&self, _: GpuBufferId) -> Result<GpuReadback, GpuError> {
            Err(GpuError::Backend("unused readback".into()))
        }

        fn dispatch(
            &self,
            _: GpuBufferId,
            _: GpuKernelParameters,
        ) -> Result<GpuSubmission, GpuError> {
            Err(GpuError::Backend("unused dispatch".into()))
        }

        fn dispatch_into(
            &self,
            _: GpuBufferId,
            _: GpuBufferId,
            _: GpuKernelParameters,
        ) -> Result<GpuSubmission, GpuError> {
            Err(GpuError::Backend("unused dispatch".into()))
        }

        fn synchronize(&self, submission: GpuSubmission) -> Result<(), GpuError> {
            self.synchronize_count.fetch_add(1, Ordering::SeqCst);
            self.complete(submission.sequence);
            Ok(())
        }

        fn poll_device(&self) -> Result<(), GpuError> {
            self.device_poll_count.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }

        fn is_submission_complete(&self, submission: GpuSubmission) -> Result<bool, GpuError> {
            let mut failure = self.fail_poll_sequence.lock().unwrap();
            if *failure == Some(submission.sequence) {
                *failure = None;
                return Err(GpuError::Backend("injected completion poll failure".into()));
            }
            Ok(self
                .completed
                .lock()
                .unwrap()
                .contains(&submission.sequence))
        }
    }

    fn allocation(owner: &GpuDeviceOwner, backend: &Arc<MockBackend>) -> GpuResidentAllocation {
        let layout = GpuBufferLayout::tight(1, 1, GpuPixelFormat::Rgba32Float).unwrap();
        let mut reservation = owner
            .reserve_allocation(
                layout,
                crate::gpu_allocation_budget::GpuAllocationKind::Buffer,
            )
            .unwrap();
        let descriptor = backend.allocate(layout).unwrap();
        reservation.reconcile_descriptor(&descriptor).unwrap();
        owner.create_allocation(descriptor, reservation.into_resource_charge())
    }

    fn device_owner(backend: &Arc<MockBackend>) -> GpuDeviceOwner {
        let trait_backend: Arc<dyn GpuBackend> = backend.clone();
        GpuDeviceOwner::new(trait_backend)
    }

    #[test]
    fn device_loss_invalidates_owner_and_releases_sealed_allocations() {
        let backend = Arc::new(MockBackend::new());
        let owner = device_owner(&backend);
        let allocation = allocation(&owner, &backend);
        allocation
            .record_submission(crate::gpu::GpuSubmission { sequence: 77 })
            .unwrap();
        let ticket = owner.retire(allocation).unwrap();

        backend.device_lost.store(true, Ordering::SeqCst);

        let poll = owner.poll_retirements().unwrap();
        assert_eq!(poll.completed_allocations, 1);
        assert_eq!(poll.pending_allocations, 0);
        assert!(!owner.is_valid());
        assert!(owner.is_retired(ticket).unwrap());
        assert_eq!(backend.release_successes.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn backend_device_loss_invalidates_owner_and_rejects_new_work() {
        let backend = Arc::new(MockBackend::new());
        let owner = device_owner(&backend);
        assert!(owner.is_valid());
        assert!(owner.acquire_work_guard().is_some());

        backend.device_lost.store(true, Ordering::SeqCst);

        assert_eq!(
            owner.refresh_device_state(),
            Some(GpuError::DeviceLost("injected device loss".into()))
        );
        assert!(!owner.is_valid());
        assert!(owner.acquire_work_guard().is_none());
    }

    #[test]
    fn dropping_the_device_owner_invalidates_surviving_allocation_handles() {
        let backend = Arc::new(MockBackend::new());
        let owner = device_owner(&backend);
        let allocation = allocation(&owner, &backend);

        drop(owner);

        assert!(allocation.acquire_device_work().is_none());
        drop(allocation);
        assert_eq!(backend.release_successes.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_new_owner_generation_rejects_resources_from_an_old_device_lifetime() {
        let backend = Arc::new(MockBackend::new());
        let old_owner = device_owner(&backend);
        let new_owner = device_owner(&backend);
        let allocation = allocation(&old_owner, &backend);
        let returned = match new_owner.retire(allocation) {
            Ok(_) => panic!("a new owner must reject allocations from an earlier generation"),
            Err((allocation, RetirementQueueError::DeviceMismatch)) => allocation,
            Err((_, error)) => panic!("unexpected retirement error: {error}"),
        };
        let ticket = old_owner.retire(returned).unwrap();
        assert_eq!(
            old_owner.poll_retirements().unwrap().completed_allocations,
            1
        );
        assert!(old_owner.is_retired(ticket).unwrap());
    }

    #[test]
    fn allocation_is_retained_until_every_normal_and_quarantined_use_completes() {
        let backend = Arc::new(MockBackend::new());
        let owner = device_owner(&backend);
        let allocation = allocation(&owner, &backend);
        let first = GpuSubmission { sequence: 10 };
        let second = GpuSubmission { sequence: 11 };
        allocation.record_submission(first).unwrap();
        allocation.quarantine_submission(second).unwrap();

        let ticket = owner.retire(allocation).unwrap();
        let poll = owner.poll_retirements().unwrap();
        assert_eq!(poll.pending_allocations, 1);
        assert_eq!(backend.release_successes.load(Ordering::SeqCst), 0);
        assert_eq!(backend.device_poll_count.load(Ordering::SeqCst), 1);

        // Complete the second receipt first. The allocation remains retained
        // until the earlier source use has also completed.
        backend.complete(second.sequence);
        let poll = owner.poll_retirements().unwrap();
        assert_eq!(poll.pending_allocations, 1);
        assert_eq!(backend.release_successes.load(Ordering::SeqCst), 0);

        backend.complete(first.sequence);
        let poll = owner.poll_retirements().unwrap();
        assert_eq!(poll.completed_allocations, 1);
        assert!(owner.is_retired(ticket).unwrap());
        assert!(matches!(
            owner.take_retirement_result(ticket).unwrap(),
            Some(Ok(()))
        ));
        assert!(matches!(
            owner.take_retirement_result(ticket),
            Err(RetirementQueueError::UnknownTicket(_))
        ));
        assert_eq!(backend.release_successes.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn completion_poll_error_preserves_ownership_for_retry() {
        let backend = Arc::new(MockBackend::new());
        let owner = device_owner(&backend);
        let allocation = allocation(&owner, &backend);
        let submission = GpuSubmission { sequence: 20 };
        allocation.record_submission(submission).unwrap();

        let ticket = owner.retire(allocation).unwrap();
        backend.fail_poll_once(submission.sequence);
        assert!(matches!(
            owner.poll_retirements(),
            Err(RetirementQueueError::Completion(_))
        ));
        assert_eq!(owner.pending_retirements().unwrap(), 1);
        assert_eq!(backend.release_successes.load(Ordering::SeqCst), 0);
        assert!(!owner.is_retired(ticket).unwrap());

        backend.complete(submission.sequence);
        assert_eq!(owner.poll_retirements().unwrap().completed_allocations, 1);
        assert!(owner.is_retired(ticket).unwrap());
        assert_eq!(backend.release_successes.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn failed_native_release_is_terminal_across_every_later_poll() {
        let backend = Arc::new(MockBackend::new());
        let owner = device_owner(&backend);
        let allocation = allocation(&owner, &backend);
        let ticket = owner.retire(allocation).unwrap();
        backend.fail_next_release.store(true, Ordering::SeqCst);

        let first = owner.poll_retirements().unwrap();
        assert_eq!(first.failed_allocations, 1);
        assert!(owner.retirement_failure(ticket).unwrap().is_some());
        assert_eq!(backend.release_attempts.load(Ordering::SeqCst), 1);

        let second = owner.poll_retirements().unwrap();
        assert_eq!(second.failed_allocations, 1);
        assert_eq!(backend.release_attempts.load(Ordering::SeqCst), 1);
        assert!(matches!(
            owner.take_retirement_result(ticket).unwrap(),
            Some(Err(_))
        ));
    }

    #[test]
    fn allocation_with_an_active_read_lease_is_returned_to_the_caller() {
        let backend = Arc::new(MockBackend::new());
        let owner = device_owner(&backend);
        let allocation = allocation(&owner, &backend);
        let lease = allocation.acquire_read_lease().unwrap();

        let allocation = match owner.retire(allocation) {
            Ok(_) => panic!("allocation with an active lease must not be queued"),
            Err((allocation, RetirementQueueError::Allocation(_))) => allocation,
            Err((_, error)) => panic!("unexpected retirement error: {error}"),
        };
        assert_eq!(owner.pending_retirements().unwrap(), 0);
        drop(lease);

        let ticket = owner.retire(allocation).unwrap();
        assert_eq!(owner.poll_retirements().unwrap().completed_allocations, 1);
        assert!(owner.is_retired(ticket).unwrap());
    }

    #[test]
    fn foreign_backend_allocations_are_not_accepted_by_this_device_owner() {
        let allocation_backend = Arc::new(MockBackend::new());
        let allocation_owner = device_owner(&allocation_backend);
        let foreign_device = device_owner(&Arc::new(MockBackend::new()));
        let allocation = allocation(&allocation_owner, &allocation_backend);

        let allocation = match foreign_device.retire(allocation) {
            Ok(_) => panic!("foreign backend allocation must be rejected"),
            Err((allocation, RetirementQueueError::DeviceMismatch)) => allocation,
            Err((_, error)) => panic!("unexpected retirement error: {error}"),
        };
        drop(allocation);
        assert_eq!(
            allocation_backend.release_successes.load(Ordering::SeqCst),
            1
        );
    }

    #[test]
    fn failed_native_release_is_terminal_and_is_never_retried() {
        let backend = Arc::new(MockBackend::new());
        let owner = device_owner(&backend);
        let allocation = allocation(&owner, &backend);
        let ticket = owner.retire(allocation).unwrap();
        backend.fail_next_release.store(true, Ordering::SeqCst);

        let poll = owner.poll_retirements().unwrap();
        assert_eq!(poll.failed_allocations, 1);
        assert!(owner.retirement_failure(ticket).unwrap().is_some());
        assert_eq!(backend.release_attempts.load(Ordering::SeqCst), 1);
        assert!(matches!(
            owner.take_retirement_result(ticket).unwrap(),
            Some(Err(_))
        ));

        let poll = owner.poll_retirements().unwrap();
        assert_eq!(poll.failed_allocations, 1);
        assert_eq!(backend.release_attempts.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn dropping_the_device_owner_performs_a_synchronous_final_fallback() {
        let backend = Arc::new(MockBackend::new());
        {
            let owner = device_owner(&backend);
            let allocation = allocation(&owner, &backend);
            allocation
                .record_submission(GpuSubmission { sequence: 31 })
                .unwrap();
            owner.retire(allocation).unwrap();
        }

        assert_eq!(backend.synchronize_count.load(Ordering::SeqCst), 1);
        assert_eq!(backend.release_successes.load(Ordering::SeqCst), 1);
        assert_eq!(backend.release_attempts.load(Ordering::SeqCst), 1);
    }
}
