//! Application-facing coordination of GPU generations and their render executors.
//!
//! Each published generation contains a matching device owner and a fresh
//! GPU linear-chain executor (including a generation-scoped cache and retirement
//! queue). A recreation attempt must reserve a ticket before backend creation;
//! stale async completions cannot publish after a newer request begins.

use std::sync::{Arc, Mutex};

use crate::{
    gpu::GpuBackend,
    gpu_retirement::{
        GpuDeviceGeneration, GpuDeviceLifecycle, GpuDeviceLifecycleError,
        GpuDeviceOwner, GpuDeviceRecreationTicket,
    },
    graph_executor::GpuLinearChainExecutor,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GpuRenderRuntimePhase {
    Unavailable,
    Ready,
    Recovering {
        request_id: u64,
        previous_generation: Option<GpuDeviceGeneration>,
    },
    RecoveryFailed {
        request_id: u64,
        previous_generation: Option<GpuDeviceGeneration>,
        error: GpuDeviceLifecycleError,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuRenderRuntimeStatus {
    pub phase: GpuRenderRuntimePhase,
    pub active_generation: Option<GpuDeviceGeneration>,
    pub active_device_valid: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GpuRenderRuntimeError {
    Lifecycle(GpuDeviceLifecycleError),
    LockPoisoned,
}

impl std::fmt::Display for GpuRenderRuntimeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{self:?}")
    }
}

impl std::error::Error for GpuRenderRuntimeError {}

/// One immutable publication unit for a single native device generation.
///
/// Consumers retain this Arc for the duration of a render operation. When a
/// replacement is installed, new requests receive a different generation;
/// in-flight consumers can finish or cancel against this old snapshot safely.
pub struct GpuRenderGeneration {
    owner: Arc<GpuDeviceOwner>,
    executor: Arc<GpuLinearChainExecutor>,
}

impl GpuRenderGeneration {
    fn new(owner: Arc<GpuDeviceOwner>, cache_capacity_bytes: u64) -> Self {
        let executor = Arc::new(GpuLinearChainExecutor::with_shared_device(
            Arc::clone(&owner),
            cache_capacity_bytes,
        ));
        Self { owner, executor }
    }

    pub fn generation(&self) -> GpuDeviceGeneration {
        self.owner.generation()
    }

    pub fn is_valid(&self) -> bool {
        self.owner.is_valid()
    }

    pub fn owner(&self) -> Arc<GpuDeviceOwner> {
        Arc::clone(&self.owner)
    }

    pub fn executor(&self) -> Arc<GpuLinearChainExecutor> {
        Arc::clone(&self.executor)
    }
}

struct RuntimeState {
    latest_ticket: Option<GpuDeviceRecreationTicket>,
    active: Option<Arc<GpuRenderGeneration>>,
    phase: GpuRenderRuntimePhase,
}

/// Coordinates device recreation and generation-bound render state.
///
/// Backend creation occurs outside the runtime lock. The ticket reserved before
/// the async request is checked again when publishing, so an older request that
/// completes late cannot overwrite a more recently requested device.
pub struct GpuRenderRuntime {
    lifecycle: GpuDeviceLifecycle,
    state: Mutex<RuntimeState>,
    cache_capacity_bytes: u64,
}

impl GpuRenderRuntime {
    pub fn new(allocation_budget_bytes: u64, cache_capacity_bytes: u64) -> Self {
        Self {
            lifecycle: GpuDeviceLifecycle::new(allocation_budget_bytes),
            state: Mutex::new(RuntimeState {
                latest_ticket: None,
                active: None,
                phase: GpuRenderRuntimePhase::Unavailable,
            }),
            cache_capacity_bytes,
        }
    }

    /// Begin a new recreation attempt before starting async adapter/device work.
    /// Calling this supersedes any earlier in-flight request.
    pub fn begin_recreation(
        &self,
    ) -> Result<GpuDeviceRecreationTicket, GpuRenderRuntimeError> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| GpuRenderRuntimeError::LockPoisoned)?;
        let ticket = self
            .lifecycle
            .begin_recreation()
            .map_err(GpuRenderRuntimeError::Lifecycle)?;
        let previous_generation = state.active.as_ref().map(|active| active.generation());
        state.latest_ticket = Some(ticket);
        state.phase = GpuRenderRuntimePhase::Recovering {
            request_id: ticket.request_id(),
            previous_generation,
        };
        Ok(ticket)
    }

    /// Publish an already-created backend if its request ticket is still current.
    ///
    /// The new owner and executor/cache are constructed as one generation-bound
    /// snapshot. Previous snapshots remain alive for any in-flight callers.
    pub fn install_backend(
        &self,
        ticket: GpuDeviceRecreationTicket,
        backend: Arc<dyn GpuBackend>,
    ) -> Result<Arc<GpuRenderGeneration>, GpuRenderRuntimeError> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| GpuRenderRuntimeError::LockPoisoned)?;
        let owner = self
            .lifecycle
            .install_backend(ticket, backend)
            .map_err(GpuRenderRuntimeError::Lifecycle)?;
        let generation = Arc::new(GpuRenderGeneration::new(
            owner,
            self.cache_capacity_bytes,
        ));
        state.active = Some(Arc::clone(&generation));
        state.latest_ticket = None;
        state.phase = GpuRenderRuntimePhase::Ready;
        Ok(generation)
    }

    /// Record a backend creation failure only when it belongs to the newest request.
    ///
    /// The previous generation is retained as-is. It may still be usable (for
    /// example, when a manual adapter switch fails); callers must inspect validity.
    /// Returns false for a stale failure that has already been superseded.
    pub fn fail_recreation(
        &self,
        ticket: GpuDeviceRecreationTicket,
        error: GpuDeviceLifecycleError,
    ) -> Result<bool, GpuRenderRuntimeError> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| GpuRenderRuntimeError::LockPoisoned)?;
        if state.latest_ticket != Some(ticket) {
            return Ok(false);
        }
        if !self
            .lifecycle
            .cancel_recreation(ticket)
            .map_err(GpuRenderRuntimeError::Lifecycle)?
        {
            return Ok(false);
        }
        let previous_generation = state.active.as_ref().map(|active| active.generation());
        state.latest_ticket = None;
        state.phase = GpuRenderRuntimePhase::RecoveryFailed {
            request_id: ticket.request_id(),
            previous_generation,
            error,
        };
        Ok(true)
    }

    /// Current render generation, only when its device still admits work.
    pub fn active_generation(
        &self,
    ) -> Result<Option<Arc<GpuRenderGeneration>>, GpuRenderRuntimeError> {
        let state = self
            .state
            .lock()
            .map_err(|_| GpuRenderRuntimeError::LockPoisoned)?;
        Ok(state.active.as_ref().and_then(|active| {
            active.is_valid().then(|| Arc::clone(active))
        }))
    }

    pub fn status(&self) -> Result<GpuRenderRuntimeStatus, GpuRenderRuntimeError> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| GpuRenderRuntimeError::LockPoisoned)?;
        let active_generation = state.active.as_ref().map(|active| active.generation());
        let active_device_valid = state
            .active
            .as_ref()
            .is_some_and(|active| active.is_valid());
        if matches!(&state.phase, GpuRenderRuntimePhase::Ready) && !active_device_valid {
            state.phase = GpuRenderRuntimePhase::Unavailable;
        }
        Ok(GpuRenderRuntimeStatus {
            phase: state.phase.clone(),
            active_generation,
            active_device_valid,
        })
    }

    pub fn poll_retired_generations(&self) -> Result<usize, GpuRenderRuntimeError> {
        self.lifecycle
            .poll_retired_generations()
            .map_err(GpuRenderRuntimeError::Lifecycle)
    }

    pub fn retired_generation_count(&self) -> Result<usize, GpuRenderRuntimeError> {
        self.lifecycle
            .retired_generation_count()
            .map_err(GpuRenderRuntimeError::Lifecycle)
    }

    /// Request and install a fresh wgpu backend asynchronously.
    ///
    /// The ticket is reserved before awaiting adapter/device creation, preventing
    /// late completions from older requests from replacing newer devices.
    #[cfg(feature = "gpu-wgpu")]
    pub async fn request_wgpu_device_async(
        &self,
        force_fallback_adapter: bool,
    ) -> Result<Arc<GpuRenderGeneration>, GpuRenderRuntimeError> {
        let ticket = self.begin_recreation()?;
        let backend = match crate::gpu_wgpu::WgpuBackend::request_async(force_fallback_adapter).await
        {
            Ok(backend) => backend,
            Err(error) => {
                let lifecycle_error = GpuDeviceLifecycleError::Backend(error);
                let recorded = self.fail_recreation(ticket, lifecycle_error.clone())?;
                if !recorded {
                    let latest_request_id = self
                        .lifecycle
                        .latest_request_id()
                        .map_err(GpuRenderRuntimeError::Lifecycle)?;
                    return Err(GpuRenderRuntimeError::Lifecycle(
                        GpuDeviceLifecycleError::SupersededRequest {
                            request_id: ticket.request_id(),
                            latest_request_id,
                        },
                    ));
                }
                return Err(GpuRenderRuntimeError::Lifecycle(lifecycle_error));
            }
        };
        let backend: Arc<dyn GpuBackend> = backend;
        self.install_backend(ticket, backend)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::{
        AdapterId, GpuBufferDescriptor, GpuBufferId, GpuBufferLayout, GpuCapabilities,
        GpuError, GpuKernelParameters, GpuReadback, GpuSubmission,
    };
    use std::sync::atomic::{AtomicU64, Ordering};

    struct MockBackend {
        adapter: AdapterId,
        next: AtomicU64,
    }

    impl MockBackend {
        fn new(adapter: u64) -> Arc<Self> {
            Arc::new(Self {
                adapter: AdapterId(adapter),
                next: AtomicU64::new(1),
            })
        }
    }

    impl GpuBackend for MockBackend {
        fn adapter_id(&self) -> AdapterId {
            self.adapter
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
                id: GpuBufferId(self.next.fetch_add(1, Ordering::SeqCst)),
                adapter: self.adapter,
                layout,
                allocation_bytes: layout.byte_len()?,
            })
        }

        fn release(&self, _: GpuBufferId) -> Result<(), GpuError> {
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

        fn synchronize(&self, _: GpuSubmission) -> Result<(), GpuError> {
            Ok(())
        }
    }

    fn trait_backend(adapter: u64) -> Arc<dyn GpuBackend> {
        MockBackend::new(adapter)
    }

    #[test]
    fn newer_recreation_request_wins_when_older_backend_finishes_late() {
        let runtime = GpuRenderRuntime::new(1024 * 1024, 1024);
        let first = runtime.begin_recreation().unwrap();
        let second = runtime.begin_recreation().unwrap();

        let new_generation = runtime.install_backend(second, trait_backend(2)).unwrap();
        let stale = runtime.install_backend(first, trait_backend(1));
        assert!(matches!(
            stale,
            Err(GpuRenderRuntimeError::Lifecycle(
                GpuDeviceLifecycleError::SupersededRequest { .. }
            ))
        ));

        let active = runtime.active_generation().unwrap().unwrap();
        assert_eq!(active.generation(), new_generation.generation());
        assert_eq!(active.owner().adapter_id(), AdapterId(2));
        assert_eq!(active.executor().device_generation(), active.generation());
        assert!(active.executor().device_is_valid());
        assert_eq!(runtime.retired_generation_count().unwrap(), 0);
        assert_eq!(runtime.status().unwrap().phase, GpuRenderRuntimePhase::Ready);
    }

    #[test]
    fn recreation_publishes_a_new_executor_and_invalidates_old_generation() {
        let runtime = GpuRenderRuntime::new(1024 * 1024, 4096);
        let first_ticket = runtime.begin_recreation().unwrap();
        let first = runtime
            .install_backend(first_ticket, trait_backend(10))
            .unwrap();

        let second_ticket = runtime.begin_recreation().unwrap();
        let second = runtime
            .install_backend(second_ticket, trait_backend(11))
            .unwrap();

        assert_ne!(first.generation(), second.generation());
        assert!(!first.is_valid());
        assert!(!first.executor().device_is_valid());
        assert!(second.is_valid());
        assert!(second.executor().device_is_valid());
        assert_eq!(runtime.retired_generation_count().unwrap(), 1);
    }

    #[test]
    fn failed_recreation_preserves_previous_generation_and_records_failure() {
        let runtime = GpuRenderRuntime::new(1024 * 1024, 4096);
        let first_ticket = runtime.begin_recreation().unwrap();
        let first = runtime
            .install_backend(first_ticket, trait_backend(20))
            .unwrap();

        let failed_ticket = runtime.begin_recreation().unwrap();
        assert!(runtime
            .fail_recreation(
                failed_ticket,
                GpuDeviceLifecycleError::Backend(GpuError::AdapterUnavailable),
            )
            .unwrap());

        let active = runtime.active_generation().unwrap().unwrap();
        assert_eq!(active.generation(), first.generation());
        assert!(active.is_valid());
        assert!(matches!(
            runtime.status().unwrap().phase,
            GpuRenderRuntimePhase::RecoveryFailed { .. }
        ));
    }

    #[test]
    fn completed_runtime_ticket_cannot_be_published_twice() {
        let runtime = GpuRenderRuntime::new(1024 * 1024, 4096);
        let ticket = runtime.begin_recreation().unwrap();
        runtime.install_backend(ticket, trait_backend(40)).unwrap();
        let duplicate = runtime.install_backend(ticket, trait_backend(41));
        assert!(matches!(
            duplicate,
            Err(GpuRenderRuntimeError::Lifecycle(
                GpuDeviceLifecycleError::RequestAlreadyCompleted { .. }
            ))
        ));
        assert_eq!(
            runtime.active_generation().unwrap().unwrap().owner().adapter_id(),
            AdapterId(40)
        );
    }

    #[test]
    fn failed_runtime_ticket_cannot_be_published_later() {
        let runtime = GpuRenderRuntime::new(1024 * 1024, 4096);
        let ticket = runtime.begin_recreation().unwrap();
        assert!(runtime
            .fail_recreation(
                ticket,
                GpuDeviceLifecycleError::Backend(GpuError::AdapterUnavailable),
            )
            .unwrap());
        let late = runtime.install_backend(ticket, trait_backend(42));
        assert!(matches!(
            late,
            Err(GpuRenderRuntimeError::Lifecycle(
                GpuDeviceLifecycleError::RequestAlreadyCompleted { .. }
            ))
        ));
        assert!(runtime.active_generation().unwrap().is_none());
    }

    #[test]
    fn stale_failure_cannot_override_a_newer_success() {
        let runtime = GpuRenderRuntime::new(1024 * 1024, 4096);
        let stale_ticket = runtime.begin_recreation().unwrap();
        let latest_ticket = runtime.begin_recreation().unwrap();
        runtime
            .install_backend(latest_ticket, trait_backend(30))
            .unwrap();

        assert!(!runtime
            .fail_recreation(
                stale_ticket,
                GpuDeviceLifecycleError::Backend(GpuError::AdapterUnavailable),
            )
            .unwrap());
        assert_eq!(runtime.status().unwrap().phase, GpuRenderRuntimePhase::Ready);
    }
}
