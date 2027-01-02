//! Shared lifetime accounting for GPU-resident physical allocations.
//!
//! A residency handle and every lease keep the physical backend allocation alive.
//! Submission completion is explicit: a sequence is removed only after the backend
//! owner has successfully synchronized that submission.
use crate::gpu::{GpuBackend, GpuBufferDescriptor, GpuError, GpuSubmission};
use crate::gpu_allocation_budget::{
    GpuAllocationBudget, GpuAllocationKind, GpuAllocationReservation, GpuResourceCharge,
};
use crate::gpu_retirement::{GpuDeviceActivity, GpuDeviceGeneration, GpuDeviceWorkGuard};
use std::collections::BTreeMap;
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc, Mutex,
};

static NEXT_RESIDENCY_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ResidencyId(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResidencyError {
    Retired,
    InUse,
    PendingSubmissions,
    UnknownSubmission(GpuSubmission),
    DuplicateSubmissionRegistration(GpuSubmission),
    LockPoisoned,
}

impl std::fmt::Display for ResidencyError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Retired => formatter.write_str("GPU residency is retiring or retired"),
            Self::InUse => {
                formatter.write_str("GPU residency still has active readers or cache pins")
            }
            Self::PendingSubmissions => {
                formatter.write_str("GPU residency still has pending submissions")
            }
            Self::UnknownSubmission(submission) => {
                write!(formatter, "unknown GPU submission {}", submission.sequence)
            }
            Self::DuplicateSubmissionRegistration(submission) => {
                write!(
                    formatter,
                    "GPU submission {} was already registered",
                    submission.sequence
                )
            }
            Self::LockPoisoned => formatter.write_str("GPU residency state lock is poisoned"),
        }
    }
}

impl std::error::Error for ResidencyError {}

