//! Runtime coordination primitives for GPU device-generation replacement.
//!
//! The coordinator serializes installation, not backend creation. Callers may
//! create candidate devices concurrently, then submit them with a request ticket.
//! A candidate whose ticket is older than the most recently issued request is
//! discarded without invalidating the active generation.

use std::sync::{Arc, Mutex};

use crate::gpu::{GpuBackend, GpuError};
use crate::gpu_retirement::{GpuDeviceLifecycle, GpuDeviceLifecycleError, GpuDeviceOwner};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GpuRecreationRequest(u64);

impl GpuRecreationRequest {
    pub fn sequence(self) -> u64 {
        self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GpuRuntimeCoordinatorError {
    LockPoisoned,
    RequestSequenceExhausted,
    Lifecycle(GpuDeviceLifecycleError),
    StaleRequest { request: u64, latest: u64 },
}

impl std::fmt::Display for GpuRuntimeCoordinatorError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{self:?}")
    }
}

impl std::error::Error for GpuRuntimeCoordinatorError {}

struct CoordinatorState {
    latest_issued: u64,
    latest_installed: u64,
}

/// Prevents an older asynchronous device request from overwriting a newer one.
///
/// Backend creation happens outside the coordinator lock. Installation is checked
/// against the latest issued ticket while holding the same lock used to issue new
/// tickets, so a request that became obsolete while awaiting wgpu is rejected.
/// The lifecycle controller remains the sole owner-generation authority.
pub struct GpuRuntimeCoordinator {
    lifecycle: Arc<GpuDeviceLifecycle>,
    state: Mutex<CoordinatorState>,
}

impl GpuRuntimeCoordinator {
    pub fn new(lifecycle: Arc<GpuDeviceLifecycle>) -> Self {
        Self {
            lifecycle,
            state: Mutex::new(CoordinatorState {
                latest_issued: 0,
                latest_installed: 0,
            }),
        }
    }

