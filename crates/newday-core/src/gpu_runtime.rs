//! Runtime coordination primitives for GPU device-generation replacement.
//!
//! The coordinator serializes installation, not backend creation. Callers may
//! create candidate devices concurrently, then submit them with a request ticket.
//! A candidate whose ticket is older than the most recently issued request is
//! discarded without invalidating the active generation.

use std::sync::{Arc, Mutex};

use crate::gpu_retirement::{GpuDeviceLifecycle, GpuDeviceLifecycleError, GpuDeviceOwner};
use crate::gpu::{GpuBackend, GpuError};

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