impl ResidencyError {
    pub fn message(self) -> String {
        self.to_string()
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct ResidencyState {
    read_leases: usize,
    cache_pins: usize,
    in_flight: BTreeMap<u64, usize>,
    /// A submitted command whose returned receipt could not be fully registered.
    /// Keep a strong reference to its resource allocations until completion is proven.
    quarantined_submissions: BTreeMap<u64, usize>,
    retiring: bool,
    retired: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AllocationLifecycle {
    Active,
    Releasing,
    ReleaseFailed,
    Released,
}

/// Outcome of an attempt to finish a queue-owned allocation.
#[derive(Debug)]
pub(crate) enum ReleaseAttemptError {
    /// The native release was not attempted and can safely be retried.
    BeforeRelease(GpuError),
    /// The native release was attempted; never retry the backend release.
    Terminal(ReleaseFailure),
}

#[derive(Debug)]
pub(crate) enum ReleaseFailure {
    Native(GpuError),
    Lifecycle(GpuError),
    Residency(GpuError),
}

impl ReleaseFailure {
    pub(crate) fn message(&self) -> String {
        match self {
            Self::Native(error) | Self::Lifecycle(error) | Self::Residency(error) => {
                error.to_string()
            }
        }
    }
}

struct ResidentAllocationInner {
    backend: Arc<dyn GpuBackend>,
    descriptor: GpuBufferDescriptor,
    device_generation: GpuDeviceGeneration,
    device_activity: Arc<GpuDeviceActivity>,
    residency: GpuResidency,
    lifecycle: Mutex<AllocationLifecycle>,
    charge: Mutex<Option<GpuResourceCharge>>,
    allocation_budget: Arc<GpuAllocationBudget>,
}

impl ResidentAllocationInner {
    fn synchronize_pending(&self) -> Result<(), GpuError> {
        let pending = self.residency.in_flight().map_err(residency_error_to_gpu)?;
        let quarantined = self
            .residency
            .quarantined_submissions()
            .map_err(residency_error_to_gpu)?;
        let all: BTreeMap<u64, ()> = pending
            .iter()
            .chain(quarantined.iter())
            .map(|submission| (submission.sequence, ()))
            .collect();
        for sequence in all.keys() {
            self.backend.synchronize(GpuSubmission {
                sequence: *sequence,
            })?;
        }
        // Only acknowledge the tracked use set after every wait succeeded.
        // Partial completion tracking would make retries synchronize an
        // incomplete view of the backend's outstanding work.
        for submission in &pending {
            self.residency
                .complete_submission_all(*submission)
                .map_err(residency_error_to_gpu)?;
        }
        for submission in quarantined {
            self.residency
                .complete_quarantined_submission(submission)
                .map_err(residency_error_to_gpu)?;
        }
        Ok(())
    }

    /// Best-effort release path used when the final Arc owner is dropped.
    fn release(&self) -> Result<(), GpuError> {
        {
            let mut lifecycle = self
                .lifecycle
                .lock()
                .map_err(|_| GpuError::Backend("GPU allocation lifecycle lock poisoned".into()))?;
            match *lifecycle {
                AllocationLifecycle::Released => return Ok(()),
                AllocationLifecycle::Releasing | AllocationLifecycle::ReleaseFailed => {
                    return Err(GpuError::Backend(
                        "GPU allocation retirement is already in progress or failed".into(),
                    ));
                }
                AllocationLifecycle::Active => *lifecycle = AllocationLifecycle::Releasing,
            }
        }
        self.release_after_start()
    }

    /// Complete a release whose lifecycle gate has already been acquired.
    fn release_after_start(&self) -> Result<(), GpuError> {
        if let Err(error) = self
            .residency
            .begin_retirement()
            .map_err(residency_error_to_gpu)
        {
            self.set_lifecycle(AllocationLifecycle::Active)?;
            return Err(error);
        }

        if let Err(error) = self.synchronize_pending() {
            // Synchronization failure is retryable. Keep residency in Retiring
            // state so no new consumers/submissions can race the retry.
            self.set_lifecycle(AllocationLifecycle::Active)?;
            return Err(error);
        }

        if let Err(error) = self.backend.release(self.descriptor.id) {
            // release() may fail after partially touching backend state. Never
            // retry an ambiguous native release: retaining/leaking the handle is
            // safer than accidentally releasing a recycled ID twice.
            self.set_lifecycle(AllocationLifecycle::ReleaseFailed)?;
            return Err(error);
        }

        // Native release succeeded. Even if bookkeeping is poisoned, never call
        // backend.release again for this ID.
        self.set_lifecycle(AllocationLifecycle::Released)?;
        let mut charge_slot = self
            .charge
            .lock()
            .map_err(|_| GpuError::Backend("GPU allocation charge lock poisoned".into()))?;
        if let Some(charge) = charge_slot.take() {
            charge.release();
        }
        drop(charge_slot);
        self.residency
            .finish_retirement()
            .map_err(residency_error_to_gpu)
    }

    fn set_lifecycle(&self, next: AllocationLifecycle) -> Result<(), GpuError> {
        let mut lifecycle = self
            .lifecycle
            .lock()
            .map_err(|_| GpuError::Backend("GPU allocation lifecycle lock poisoned".into()))?;
        *lifecycle = next;
        Ok(())
    }
}

impl Drop for ResidentAllocationInner {
    fn drop(&mut self) {
        // Best-effort terminal cleanup. release() waits for every recorded use,
        // refuses active leases/pins and releases the physical buffer at most once.
        let _ = self.release();
    }
}

/// A handle to exactly one physical backend allocation.
///
/// Handles are deliberately not infallibly cloneable. Use the private
/// lifecycle-gated clone path so an explicit retirement cannot race a new owner.
pub struct GpuResidentAllocation {
    inner: Arc<ResidentAllocationInner>,
}

impl std::fmt::Debug for GpuResidentAllocation {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("GpuResidentAllocation")
            .field("buffer_id", &self.inner.descriptor.id)
            .field("adapter_id", &self.inner.descriptor.adapter)
            .field("layout", &self.inner.descriptor.layout)
            .finish()
    }
}

impl GpuResidentAllocation {
    pub(crate) fn new_with_charge(
        backend: Arc<dyn GpuBackend>,
        descriptor: GpuBufferDescriptor,
        device_generation: GpuDeviceGeneration,
        device_activity: Arc<GpuDeviceActivity>,
        allocation_budget: Arc<GpuAllocationBudget>,
        charge: Option<GpuResourceCharge>,
    ) -> Self {
        let id = loop {
            let current = NEXT_RESIDENCY_ID.load(Ordering::Relaxed);
            let next = current
                .checked_add(1)
                .expect("GPU residency ID space exhausted");
            if NEXT_RESIDENCY_ID
                .compare_exchange_weak(current, next, Ordering::Relaxed, Ordering::Relaxed)
                .is_ok()
            {
                break ResidencyId(current);
            }
        };
        Self {
            inner: Arc::new(ResidentAllocationInner {
                backend,
                descriptor,
                device_generation,
                device_activity,
                residency: GpuResidency::new(id),
                lifecycle: Mutex::new(AllocationLifecycle::Active),
                charge: Mutex::new(charge),
                allocation_budget,
            }),
        }
    }

    pub(crate) fn try_clone_handle(&self) -> Result<Self, ResidencyError> {
        let lifecycle = self
            .inner
            .lifecycle
            .lock()
            .map_err(|_| ResidencyError::LockPoisoned)?;
        if *lifecycle != AllocationLifecycle::Active {
            return Err(ResidencyError::Retired);
        }
        Ok(Self {
            inner: Arc::clone(&self.inner),
        })
    }

    pub(crate) fn reserve_sibling_allocation(
        &self,
        kind: GpuAllocationKind,
    ) -> Result<GpuAllocationReservation, crate::gpu_allocation_budget::GpuAllocationAdmissionError>
    {
        self.reserve_sibling_layout(self.inner.descriptor.layout, kind)
    }

    /// Reserve a sibling resource with an explicitly selected format/layout.
    ///
    /// Paired resources such as RGBA pixels and an R32Float validity plane have
    /// different physical layouts but share this allocation budget and device
    /// lifetime. The reservation is acquired before the backend allocation.
    pub(crate) fn reserve_sibling_layout(
        &self,
        layout: crate::gpu::GpuBufferLayout,
        kind: GpuAllocationKind,
    ) -> Result<GpuAllocationReservation, crate::gpu_allocation_budget::GpuAllocationAdmissionError>
    {
        self.inner.allocation_budget.reserve_layout(layout, kind)
    }

    pub(crate) fn create_sibling_allocation(
        &self,
        descriptor: GpuBufferDescriptor,
        charge: GpuResourceCharge,
    ) -> GpuResidentAllocation {
        Self::new_with_charge(
            Arc::clone(&self.inner.backend),
            descriptor,
            self.inner.device_generation,
            Arc::clone(&self.inner.device_activity),
            Arc::clone(&self.inner.allocation_budget),
            Some(charge),
        )
    }

    pub(crate) fn descriptor(&self) -> GpuBufferDescriptor {
        self.inner.descriptor
    }

    pub fn adapter_id(&self) -> crate::gpu::AdapterId {
        self.inner.descriptor.adapter
    }

    pub fn layout(&self) -> crate::gpu::GpuBufferLayout {
        self.inner.descriptor.layout
    }

    pub(crate) fn device_generation(&self) -> GpuDeviceGeneration {
        self.inner.device_generation
    }

    pub(crate) fn device_activity(&self) -> &Arc<GpuDeviceActivity> {
        &self.inner.device_activity
    }

    pub(crate) fn device_lost_error(&self) -> Option<GpuError> {
        self.inner.backend.device_lost_error()
    }

    pub(crate) fn acquire_device_work(&self) -> Option<GpuDeviceWorkGuard<'_>> {
        self.inner.device_activity.acquire()
    }

    pub(crate) fn backend(&self) -> &Arc<dyn GpuBackend> {
        &self.inner.backend
    }

    pub fn acquire_read_lease(&self) -> Result<GpuResidentReadLease, ResidencyError> {
        let allocation = self.try_clone_handle()?;
        let lease = self.inner.residency.acquire_read_lease()?;
        Ok(GpuResidentReadLease {
            _lease: lease,
            allocation,
        })
    }

    pub fn acquire_cache_pin(&self) -> Result<GpuResidentCachePin, ResidencyError> {
        let allocation = self.try_clone_handle()?;
        let pin = self.inner.residency.acquire_cache_pin()?;
        Ok(GpuResidentCachePin {
            _pin: pin,
            allocation,
        })
    }

    /// Register one use after acquiring a read lease for the submitted work.
    pub(crate) fn record_submission(
        &self,
        submission: GpuSubmission,
    ) -> Result<(), ResidencyError> {
        self.inner.residency.record_submission(submission)
    }

    /// Place an accepted submission in quarantine when the executor cannot
    /// register it against every resource. Quarantine keeps this allocation
    /// alive and prevents an early release until a later sync proves completion.
    pub(crate) fn quarantine_submission(
        &self,
        submission: GpuSubmission,
    ) -> Result<(), ResidencyError> {
        self.inner.residency.quarantine_submission(submission)
    }

    /// Transfer the unique allocation handle into a device-owned retirement path.
    /// No new consumer can acquire this allocation after this transition.
    pub(crate) fn enqueue_retirement(self) -> Result<RetirementOwner, (Self, GpuError)> {
        let transition_error = {
            match self.inner.lifecycle.lock() {
                Ok(mut lifecycle) => {
                    if *lifecycle != AllocationLifecycle::Active {
                        Some(GpuError::Backend(
                            "GPU allocation is already retiring or retired".into(),
                        ))
                    } else if Arc::strong_count(&self.inner) != 1 {
                        Some(GpuError::Backend(
                            "GPU allocation still has shared owners or active leases".into(),
                        ))
                    } else {
                        match self.inner.residency.begin_retirement() {
                            Ok(()) => {
                                *lifecycle = AllocationLifecycle::Releasing;
                                None
                            }
                            Err(error) => Some(residency_error_to_gpu(error)),
                        }
                    }
                }
                Err(_) => Some(GpuError::Backend(
                    "GPU allocation lifecycle lock poisoned".into(),
                )),
            }
        };

        if let Some(error) = transition_error {
            return Err((self, error));
        }

        let GpuResidentAllocation { inner } = self;
        Ok(RetirementOwner { inner })
    }

    pub(crate) fn is_managed_by(&self, backend: &Arc<dyn GpuBackend>) -> bool {
        Arc::ptr_eq(&self.inner.backend, backend)
    }

    /// Wait for currently submitted work without sealing or retiring the allocation.
    ///
    /// Callers must hold a read lease while using the resulting contents. This is
    /// intended for cache-backed snapshots: unlike `prepare_readback`, it preserves
    /// the allocation for later GPU consumers.
    pub(crate) fn synchronize_for_snapshot(&self) -> Result<(), GpuError> {
        self.inner.synchronize_pending()
    }

    /// Seal the allocation against new consumers and wait before host readback.
    pub(crate) fn prepare_readback(&self) -> Result<(), GpuError> {
        self.inner
            .residency
            .begin_retirement()
            .map_err(residency_error_to_gpu)?;
        self.inner.synchronize_pending()
    }

    /// Release after all external handles, consumer/cache leases and GPU uses end.
    ///
    /// The lifecycle lock is also the gate used by try_clone_handle. Holding it
    /// across the strong-count check and transition to Releasing prevents a new
    /// handle from appearing between those two operations.
    pub fn release(&self) -> Result<(), GpuError> {
        {
            let mut lifecycle =
                self.inner.lifecycle.lock().map_err(|_| {
                    GpuError::Backend("GPU allocation lifecycle lock poisoned".into())
                })?;
            match *lifecycle {
                AllocationLifecycle::Released => return Ok(()),
                AllocationLifecycle::Releasing | AllocationLifecycle::ReleaseFailed => {
                    return Err(GpuError::Backend(
                        "GPU allocation retirement is already in progress or failed".into(),
                    ));
                }
                AllocationLifecycle::Active => {}
            }
            if Arc::strong_count(&self.inner) != 1 {
                return Err(GpuError::Backend(
                    "GPU allocation still has shared owners".into(),
                ));
            }
            *lifecycle = AllocationLifecycle::Releasing;
        }
        self.inner.release_after_start()
    }

    pub fn is_released(&self) -> Result<bool, GpuError> {
        let lifecycle = self
            .inner
            .lifecycle
            .lock()
            .map_err(|_| GpuError::Backend("GPU allocation lifecycle lock poisoned".into()))?;
        Ok(*lifecycle == AllocationLifecycle::Released)
    }
}

/// Unique strong ownership transferred to a device-owned retirement queue.
pub(crate) struct RetirementOwner {
    inner: Arc<ResidentAllocationInner>,
}

impl RetirementOwner {
    /// Clear completion receipts after the owning backend reports terminal device loss.
    pub(crate) fn abandon_submissions_after_device_loss(&self) -> Result<(), ResidencyError> {
        self.inner.residency.abandon_submissions_after_device_loss()
    }

