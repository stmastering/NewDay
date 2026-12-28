//! Device-owned retirement queue for GPU resident allocations.
//!
//! The queue owns allocations after they have been sealed against new
//! consumers. A device owner polls backend completion and calls `poll`; the
//! queue only releases resources after every submission is acknowledged.

use crate::{
    gpu::{GpuError, GpuSubmission},
    gpu_residency::{GpuResidentAllocation, ResidencyError},
};
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};

/// Completion is deliberately a separate device-owner concern. A provider must
/// return `Ok(false)` when the sequence is still in flight, `Ok(true)` only
/// after it is safe to reuse the resource, and an error when device state is
/// uncertain. Errors never discard the queued allocation.
pub trait GpuCompletionProvider: Send + Sync {
    fn is_complete(&self, submission: GpuSubmission) -> Result<bool, GpuError>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RetirementQueueError {
    QueuePoisoned,
    Allocation(GpuError),
    Residency(ResidencyError),
    UnknownTicket(RetirementTicket),
}

impl std::fmt::Display for RetirementQueueError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::QueuePoisoned => formatter.write_str("GPU retirement queue lock is poisoned"),
            Self::Allocation(error) => write!(formatter, "GPU allocation retirement failed: {error}"),
            Self::Residency(error) => write!(formatter, "GPU residency transition failed: {error}"),
            Self::UnknownTicket(ticket) => {
                write!(formatter, "unknown GPU retirement ticket {}", ticket.sequence())
            }
        }
    }
}

impl std::error::Error for RetirementQueueError {}

struct PendingRetirement {
    ticket: RetirementTicket,
    allocation: GpuResidentAllocation,
    submissions: Vec<GpuSubmission>,
    next_submission: usize,
}

#[derive(Default)]
struct QueueState {
    next_ticket: u64,
    pending: VecDeque<PendingRetirement>,
    completed: BTreeMap<u64, ()>,
}

/// A queue owned by the GPU device/runtime. It does not create a thread or poll
/// implicitly: the owner drives progress at a predictable scheduling boundary.
pub struct GpuRetirementQueue {
    state: Mutex<QueueState>,
}

impl Default for GpuRetirementQueue {
    fn default() -> Self {
        Self::new()
    }
}

