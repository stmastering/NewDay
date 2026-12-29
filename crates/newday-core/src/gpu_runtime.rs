//! Runtime coordination primitives for GPU device-generation replacement.
//!
//! Callers issue a ticket before starting asynchronous adapter/device creation.
//! Backend creation stays outside the coordinator lock; a completed candidate is
//! installed only while its ticket is still the newest issued request.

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

#[derive(Default)]
struct CoordinatorState {
    latest_issued: u64,
    latest_installed: u64,
}

/// Prevents out-of-order asynchronous device requests from replacing a newer
/// active GPU generation.
///
/// The coordinator does not create devices and does not own graph/cache state.
/// The caller should call `begin_recreation` before awaiting backend creation,
/// then pass the completed backend to `install_backend`. Ticket issuance and
/// installation share one lock, so a late candidate is rejected if a newer
/// request was issued while it was being created.
pub struct GpuRuntimeCoordinator {
    lifecycle: Arc<GpuDeviceLifecycle>,
    state: Mutex<CoordinatorState>,
}

impl GpuRuntimeCoordinator {
    pub fn new(lifecycle: Arc<GpuDeviceLifecycle>) -> Self {
        Self {
            lifecycle,
            state: Mutex::new(CoordinatorState::default()),
        }
    }

    /// Issue a monotonically increasing ticket before starting async work.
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

    /// Install a fully created backend only if its request is still the newest.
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

    /// Synchronous factory convenience for tests and non-async callers.
    ///
    /// UI/runtime code should create the backend asynchronously first, then call
    /// `install_backend` so no device creation occurs while holding the lock.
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

    pub fn active_owner(&self) -> Result<Option<Arc<GpuDeviceOwner>>, GpuRuntimeCoordinatorError> {
        self.lifecycle
            .active_owner()
            .map_err(GpuRuntimeCoordinatorError::Lifecycle)
    }

    /// Return the newest issued request, including one still being created.
    pub fn latest_issued_sequence(&self) -> Result<u64, GpuRuntimeCoordinatorError> {
        self.state
            .lock()
            .map(|state| state.latest_issued)
            .map_err(|_| GpuRuntimeCoordinatorError::LockPoisoned)
    }

    pub fn latest_installed_sequence(&self) -> Result<u64, GpuRuntimeCoordinatorError> {
        self.state
            .lock()
            .map(|state| state.latest_installed)
            .map_err(|_| GpuRuntimeCoordinatorError::LockPoisoned)
    }

    pub fn poll_retired_generations(&self) -> Result<usize, GpuRuntimeCoordinatorError> {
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
            Self {
                id,
                releases: AtomicUsize::new(0),
            }
        }
    }

    impl GpuBackend for MockBackend {
        fn adapter_id(&self) -> AdapterId {
            AdapterId(self.id)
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

    fn backend(id: u64) -> Arc<dyn GpuBackend> {
        Arc::new(MockBackend::new(id))
    }

    #[test]
    fn newer_request_rejects_late_older_candidate() {
        let lifecycle = Arc::new(GpuDeviceLifecycle::new(1024));
        let runtime = GpuRuntimeCoordinator::new(Arc::clone(&lifecycle));

        let first = runtime.begin_recreation().unwrap();
        let initial = runtime.install_backend(first, backend(1)).unwrap();
        let initial_generation = initial.generation();

        let older = runtime.begin_recreation().unwrap();
        let newer = runtime.begin_recreation().unwrap();
        assert_eq!(runtime.latest_issued_sequence().unwrap(), newer.sequence());
        let installed = runtime.install_backend(newer, backend(3)).unwrap();
        let current_generation = installed.generation();

        assert_ne!(initial_generation, current_generation);
        assert!(matches!(
            runtime.install_backend(older, backend(2)),
            Err(GpuRuntimeCoordinatorError::StaleRequest { request, latest })
                if request == older.sequence() && latest == newer.sequence()
        ));

        let active = runtime.active_owner().unwrap().unwrap();
        assert_eq!(active.generation(), current_generation);
        assert!(active.is_valid());
        assert_eq!(
            runtime.latest_installed_sequence().unwrap(),
            newer.sequence()
        );
        assert_eq!(lifecycle.recreation_count().unwrap(), 1);
    }

    #[test]
    fn failed_factory_preserves_active_owner_and_invalidates_older_ticket() {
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
        assert_eq!(
            runtime.active_owner().unwrap().unwrap().generation(),
            generation
        );
        assert_eq!(runtime.latest_issued_sequence().unwrap(), second.sequence());
        assert_eq!(
            runtime.latest_installed_sequence().unwrap(),
            first.sequence()
        );

        assert!(matches!(
            runtime.install_backend(first, backend(3)),
            Err(GpuRuntimeCoordinatorError::StaleRequest { request, latest })
                if request == first.sequence() && latest == second.sequence()
        ));
    }

    #[test]
    fn current_factory_is_called_once() {
        let runtime = GpuRuntimeCoordinator::new(Arc::new(GpuDeviceLifecycle::new(1024)));
        let ticket = runtime.begin_recreation().unwrap();
        let calls = AtomicUsize::new(0);

        let owner = runtime
            .recreate_with(ticket, || {
                calls.fetch_add(1, Ordering::SeqCst);
                Ok(backend(9))
            })
            .unwrap();

        assert!(owner.is_valid());
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }
}