    pub(crate) fn pending_submissions(&self) -> Result<Vec<GpuSubmission>, ResidencyError> {
        self.inner.residency.pending_submissions()
    }

    pub(crate) fn acknowledge_completed(
        &self,
        submission: GpuSubmission,
    ) -> Result<(), ResidencyError> {
        self.inner.residency.complete_pending_submission(submission)
    }

    /// Release after the device owner has proven that no submission remains in flight.
    pub(crate) fn finish(&self) -> Result<(), ReleaseAttemptError> {
        if !self
            .pending_submissions()
            .map_err(residency_error_to_gpu)
            .map_err(ReleaseAttemptError::BeforeRelease)?
            .is_empty()
        {
            return Err(ReleaseAttemptError::BeforeRelease(GpuError::Backend(
                "GPU retirement attempted native release with pending submissions".into(),
            )));
        }
        let lifecycle = *self.inner.lifecycle.lock().map_err(|_| {
            ReleaseAttemptError::BeforeRelease(GpuError::Backend(
                "GPU allocation lifecycle lock poisoned".into(),
            ))
        })?;
        match lifecycle {
            AllocationLifecycle::Released => return Ok(()),
            AllocationLifecycle::ReleaseFailed => {
                return Err(ReleaseAttemptError::Terminal(ReleaseFailure::Native(
                    GpuError::Backend(
                        "GPU allocation native release previously failed and will not be retried"
                            .into(),
                    ),
                )))
            }
            AllocationLifecycle::Releasing => {}
            AllocationLifecycle::Active => {
                return Err(ReleaseAttemptError::BeforeRelease(GpuError::Backend(
                    "GPU retirement owner does not own a sealed allocation".into(),
                )))
            }
        }

        if let Err(error) = self.inner.backend.release(self.inner.descriptor.id) {
            let bookkeeping = self.inner.set_lifecycle(AllocationLifecycle::ReleaseFailed);
            let error = bookkeeping.err().unwrap_or(error);
            return Err(ReleaseAttemptError::Terminal(ReleaseFailure::Native(error)));
        }

        // Record the native release before final bookkeeping so a poisoned state lock
        // can never cause a second release of the same backend ID.
        if let Err(error) = self.inner.set_lifecycle(AllocationLifecycle::Released) {
            return Err(ReleaseAttemptError::Terminal(ReleaseFailure::Lifecycle(
                error,
            )));
        }
        let mut charge_slot = self.inner.charge.lock().map_err(|_| {
            ReleaseAttemptError::Terminal(ReleaseFailure::Lifecycle(GpuError::Backend(
                "GPU allocation charge lock poisoned".into(),
            )))
        })?;
        if let Some(charge) = charge_slot.take() {
            charge.release();
        }
        drop(charge_slot);
        if let Err(error) = self.inner.residency.finish_retirement() {
            return Err(ReleaseAttemptError::Terminal(ReleaseFailure::Residency(
                residency_error_to_gpu(error),
            )));
        }
        Ok(())
    }

    /// Returns true only after a native release attempt failed ambiguously.
    pub(crate) fn release_failed(&self) -> Result<bool, GpuError> {
        Ok(*self
            .inner
            .lifecycle
            .lock()
            .map_err(|_| GpuError::Backend("GPU allocation lifecycle lock poisoned".into()))?
            == AllocationLifecycle::ReleaseFailed)
    }

    /// Synchronous final-owner fallback used only when the device queue is dropped.
    pub(crate) fn synchronize_and_finish(&self) -> Result<(), GpuError> {
        if self
            .inner
            .lifecycle
            .lock()
            .map_err(|_| GpuError::Backend("GPU allocation lifecycle lock poisoned".into()))?
            .eq(&AllocationLifecycle::ReleaseFailed)
        {
            return Err(GpuError::Backend(
                "GPU allocation native release previously failed and will not be retried".into(),
            ));
        }
        self.inner.synchronize_pending()?;
        self.finish().map_err(|error| match error {
            ReleaseAttemptError::BeforeRelease(error) => error,
            ReleaseAttemptError::Terminal(failure) => GpuError::Backend(format!(
                "GPU allocation reached terminal retirement state: {}",
                failure.message()
            )),
        })
    }
}

/// A validated pair of physical GPU allocations that form one logical tile resource.
///
/// The two planes may use different pixel formats, but must share the backend,
/// adapter, device generation, device activity and allocation budget. Dimensions
/// must match so the secondary plane addresses the same pixel grid as the primary.
#[derive(Debug)]
pub struct GpuResidentAllocationPair {
    primary: GpuResidentAllocation,
    secondary: GpuResidentAllocation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuResidentAllocationPairError {
    SamePhysicalBuffer,
    DifferentBackend,
    DifferentAdapter,
    DifferentDeviceGeneration,
    DifferentDeviceActivity,
    DifferentAllocationBudget,
    DifferentDimensions,
}

impl std::fmt::Display for GpuResidentAllocationPairError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{self:?}")
    }
}

impl std::error::Error for GpuResidentAllocationPairError {}