impl GpuRetirementQueue {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(QueueState {
                next_ticket: 1,
                ..QueueState::default()
            }),
        }
    }

    /// Transfer the unique allocation handle into the queue.
    ///
    /// The allocation is first sealed against new leases/submissions. If it has
    /// outstanding graph owners, leases or cache pins, ownership stays with the
    /// caller and the error is returned.
    pub fn enqueue(
        &self,
        allocation: GpuResidentAllocation,
    ) -> Result<RetirementTicket, (GpuResidentAllocation, RetirementQueueError)> {
        let (inner, allocation) = match allocation.enqueue_retirement() {
            Ok(inner) => (inner, None),
            Err((allocation, error)) => {
                return Err((allocation, RetirementQueueError::Allocation(error)))
            }
        };
        // Reconstitute the uniquely owned public handle around the same inner.
        let allocation = unsafe { GpuResidentAllocation::from_queue_owner(inner) };
        let submissions = match allocation.pending_submissions() {
            Ok(submissions) => submissions,
            Err(error) => {
                return Err((allocation, RetirementQueueError::Residency(error)))
            }
        };

        let mut state = match self.state.lock() {
            Ok(state) => state,
            Err(_) => {
                return Err((allocation, RetirementQueueError::QueuePoisoned))
            }
        };
        let ticket = RetirementTicket(state.next_ticket);
        let Some(next_ticket) = state.next_ticket.checked_add(1) else {
            return Err((
                allocation,
                RetirementQueueError::Allocation(GpuError::SizeOverflow),
            ));
        };
        state.next_ticket = next_ticket;
        state.pending.push_back(PendingRetirement {
            ticket,
            allocation,
            submissions,
            next_submission: 0,
        });
        Ok(ticket)
    }

    /// Poll each queued allocation. Every submission is acknowledged only after
    /// its completion provider returns true. A provider error leaves that
    /// submission and all remaining ownership intact for a retry.
    pub fn poll(
        &self,
        completion: &dyn GpuCompletionProvider,
    ) -> Result<RetirementPoll, RetirementQueueError> {
        let mut state = self.state.lock().map_err(|_| RetirementQueueError::QueuePoisoned)?;
        let mut result = RetirementPoll::default();
        let initial_len = state.pending.len();

        for _ in 0..initial_len {
            let Some(mut pending) = state.pending.pop_front() else {
                break;
            };
            let mut failed = None;
            while pending.next_submission < pending.submissions.len() {
                let submission = pending.submissions[pending.next_submission];
                match completion.is_complete(submission) {
                    Ok(false) => break,
                    Ok(true) => {
                        pending
                            .allocation
                            .acknowledge_completed(submission)
                            .map_err(RetirementQueueError::Residency)?;
                        pending.next_submission += 1;
                    }
                    Err(error) => {
                        failed = Some(error);
                        break;
                    }
                }
            }

            if let Some(error) = failed {
                state.pending.push_front(pending);
                return Err(RetirementQueueError::Allocation(error));
            }

            if pending.next_submission == pending.submissions.len() {
                pending
                    .allocation
                    .finish_queued_retirement()
                    .map_err(RetirementQueueError::Allocation)?;
                state.completed.insert(pending.ticket.sequence(), ());
                result.completed_allocations += 1;
            } else {
                result.pending_allocations += 1;
                state.pending.push_back(pending);
            }
        }
        Ok(result)
    }

    pub fn is_complete(
        &self,
        ticket: RetirementTicket,
    ) -> Result<bool, RetirementQueueError> {
        let state = self.state.lock().map_err(|_| RetirementQueueError::QueuePoisoned)?;
        Ok(state.completed.contains_key(&ticket.sequence()))
    }

    pub fn pending_count(&self) -> Result<usize, RetirementQueueError> {
        Ok(self
            .state
            .lock()
            .map_err(|_| RetirementQueueError::QueuePoisoned)?
            .pending
            .len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        gpu::{AdapterId, GpuBackend, GpuBufferDescriptor, GpuBufferId, GpuBufferLayout,
            GpuCapabilities, GpuKernelParameters, GpuPixelFormat, GpuReadback},
        gpu_residency::GpuResidentAllocation,
    };
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex,
    };

    struct MockBackend {
        releases: AtomicUsize,
    }

    impl GpuBackend for MockBackend {
        fn adapter_id(&self) -> AdapterId {
            AdapterId(1)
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
            self.releases.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
        fn upload(&self, layout: GpuBufferLayout, _: &[u8]) -> Result<GpuBufferDescriptor, GpuError> {
            self.allocate(layout)
        }
        fn readback(&self, _: GpuBufferId) -> Result<GpuReadback, GpuError> {
            Err(GpuError::Backend("unused readback".into()))
        }
        fn dispatch(&self, _: GpuBufferId, _: GpuKernelParameters) -> Result<GpuSubmission, GpuError> {
            Err(GpuError::Backend("unused dispatch".into()))
        }
        fn dispatch_into(&self, _: GpuBufferId, _: GpuBufferId, _: GpuKernelParameters) -> Result<GpuSubmission, GpuError> {
            Err(GpuError::Backend("unused dispatch".into()))
        }
        fn synchronize(&self, _: GpuSubmission) -> Result<(), GpuError> {
            Err(GpuError::Backend("queue must own completion".into()))
        }
    }

    #[derive(Default)]
    struct MockCompletion {
        completed: Mutex<BTreeMap<u64, bool>>,
        fail_sequence: Mutex<Option<u64>>,
        polls: Mutex<Vec<u64>>,
    }

    impl MockCompletion {
        fn complete(&self, sequence: u64) {
            self.completed.lock().unwrap().insert(sequence, true);
        }
        fn fail_once(&self, sequence: u64) {
            *self.fail_sequence.lock().unwrap() = Some(sequence);
        }
    }

    impl GpuCompletionProvider for MockCompletion {
        fn is_complete(&self, submission: GpuSubmission) -> Result<bool, GpuError> {
            self.polls.lock().unwrap().push(submission.sequence);
            let mut failure = self.fail_sequence.lock().unwrap();
            if *failure == Some(submission.sequence) {
                *failure = None;
                return Err(GpuError::Backend("injected poll failure".into()));
            }
            Ok(self.completed.lock().unwrap().get(&submission.sequence).copied().unwrap_or(false))
        }
    }

    fn resident(backend: Arc<MockBackend>) -> GpuResidentAllocation {
        let layout = GpuBufferLayout::tight(1, 1, GpuPixelFormat::Rgba32Float).unwrap();
        let descriptor = backend.allocate(layout).unwrap();
        GpuResidentAllocation::new(backend, descriptor)
    }

    #[test]
    fn queue_retains_resource_until_submission_completes() {
        let backend = Arc::new(MockBackend { releases: AtomicUsize::new(0) });
        let queue = GpuRetirementQueue::new();
        let completion = MockCompletion::default();
        let allocation = resident(backend.clone());
        allocation.record_submission(GpuSubmission { sequence: 10 }).unwrap();

        let ticket = queue.enqueue(allocation).unwrap();
        assert_eq!(queue.pending_count().unwrap(), 1);
        assert_eq!(queue.poll(&completion).unwrap().pending_allocations, 1);
        assert_eq!(backend.releases.load(Ordering::SeqCst), 0);
        completion.complete(10);
        assert_eq!(queue.poll(&completion).unwrap().completed_allocations, 1);
        assert!(queue.is_complete(ticket).unwrap());
        assert_eq!(backend.releases.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn poll_error_keeps_ownership_and_can_retry() {
        let backend = Arc::new(MockBackend { releases: AtomicUsize::new(0) });
        let queue = GpuRetirementQueue::new();
        let completion = MockCompletion::default();
        let allocation = resident(backend.clone());
        allocation.record_submission(GpuSubmission { sequence: 11 }).unwrap();

        let ticket = queue.enqueue(allocation).unwrap();
        completion.fail_once(11);
        assert!(queue.poll(&completion).is_err());
        assert!(!queue.is_complete(ticket).unwrap());
        assert_eq!(queue.pending_count().unwrap(), 1);
        assert_eq!(backend.releases.load(Ordering::SeqCst), 0);

        completion.complete(11);
        assert_eq!(queue.poll(&completion).unwrap().completed_allocations, 1);
        assert!(queue.is_complete(ticket).unwrap());
        assert_eq!(backend.releases.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn idle_allocation_is_released_without_backend_synchronize() {
        let backend = Arc::new(MockBackend { releases: AtomicUsize::new(0) });
        let queue = GpuRetirementQueue::new();
        let allocation = resident(backend.clone());
        let ticket = queue.enqueue(allocation).unwrap();
        assert_eq!(queue.poll(&MockCompletion::default()).unwrap().completed_allocations, 1);
        assert!(queue.is_complete(ticket).unwrap());
        assert_eq!(backend.releases.load(Ordering::SeqCst), 1);
    }
}