    /// Issue a monotonically increasing request ticket before starting async work.
    pub fn begin_recreation(&self) -> Result<GpuRecreationRequest, GpuRuntimeCoordinatorError> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| GpuRuntimeCoordinatorError::LockPoisoned)?;
        let next = state
            .latest_issued
            .checked_add(1)
            .ok_or(GpuRuntimeCoordinatorError::RequestSequenceExhausted)?;
        state.latest_issued = next;
        Ok(GpuRecreationRequest(next))
    }

    /// Install a fully created backend only if this request is still the newest.
    /// A stale candidate is dropped and cannot invalidate the active generation.
    pub fn install_backend(
        &self,
        request: GpuRecreationRequest,
        backend: Arc<dyn GpuBackend>,
    ) -> Result<Arc<GpuDeviceOwner>, GpuRuntimeCoordinatorError> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| GpuRuntimeCoordinatorError::LockPoisoned)?;
        if request.0 != state.latest_issued {
            return Err(GpuRuntimeCoordinatorError::StaleRequest {
                request: request.0,
                latest: state.latest_issued,
            });
        }
        let owner = self
            .lifecycle
            .create_or_recreate(|| Ok(backend))
            .map_err(GpuRuntimeCoordinatorError::Lifecycle)?;
        state.latest_installed = request.0;
        Ok(owner)
    }

    /// Execute backend creation synchronously through an injected factory.
    /// Async runtimes should perform their await first, then call install_backend.
    pub fn recreate_with<F>(
        &self,
        request: GpuRecreationRequest,
        factory: F,
    ) -> Result<Arc<GpuDeviceOwner>, GpuRuntimeCoordinatorError>
    where
        F: FnOnce() -> Result<Arc<dyn GpuBackend>, GpuError>,
    {
        let backend = factory().map_err(|error| {
            GpuRuntimeCoordinatorError::Lifecycle(GpuDeviceLifecycleError::Backend(error))
        })?;
        self.install_backend(request, backend)
    }

    pub fn active_owner(
        &self,
    ) -> Result<Option<Arc<GpuDeviceOwner>>, GpuRuntimeCoordinatorError> {
        self.lifecycle
            .active_owner()
            .map_err(GpuRuntimeCoordinatorError::Lifecycle)
    }

    pub fn latest_installed_sequence(
        &self,
    ) -> Result<u64, GpuRuntimeCoordinatorError> {
        self.state
            .lock()
            .map(|state| state.latest_installed)
            .map_err(|_| GpuRuntimeCoordinatorError::LockPoisoned)
    }

    pub fn poll_retired_generations(
        &self,
    ) -> Result<usize, GpuRuntimeCoordinatorError> {
        self.lifecycle
            .poll_retired_generations()
            .map_err(GpuRuntimeCoordinatorError::Lifecycle)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use crate::gpu::{
        AdapterId, GpuBufferDescriptor, GpuBufferId, GpuBufferLayout, GpuCapabilities,
        GpuKernelParameters, GpuReadback, GpuSubmission,
    };

    struct MockBackend {
        id: u64,
        releases: AtomicUsize,
    }

    impl MockBackend {
        fn new(id: u64) -> Self {
            Self { id, releases: AtomicUsize::new(0) }
        }
    }

    impl GpuBackend for MockBackend {
        fn adapter_id(&self) -> AdapterId { AdapterId(self.id) }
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
                id: GpuBufferId(self.id),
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
        fn synchronize(&self, _: GpuSubmission) -> Result<(), GpuError> { Ok(()) }
    }

    fn backend(id: u64) -> Arc<dyn GpuBackend> {
        Arc::new(MockBackend::new(id))
    }

    #[test]
    fn newer_request_prevents_older_candidate_from_replacing_active_generation() {
        let lifecycle = Arc::new(GpuDeviceLifecycle::new(1024));
        let runtime = GpuRuntimeCoordinator::new(Arc::clone(&lifecycle));
        let initial_request = runtime.begin_recreation().unwrap();
        let initial = runtime.install_backend(initial_request, backend(1)).unwrap();
        let initial_generation = initial.generation();

        let older = runtime.begin_recreation().unwrap();
        let newer = runtime.begin_recreation().unwrap();
        let installed = runtime.install_backend(newer, backend(3)).unwrap();
        let current_generation = installed.generation();

        assert_ne!(initial_generation, current_generation);
        assert!(matches!(
            runtime.install_backend(older, backend(2)),
            Err(GpuRuntimeCoordinatorError::StaleRequest {
                request,
                latest
            }) if request == older.sequence() && latest == newer.sequence()
        ));
        let active = runtime.active_owner().unwrap().unwrap();
        assert_eq!(active.generation(), current_generation);
        assert!(active.is_valid());
        assert_eq!(runtime.latest_installed_sequence().unwrap(), newer.sequence());
        assert_eq!(lifecycle.recreation_count().unwrap(), 1);
    }

    #[test]
    fn failed_factory_does_not_replace_active_owner_and_latest_request_is_still_authoritative() {
        let lifecycle = Arc::new(GpuDeviceLifecycle::new(1024));
        let runtime = GpuRuntimeCoordinator::new(lifecycle);
        let first = runtime.begin_recreation().unwrap();
        let owner = runtime.install_backend(first, backend(1)).unwrap();
        let generation = owner.generation();

        let second = runtime.begin_recreation().unwrap();
        assert!(matches!(
            runtime.recreate_with(second, || Err(GpuError::AdapterUnavailable)),
            Err(GpuRuntimeCoordinatorError::Lifecycle(
                GpuDeviceLifecycleError::Backend(GpuError::AdapterUnavailable)
            ))
        ));
        assert_eq!(runtime.active_owner().unwrap().unwrap().generation(), generation);
        assert_eq!(runtime.latest_installed_sequence().unwrap(), first.sequence());

        let stale = runtime.install_backend(first, backend(3)).unwrap_err();
        assert_eq!(
            stale,
            GpuRuntimeCoordinatorError::StaleRequest {
                request: first.sequence(),
                latest: second.sequence(),
            }
        );
    }

    #[test]
    fn recreation_factory_is_called_once_for_the_current_request() {
        let runtime = GpuRuntimeCoordinator::new(Arc::new(GpuDeviceLifecycle::new(1024)));
        let ticket = runtime.begin_recreation().unwrap();
        let calls = AtomicUsize::new(0);
        let owner = runtime.recreate_with(ticket, || {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(backend(9))
        }).unwrap();
        assert!(owner.is_valid());
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }
}