impl GpuResidentAllocationPair {
    pub fn new(
        primary: GpuResidentAllocation,
        secondary: GpuResidentAllocation,
    ) -> Result<Self, GpuResidentAllocationPairError> {
        if primary.descriptor().id == secondary.descriptor().id {
            return Err(GpuResidentAllocationPairError::SamePhysicalBuffer);
        }
        if !Arc::ptr_eq(primary.backend(), secondary.backend()) {
            return Err(GpuResidentAllocationPairError::DifferentBackend);
        }
        if primary.adapter_id() != secondary.adapter_id() {
            return Err(GpuResidentAllocationPairError::DifferentAdapter);
        }
        if primary.device_generation() != secondary.device_generation() {
            return Err(GpuResidentAllocationPairError::DifferentDeviceGeneration);
        }
        if !Arc::ptr_eq(primary.device_activity(), secondary.device_activity()) {
            return Err(GpuResidentAllocationPairError::DifferentDeviceActivity);
        }
        if !Arc::ptr_eq(
            &primary.inner.allocation_budget,
            &secondary.inner.allocation_budget,
        ) {
            return Err(GpuResidentAllocationPairError::DifferentAllocationBudget);
        }
        let primary_layout = primary.layout();
        let secondary_layout = secondary.layout();
        if primary_layout.width != secondary_layout.width
            || primary_layout.height != secondary_layout.height
        {
            return Err(GpuResidentAllocationPairError::DifferentDimensions);
        }
        Ok(Self {
            primary,
            secondary,
        })
    }

    pub fn primary(&self) -> &GpuResidentAllocation {
        &self.primary
    }

    pub fn secondary(&self) -> &GpuResidentAllocation {
        &self.secondary
    }

    /// Acquire both leases as one operation. If the second acquisition fails,
    /// the first lease is dropped before the error is returned.
    pub fn acquire_read_leases(
        &self,
    ) -> Result<(GpuResidentReadLease, GpuResidentReadLease), ResidencyError> {
        let primary = self.primary.acquire_read_lease()?;
        let secondary = self.secondary.acquire_read_lease()?;
        Ok((primary, secondary))
    }

    pub fn into_allocations(self) -> (GpuResidentAllocation, GpuResidentAllocation) {
        (self.primary, self.secondary)
    }
}

/// Reader lease owns both the logical count and a strong physical-allocation handle.
pub struct GpuResidentReadLease {
    // Drop the logical reference before the strong allocation handle, so the
    // final handle can safely retire the buffer from its Drop implementation.
    _lease: ReadLease,
    allocation: GpuResidentAllocation,
}

impl GpuResidentReadLease {
    pub fn allocation(&self) -> &GpuResidentAllocation {
        &self.allocation
    }
}

/// Cache pin owns both the cache reference and a strong physical-allocation handle.
pub struct GpuResidentCachePin {
    // The cache pin must be dropped before the final strong allocation handle.
    _pin: CachePin,
    allocation: GpuResidentAllocation,
}

impl GpuResidentCachePin {
    pub fn allocation(&self) -> &GpuResidentAllocation {
        &self.allocation
    }
}

fn residency_error_to_gpu(error: ResidencyError) -> GpuError {
    GpuError::Backend(format!("GPU residency state error: {error:?}"))
}

/// Thread-safe shared ownership record for one physical GPU allocation.
#[derive(Debug, Clone)]
pub struct GpuResidency {
    id: ResidencyId,
    state: Arc<Mutex<ResidencyState>>,
}

impl GpuResidency {
    pub fn new(id: ResidencyId) -> Self {
        Self {
            id,
            state: Arc::new(Mutex::new(ResidencyState::default())),
        }
    }

    pub fn id(&self) -> ResidencyId {
        self.id
    }

    pub fn read_leases(&self) -> Result<usize, ResidencyError> {
        Ok(self
            .state
            .lock()
            .map_err(|_| ResidencyError::LockPoisoned)?
            .read_leases)
    }

    pub fn cache_pins(&self) -> Result<usize, ResidencyError> {
        Ok(self
            .state
            .lock()
            .map_err(|_| ResidencyError::LockPoisoned)?
            .cache_pins)
    }

    pub fn in_flight(&self) -> Result<Vec<GpuSubmission>, ResidencyError> {
        Ok(self
            .state
            .lock()
            .map_err(|_| ResidencyError::LockPoisoned)?
            .in_flight
            .keys()
            .copied()
            .map(|sequence| GpuSubmission { sequence })
            .collect())
    }

    fn quarantined_submissions(&self) -> Result<Vec<GpuSubmission>, ResidencyError> {
        Ok(self
            .state
            .lock()
            .map_err(|_| ResidencyError::LockPoisoned)?
            .quarantined_submissions
            .keys()
            .copied()
            .map(|sequence| GpuSubmission { sequence })
            .collect())
    }

    fn pending_submissions(&self) -> Result<Vec<GpuSubmission>, ResidencyError> {
        let state = self
            .state
            .lock()
            .map_err(|_| ResidencyError::LockPoisoned)?;
        let mut sequences = BTreeMap::new();
        for sequence in state
            .in_flight
            .keys()
            .chain(state.quarantined_submissions.keys())
        {
            sequences.insert(*sequence, ());
        }
        Ok(sequences
            .keys()
            .copied()
            .map(|sequence| GpuSubmission { sequence })
            .collect())
    }

    pub fn acquire_read_lease(&self) -> Result<ReadLease, ResidencyError> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| ResidencyError::LockPoisoned)?;
        Self::ensure_active(&state)?;
        state.read_leases = state
            .read_leases
            .checked_add(1)
            .expect("GPU read lease count overflow");
        Ok(ReadLease {
            state: Arc::clone(&self.state),
            active: true,
        })
    }

    pub fn acquire_cache_pin(&self) -> Result<CachePin, ResidencyError> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| ResidencyError::LockPoisoned)?;
        Self::ensure_active(&state)?;
        state.cache_pins = state
            .cache_pins
            .checked_add(1)
            .expect("GPU cache pin count overflow");
        Ok(CachePin {
            state: Arc::clone(&self.state),
            active: true,
        })
    }

    /// Record one accepted queue submission against a physical resource.
    ///
    /// Submission sequences are unique for one backend queue. Duplicates are
    /// rejected so every sequence has one unambiguous completion receipt.
    pub fn record_submission(&self, submission: GpuSubmission) -> Result<(), ResidencyError> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| ResidencyError::LockPoisoned)?;
        Self::ensure_active(&state)?;
        if state.in_flight.contains_key(&submission.sequence)
            || state
                .quarantined_submissions
                .contains_key(&submission.sequence)
        {
            return Err(ResidencyError::DuplicateSubmissionRegistration(submission));
        }
        state.in_flight.insert(submission.sequence, 1);
        Ok(())
    }

    /// Retain an accepted command when registration was only partially applied.
    /// This marker blocks retirement until the backend proves completion.
    fn quarantine_submission(&self, submission: GpuSubmission) -> Result<(), ResidencyError> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| ResidencyError::LockPoisoned)?;
        if state.retired {
            return Err(ResidencyError::Retired);
        }
        if state.in_flight.contains_key(&submission.sequence)
            || state
                .quarantined_submissions
                .contains_key(&submission.sequence)
        {
            return Err(ResidencyError::DuplicateSubmissionRegistration(submission));
        }
        state.quarantined_submissions.insert(submission.sequence, 1);
        Ok(())
    }

    /// Clear a quarantine marker only after backend synchronization succeeds.
    fn complete_quarantined_submission(
        &self,
        submission: GpuSubmission,
    ) -> Result<(), ResidencyError> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| ResidencyError::LockPoisoned)?;
        let Some(uses) = state.quarantined_submissions.get_mut(&submission.sequence) else {
            return Err(ResidencyError::UnknownSubmission(submission));
        };
        *uses -= 1;
        if *uses == 0 {
            state.quarantined_submissions.remove(&submission.sequence);
        }
        Ok(())
    }

    /// Forget pending device work only after the backend has reported terminal device loss.
    ///
    /// The allocation must already be sealed for retirement. Device loss makes GPU
    /// completion receipts unobtainable; it does not permit this path while readers
    /// or cache pins can still access the allocation.
    fn abandon_submissions_after_device_loss(&self) -> Result<(), ResidencyError> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| ResidencyError::LockPoisoned)?;
        if !state.retiring || state.retired {
            return Err(ResidencyError::Retired);
        }
        if state.read_leases != 0 || state.cache_pins != 0 {
            return Err(ResidencyError::InUse);
        }
        state.in_flight.clear();
        state.quarantined_submissions.clear();
        Ok(())
    }

    /// Complete a sequence from either normal tracking or quarantine.
    fn complete_pending_submission(&self, submission: GpuSubmission) -> Result<(), ResidencyError> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| ResidencyError::LockPoisoned)?;
        if state.retired {
            return Err(ResidencyError::Retired);
        }
        if state.in_flight.remove(&submission.sequence).is_some()
            || state
                .quarantined_submissions
                .remove(&submission.sequence)
                .is_some()
        {
            Ok(())
        } else {
            Err(ResidencyError::UnknownSubmission(submission))
        }
    }

    /// Acknowledge one previously recorded use after backend completion.
    pub fn complete_submission(&self, submission: GpuSubmission) -> Result<(), ResidencyError> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| ResidencyError::LockPoisoned)?;
        Self::ensure_active(&state)?;
        let Some(uses) = state.in_flight.get_mut(&submission.sequence) else {
            return Err(ResidencyError::UnknownSubmission(submission));
        };
        *uses -= 1;
        if *uses == 0 {
            state.in_flight.remove(&submission.sequence);
        }
        Ok(())
    }

    /// Complete all registered resource uses covered by a successful backend
    /// synchronization of this submission.
    fn complete_submission_all(&self, submission: GpuSubmission) -> Result<(), ResidencyError> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| ResidencyError::LockPoisoned)?;
        if state.retired {
            return Err(ResidencyError::Retired);
        }
        if state.in_flight.remove(&submission.sequence).is_none() {
            return Err(ResidencyError::UnknownSubmission(submission));
        }
        Ok(())
    }

    pub fn is_retirable(&self) -> Result<bool, ResidencyError> {
        let state = self
            .state
            .lock()
            .map_err(|_| ResidencyError::LockPoisoned)?;
        Ok(!state.retiring
            && !state.retired
            && state.read_leases == 0
            && state.cache_pins == 0
            && state.in_flight.is_empty()
            && state.quarantined_submissions.is_empty())
    }

    /// Atomically prevent new leases/submissions and start retirement.
    fn begin_retirement(&self) -> Result<(), ResidencyError> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| ResidencyError::LockPoisoned)?;
        if state.retired {
            return Err(ResidencyError::Retired);
        }
        if !state.retiring {
            if state.read_leases != 0 || state.cache_pins != 0 {
                return Err(ResidencyError::InUse);
            }
            state.retiring = true;
        }
        Ok(())
    }

    /// Mark retirement complete after native release has succeeded.
    fn finish_retirement(&self) -> Result<(), ResidencyError> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| ResidencyError::LockPoisoned)?;
        if !state.retiring {
            return Err(ResidencyError::Retired);
        }
        if !state.in_flight.is_empty() || !state.quarantined_submissions.is_empty() {
            return Err(ResidencyError::PendingSubmissions);
        }
        state.retiring = false;
        state.retired = true;
        Ok(())
    }

    /// Compatibility helper for backend-neutral accounting tests.
    pub fn mark_retired(&self) -> Result<(), ResidencyError> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| ResidencyError::LockPoisoned)?;
        Self::ensure_active(&state)?;
        if state.read_leases != 0 || state.cache_pins != 0 {
            return Err(ResidencyError::InUse);
        }
        if !state.in_flight.is_empty() || !state.quarantined_submissions.is_empty() {
            return Err(ResidencyError::PendingSubmissions);
        }
        state.retired = true;
        Ok(())
    }

    pub fn is_retired(&self) -> Result<bool, ResidencyError> {
        Ok(self
            .state
            .lock()
            .map_err(|_| ResidencyError::LockPoisoned)?
            .retired)
    }

    fn ensure_active(state: &ResidencyState) -> Result<(), ResidencyError> {
        if state.retired || state.retiring {
            Err(ResidencyError::Retired)
        } else {
            Ok(())
        }
    }
}

/// A clonable read lease for one graph consumer.
pub struct ReadLease {
    state: Arc<Mutex<ResidencyState>>,
    active: bool,
}

impl Drop for ReadLease {
    fn drop(&mut self) {
        if self.active {
            if let Ok(mut state) = self.state.lock() {
                debug_assert!(state.read_leases > 0);
                state.read_leases -= 1;
            }
            self.active = false;
        }
    }
}

/// A cache reference which is independent from graph consumer leases.
pub struct CachePin {
    state: Arc<Mutex<ResidencyState>>,
    active: bool,
}

impl Drop for CachePin {
    fn drop(&mut self) {
        if self.active {
            if let Ok(mut state) = self.state.lock() {
                debug_assert!(state.cache_pins > 0);
                state.cache_pins -= 1;
            }
            self.active = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    fn submission(sequence: u64) -> GpuSubmission {
        GpuSubmission { sequence }
    }

    #[test]
    fn concurrent_readers_hold_the_shared_allocation_until_every_lease_drops() {
        use std::sync::mpsc;

        let residency = GpuResidency::new(ResidencyId(1));
        let first = residency.acquire_read_lease().unwrap();
        let second = residency.acquire_read_lease().unwrap();
        let (first_dropped_tx, first_dropped_rx) = mpsc::channel();
        let (release_second_tx, release_second_rx) = mpsc::channel();

        let first_thread = thread::spawn(move || {
            drop(first);
            first_dropped_tx.send(()).unwrap();
        });
        let second_thread = thread::spawn(move || {
            release_second_rx.recv().unwrap();
            drop(second);
        });

        first_dropped_rx.recv().unwrap();
        first_thread.join().unwrap();
        assert_eq!(residency.read_leases().unwrap(), 1);
        assert!(!residency.is_retirable().unwrap());

        release_second_tx.send(()).unwrap();
        second_thread.join().unwrap();
        assert_eq!(residency.read_leases().unwrap(), 0);
        assert!(residency.is_retirable().unwrap());
    }

    #[test]
    fn duplicate_submission_receipt_is_rejected_without_leaking_a_use() {
        let residency = GpuResidency::new(ResidencyId(2));
        let lease = residency.acquire_read_lease().unwrap();
        residency.record_submission(submission(11)).unwrap();
        residency.record_submission(submission(12)).unwrap();

        assert_eq!(
            residency.record_submission(submission(11)),
            Err(ResidencyError::DuplicateSubmissionRegistration(submission(
                11
            )))
        );
        residency.complete_submission(submission(12)).unwrap();
        residency.complete_submission(submission(11)).unwrap();
        assert!(residency.in_flight().unwrap().is_empty());
        assert!(!residency.is_retirable().unwrap());
        drop(lease);
        assert!(residency.is_retirable().unwrap());
    }

    #[test]
    fn cache_pin_survives_graph_reader_retirement() {
        let residency = GpuResidency::new(ResidencyId(3));
        let lease = residency.acquire_read_lease().unwrap();
        let pin = residency.acquire_cache_pin().unwrap();
        drop(lease);
        assert_eq!(residency.read_leases().unwrap(), 0);
        assert_eq!(residency.cache_pins().unwrap(), 1);
        assert!(!residency.is_retirable().unwrap());
        drop(pin);
        assert!(residency.is_retirable().unwrap());
    }

    #[test]
    fn unknown_completion_and_retired_access_are_rejected() {
        let residency = GpuResidency::new(ResidencyId(4));
        residency.record_submission(submission(5)).unwrap();
        assert_eq!(
            residency.complete_submission(submission(6)),
            Err(ResidencyError::UnknownSubmission(submission(6)))
        );
        residency.complete_submission(submission(5)).unwrap();
        residency.mark_retired().unwrap();
        assert!(residency.is_retired().unwrap());
        assert!(matches!(
            residency.acquire_cache_pin(),
            Err(ResidencyError::Retired)
        ));
    }

    #[test]
    fn direct_retirement_does_not_seal_a_resource_with_pending_submissions() {
        let residency = GpuResidency::new(ResidencyId(7));
        let submission = submission(71);
        residency.record_submission(submission).unwrap();

        assert_eq!(
            residency.mark_retired(),
            Err(ResidencyError::PendingSubmissions)
        );
        assert!(residency.complete_submission(submission).is_ok());
        assert!(residency.is_retirable().unwrap());
        residency.mark_retired().unwrap();
        assert!(residency.is_retired().unwrap());
    }

    #[test]
    fn cancelled_consumer_releases_only_its_own_lease() {
        let residency = GpuResidency::new(ResidencyId(5));
        let cancelled = residency.acquire_read_lease().unwrap();
        let active = residency.acquire_read_lease().unwrap();
        drop(cancelled);
        assert_eq!(residency.read_leases().unwrap(), 1);
        assert!(!residency.is_retirable().unwrap());
        drop(active);
        assert!(residency.is_retirable().unwrap());
    }

    #[test]
    fn shared_handles_observe_one_retirement_state() {
        let residency = GpuResidency::new(ResidencyId(6));
        let another_handle = residency.clone();
        let pin = another_handle.acquire_cache_pin().unwrap();
        assert!(!residency.is_retirable().unwrap());
        drop(pin);
        assert!(residency.is_retirable().unwrap());
        residency.mark_retired().unwrap();
        assert!(another_handle.is_retired().unwrap());
    }
}

#[cfg(test)]
mod allocation_tests {
    use super::*;
    use crate::gpu::{
        AdapterId, GpuBufferId, GpuBufferLayout, GpuCapabilities, GpuKernelParameters,
        GpuPixelFormat, GpuReadback,
    };
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

    struct MockBackend {
        next_id: AtomicU64,
        release_count: AtomicUsize,
        sync_count: AtomicUsize,
        fail_next_sync: std::sync::atomic::AtomicBool,
        fail_next_release: std::sync::atomic::AtomicBool,
    }

    impl MockBackend {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                next_id: AtomicU64::new(1),
                release_count: AtomicUsize::new(0),
                sync_count: AtomicUsize::new(0),
                fail_next_sync: std::sync::atomic::AtomicBool::new(false),
                fail_next_release: std::sync::atomic::AtomicBool::new(false),
            })
        }

        fn fail_next_sync(&self) {
            self.fail_next_sync.store(true, Ordering::SeqCst);
        }

        fn fail_next_release(&self) {
            self.fail_next_release.store(true, Ordering::SeqCst);
        }
    }

    impl GpuBackend for MockBackend {
        fn adapter_id(&self) -> crate::gpu::AdapterId {
            AdapterId(1)
        }

        fn capabilities(&self) -> GpuCapabilities {
            GpuCapabilities {
                max_buffer_size: 1 << 30,
                max_storage_buffer_binding_size: 1 << 28,
                max_workgroups_per_dimension: 65535,
                supports_f32_storage: true,
            }
        }

        fn allocate(
            &self,
            layout: crate::gpu::GpuBufferLayout,
        ) -> Result<GpuBufferDescriptor, GpuError> {
            let id = self.next_id.fetch_add(1, Ordering::Relaxed);
            Ok(GpuBufferDescriptor {
                id: GpuBufferId(id),
                adapter: self.adapter_id(),
                layout,
                allocation_bytes: layout.byte_len()?,
            })
        }

        fn release(&self, _buffer: GpuBufferId) -> Result<(), GpuError> {
            if self.fail_next_release.swap(false, Ordering::SeqCst) {
                return Err(GpuError::Backend("injected release failure".into()));
            }
            self.release_count.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }

        fn upload(
            &self,
            layout: GpuBufferLayout,
            _bytes: &[u8],
        ) -> Result<GpuBufferDescriptor, GpuError> {
            self.allocate(layout)
        }

        fn readback(&self, buffer: GpuBufferId) -> Result<GpuReadback, GpuError> {
            let _ = buffer;
            let layout = GpuBufferLayout::tight(1, 1, GpuPixelFormat::Rgba32Float)?;
            GpuReadback::new(layout, Arc::from(vec![0_u8; 16]))
        }

        fn dispatch(
            &self,
            _buffer: GpuBufferId,
            _parameters: GpuKernelParameters,
        ) -> Result<GpuSubmission, GpuError> {
            self.sync_count.fetch_add(0, Ordering::Relaxed);
            Ok(GpuSubmission { sequence: 1 })
        }

        fn dispatch_into(
            &self,
            _input: GpuBufferId,
            _output: GpuBufferId,
            _parameters: GpuKernelParameters,
        ) -> Result<GpuSubmission, GpuError> {
            Ok(GpuSubmission { sequence: 1 })
        }

        fn synchronize(&self, _submission: GpuSubmission) -> Result<(), GpuError> {
            self.sync_count.fetch_add(1, Ordering::SeqCst);
            if self.fail_next_sync.swap(false, Ordering::SeqCst) {
                return Err(GpuError::Backend("injected synchronization failure".into()));
            }
            Ok(())
        }
    }

    #[test]
    fn sibling_layout_reservation_accounts_for_distinct_validity_plane_size() {
        let backend = MockBackend::new();
        let rgba_layout = GpuBufferLayout::tight(8, 4, GpuPixelFormat::Rgba32Float).unwrap();
        let descriptor = backend.allocate(rgba_layout).unwrap();
        let budget = Arc::new(GpuAllocationBudget::new(8 * 4 * (16 + 4)));
        let mut rgba_reservation = budget
            .reserve_layout(rgba_layout, GpuAllocationKind::Upload)
            .unwrap();
        rgba_reservation.reconcile_descriptor(&descriptor).unwrap();
        let allocation = GpuResidentAllocation::new_with_charge(
            backend.clone(),
            descriptor,
            GpuDeviceGeneration(1),
            Arc::new(GpuDeviceActivity::new()),
            Arc::clone(&budget),
            Some(rgba_reservation.into_resource_charge()),
        );

        let validity_layout = GpuBufferLayout::tight(8, 4, GpuPixelFormat::R32Float).unwrap();
        let reservation = allocation
            .reserve_sibling_layout(validity_layout, GpuAllocationKind::Buffer)
            .unwrap();
        assert_eq!(reservation.reserved_bytes(), 8 * 4 * 4);
        assert_eq!(budget.used_bytes().unwrap(), 8 * 4 * (16 + 4));
    }

    #[test]
    fn paired_allocations_validate_shared_device_and_acquire_both_read_leases() {
        let backend = MockBackend::new();
        let budget = Arc::new(GpuAllocationBudget::new(1024));
        let activity = Arc::new(GpuDeviceActivity::new());
        let primary_layout =
            GpuBufferLayout::tight(2, 2, GpuPixelFormat::Rgba32Float).unwrap();
        let secondary_layout =
            GpuBufferLayout::tight(2, 2, GpuPixelFormat::R32Float).unwrap();

        let mut primary_reservation = budget
            .reserve_layout(primary_layout, GpuAllocationKind::Upload)
            .unwrap();
        let primary_descriptor = backend.allocate(primary_layout).unwrap();
        primary_reservation
            .reconcile_descriptor(&primary_descriptor)
            .unwrap();
        let primary = GpuResidentAllocation::new_with_charge(
            backend.clone(),
            primary_descriptor,
            GpuDeviceGeneration(1),
            Arc::clone(&activity),
            Arc::clone(&budget),
            Some(primary_reservation.into_resource_charge()),
        );

        let mut secondary_reservation = budget
            .reserve_layout(secondary_layout, GpuAllocationKind::Upload)
            .unwrap();
        let secondary_descriptor = backend.allocate(secondary_layout).unwrap();
        secondary_reservation
            .reconcile_descriptor(&secondary_descriptor)
            .unwrap();
        let secondary = GpuResidentAllocation::new_with_charge(
            backend,
            secondary_descriptor,
            GpuDeviceGeneration(1),
            activity,
            Arc::clone(&budget),
            Some(secondary_reservation.into_resource_charge()),
        );

        let pair = GpuResidentAllocationPair::new(primary, secondary).unwrap();
        assert_eq!(budget.used_bytes().unwrap(), 80);
        let (_primary_lease, _secondary_lease) = pair.acquire_read_leases().unwrap();
        assert_eq!(pair.primary().layout().format, GpuPixelFormat::Rgba32Float);
        assert_eq!(pair.secondary().layout().format, GpuPixelFormat::R32Float);
    }

    #[test]
    fn read_lease_keeps_native_buffer_alive_until_last_owner_drops() {
        let backend = MockBackend::new();
        let layout = GpuBufferLayout::tight(1, 1, GpuPixelFormat::Rgba32Float).unwrap();
        let descriptor = backend.allocate(layout).unwrap();
        let allocation = GpuResidentAllocation::new_with_charge(
            backend.clone(),
            descriptor,
            GpuDeviceGeneration(1),
            Arc::new(GpuDeviceActivity::new()),
            Arc::new(GpuAllocationBudget::new(u64::MAX)),
            None,
        );
        let lease = allocation.acquire_read_lease().unwrap();
        drop(allocation);
        assert_eq!(backend.release_count.load(Ordering::SeqCst), 0);
        drop(lease);
        assert_eq!(backend.release_count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn queue_owner_finish_is_idempotent_after_native_release_succeeds() {
        let backend = MockBackend::new();
        let layout = GpuBufferLayout::tight(1, 1, GpuPixelFormat::Rgba32Float).unwrap();
        let descriptor = backend.allocate(layout).unwrap();
        let allocation = GpuResidentAllocation::new_with_charge(
            backend.clone(),
            descriptor,
            GpuDeviceGeneration(1),
            Arc::new(GpuDeviceActivity::new()),
            Arc::new(GpuAllocationBudget::new(u64::MAX)),
            None,
        );
        let owner = allocation.enqueue_retirement().unwrap();

        owner.finish().unwrap();
        assert_eq!(backend.release_count.load(Ordering::SeqCst), 1);
        owner.finish().unwrap();
        assert_eq!(backend.release_count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn release_synchronizes_every_distinct_pending_submission_before_release() {
        let backend = MockBackend::new();
        let layout = GpuBufferLayout::tight(1, 1, GpuPixelFormat::Rgba32Float).unwrap();
        let descriptor = backend.allocate(layout).unwrap();
        let allocation = GpuResidentAllocation::new_with_charge(
            backend.clone(),
            descriptor,
            GpuDeviceGeneration(1),
            Arc::new(GpuDeviceActivity::new()),
            Arc::new(GpuAllocationBudget::new(u64::MAX)),
            None,
        );
        allocation
            .record_submission(GpuSubmission { sequence: 2 })
            .unwrap();
        allocation
            .record_submission(GpuSubmission { sequence: 4 })
            .unwrap();
        allocation
            .record_submission(GpuSubmission { sequence: 6 })
            .unwrap();
        allocation.release().unwrap();
        assert_eq!(backend.sync_count.load(Ordering::SeqCst), 3);
        assert_eq!(backend.release_count.load(Ordering::SeqCst), 1);
        allocation.release().unwrap();
        assert_eq!(backend.release_count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn release_refuses_a_live_cache_pin_without_freeing_native_memory() {
        let backend = MockBackend::new();
        let layout = GpuBufferLayout::tight(1, 1, GpuPixelFormat::Rgba32Float).unwrap();
        let descriptor = backend.allocate(layout).unwrap();
        let allocation = GpuResidentAllocation::new_with_charge(
            backend.clone(),
            descriptor,
            GpuDeviceGeneration(1),
            Arc::new(GpuDeviceActivity::new()),
            Arc::new(GpuAllocationBudget::new(u64::MAX)),
            None,
        );
        let pin = allocation.acquire_cache_pin().unwrap();
        assert!(allocation.release().is_err());
        assert_eq!(backend.release_count.load(Ordering::SeqCst), 0);
        drop(pin);
        allocation.release().unwrap();
        assert_eq!(backend.release_count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn failed_backend_synchronization_keeps_native_memory_allocated_and_can_retry() {
        let backend = MockBackend::new();
        let layout = GpuBufferLayout::tight(1, 1, GpuPixelFormat::Rgba32Float).unwrap();
        let descriptor = backend.allocate(layout).unwrap();
        let allocation = GpuResidentAllocation::new_with_charge(
            backend.clone(),
            descriptor,
            GpuDeviceGeneration(1),
            Arc::new(GpuDeviceActivity::new()),
            Arc::new(GpuAllocationBudget::new(u64::MAX)),
            None,
        );
        allocation
            .record_submission(GpuSubmission { sequence: 9 })
            .unwrap();

        backend.fail_next_sync();
        assert!(allocation.release().is_err());
        assert_eq!(backend.release_count.load(Ordering::SeqCst), 0);
        assert!(allocation
            .record_submission(GpuSubmission { sequence: 10 })
            .is_err());

        allocation.release().unwrap();
        assert_eq!(backend.sync_count.load(Ordering::SeqCst), 2);
        assert_eq!(backend.release_count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn quarantined_submission_blocks_retirement_until_successful_retry() {
        let backend = MockBackend::new();
        let layout = GpuBufferLayout::tight(1, 1, GpuPixelFormat::Rgba32Float).unwrap();
        let descriptor = backend.allocate(layout).unwrap();
        let allocation = GpuResidentAllocation::new_with_charge(
            backend.clone(),
            descriptor,
            GpuDeviceGeneration(1),
            Arc::new(GpuDeviceActivity::new()),
            Arc::new(GpuAllocationBudget::new(u64::MAX)),
            None,
        );
        let submission = GpuSubmission { sequence: 91 };

        allocation.quarantine_submission(submission).unwrap();
        backend.fail_next_sync();
        assert!(allocation.release().is_err());
        assert_eq!(backend.release_count.load(Ordering::SeqCst), 0);
        assert!(!allocation.is_released().unwrap());

        allocation.release().unwrap();
        assert_eq!(backend.sync_count.load(Ordering::SeqCst), 2);
        assert_eq!(backend.release_count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn ambiguous_backend_release_failure_is_never_retried() {
        let backend = MockBackend::new();
        let layout = GpuBufferLayout::tight(1, 1, GpuPixelFormat::Rgba32Float).unwrap();
        let descriptor = backend.allocate(layout).unwrap();
        let allocation = GpuResidentAllocation::new_with_charge(
            backend.clone(),
            descriptor,
            GpuDeviceGeneration(1),
            Arc::new(GpuDeviceActivity::new()),
            Arc::new(GpuAllocationBudget::new(u64::MAX)),
            None,
        );

        backend.fail_next_release();
        assert!(allocation.release().is_err());
        assert_eq!(backend.release_count.load(Ordering::SeqCst), 0);
        assert!(allocation.release().is_err());
        assert_eq!(backend.release_count.load(Ordering::SeqCst), 0);
        assert!(allocation
            .record_submission(GpuSubmission { sequence: 77 })
            .is_err());
    }

    #[test]
    fn acquire_read_lease_is_rejected_after_retirement_starts() {
        let backend = MockBackend::new();
        let layout = GpuBufferLayout::tight(1, 1, GpuPixelFormat::Rgba32Float).unwrap();
        let descriptor = backend.allocate(layout).unwrap();
        let allocation = GpuResidentAllocation::new_with_charge(
            backend.clone(),
            descriptor,
            GpuDeviceGeneration(1),
            Arc::new(GpuDeviceActivity::new()),
            Arc::new(GpuAllocationBudget::new(u64::MAX)),
            None,
        );

        allocation.prepare_readback().unwrap();
        assert!(matches!(
            allocation.acquire_read_lease(),
            Err(ResidencyError::Retired)
        ));
        assert_eq!(backend.release_count.load(Ordering::SeqCst), 0);
        allocation.release().unwrap();
        assert_eq!(backend.release_count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn concurrent_handle_clone_and_release_are_serialized() {
        use std::sync::Barrier;
        use std::thread;

        let backend = MockBackend::new();
        let layout = GpuBufferLayout::tight(1, 1, GpuPixelFormat::Rgba32Float).unwrap();
        let descriptor = backend.allocate(layout).unwrap();
        let allocation = Arc::new(GpuResidentAllocation::new_with_charge(
            backend.clone(),
            descriptor,
            GpuDeviceGeneration(1),
            Arc::new(GpuDeviceActivity::new()),
            Arc::new(GpuAllocationBudget::new(u64::MAX)),
            None,
        ));
        let barrier = Arc::new(Barrier::new(2));

        let clone_owner = Arc::clone(&allocation);
        let clone_barrier = Arc::clone(&barrier);
        let clone_thread = thread::spawn(move || {
            clone_barrier.wait();
            clone_owner.try_clone_handle()
        });

        let release_owner = Arc::clone(&allocation);
        let release_barrier = Arc::clone(&barrier);
        let release_thread = thread::spawn(move || {
            release_barrier.wait();
            release_owner.release()
        });

        let clone_result = clone_thread.join().unwrap();
        let release_result = release_thread.join().unwrap();

        match (clone_result, release_result) {
            (Ok(shared), Err(_)) => {
                drop(shared);
                allocation.release().unwrap();
            }
            (Err(ResidencyError::Retired), Ok(())) => {}
            (other_clone, other_release) => {
                panic!(
                    "unexpected clone/release race outcome: clone={:?}, release={:?}",
                    other_clone.as_ref().map(|_| "cloned"),
                    other_release
                );
            }
        }
        assert_eq!(backend.release_count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn extra_shared_handle_prevents_explicit_release() {
        let backend = MockBackend::new();
        let layout = GpuBufferLayout::tight(1, 1, GpuPixelFormat::Rgba32Float).unwrap();
        let descriptor = backend.allocate(layout).unwrap();
        let allocation = GpuResidentAllocation::new_with_charge(
            backend.clone(),
            descriptor,
            GpuDeviceGeneration(1),
            Arc::new(GpuDeviceActivity::new()),
            Arc::new(GpuAllocationBudget::new(u64::MAX)),
            None,
        );
        let shared = allocation.try_clone_handle().unwrap();

        assert!(allocation.release().is_err());
        assert_eq!(backend.release_count.load(Ordering::SeqCst), 0);
        drop(shared);
        allocation.release().unwrap();
        assert_eq!(backend.release_count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn resident_release_returns_budget_only_after_native_release_succeeds() {
        let backend = MockBackend::new();
        let layout = GpuBufferLayout::tight(1, 1, GpuPixelFormat::Rgba32Float).unwrap();
        let budget = Arc::new(GpuAllocationBudget::new(1024));
        let reservation = budget
            .reserve_layout(layout, GpuAllocationKind::Buffer)
            .unwrap();
        let descriptor = backend.allocate(layout).unwrap();
        let allocation = GpuResidentAllocation::new_with_charge(
            backend.clone(),
            descriptor,
            GpuDeviceGeneration(1),
            Arc::new(GpuDeviceActivity::new()),
            Arc::clone(&budget),
            Some(reservation.into_resource_charge()),
        );

        assert_eq!(budget.used_bytes().unwrap(), 16);
        allocation.release().unwrap();
        assert_eq!(budget.used_bytes().unwrap(), 0);
        assert_eq!(backend.release_count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn ambiguous_resident_release_failure_retains_budget_charge() {
        let backend = MockBackend::new();
        let layout = GpuBufferLayout::tight(1, 1, GpuPixelFormat::Rgba32Float).unwrap();
        let budget = Arc::new(GpuAllocationBudget::new(1024));
        let reservation = budget
            .reserve_layout(layout, GpuAllocationKind::Buffer)
            .unwrap();
        let descriptor = backend.allocate(layout).unwrap();
        let allocation = GpuResidentAllocation::new_with_charge(
            backend.clone(),
            descriptor,
            GpuDeviceGeneration(1),
            Arc::new(GpuDeviceActivity::new()),
            Arc::clone(&budget),
            Some(reservation.into_resource_charge()),
        );

        backend.fail_next_release();
        assert!(allocation.release().is_err());
        assert_eq!(budget.used_bytes().unwrap(), 16);
        assert!(allocation.release().is_err());
        assert_eq!(budget.used_bytes().unwrap(), 16);
        assert_eq!(backend.release_count.load(Ordering::SeqCst), 0);
    }
}
