//! Checked RAII accounting for resident GPU allocations.
//!
//! Reserve before native allocation, resize to the backend-reported physical size,
//! and retain the reservation until native release has succeeded.
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuMemoryBudgetError {
    LockPoisoned,
    CapacityExceeded { requested: u64, available: u64 },
    SizeOverflow,
}

impl std::fmt::Display for GpuMemoryBudgetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::LockPoisoned => f.write_str("GPU memory budget lock is poisoned"),
            Self::CapacityExceeded {
                requested,
                available,
            } => write!(
                f,
                "GPU memory budget exceeded: requested {requested} bytes, {available} available"
            ),
            Self::SizeOverflow => f.write_str("GPU memory budget accounting overflow"),
        }
    }
}

impl std::error::Error for GpuMemoryBudgetError {}

#[derive(Debug, Default)]
struct State {
    used: u64,
}

#[derive(Debug)]
struct Inner {
    limit: u64,
    state: Mutex<State>,
}

/// Thread-safe hard ceiling for GPU memory reservations.
#[derive(Debug, Clone)]
pub struct GpuMemoryBudget {
    inner: Arc<Inner>,
}

impl GpuMemoryBudget {
    pub fn new(limit_bytes: u64) -> Self {
        Self {
            inner: Arc::new(Inner {
                limit: limit_bytes,
                state: Mutex::new(State::default()),
            }),
        }
    }

    pub fn limit_bytes(&self) -> u64 {
        self.inner.limit
    }

    pub fn used_bytes(&self) -> Result<u64, GpuMemoryBudgetError> {
        self.inner
            .state
            .lock()
            .map(|state| state.used)
            .map_err(|_| GpuMemoryBudgetError::LockPoisoned)
    }

    pub fn available_bytes(&self) -> Result<u64, GpuMemoryBudgetError> {
        self.used_bytes().map(|used| self.inner.limit - used)
    }

    /// Reserve capacity before asking the backend to create native memory.
    pub fn reserve(&self, bytes: u64) -> Result<GpuMemoryReservation, GpuMemoryBudgetError> {
        let mut state = self
            .inner
            .state
            .lock()
            .map_err(|_| GpuMemoryBudgetError::LockPoisoned)?;
        let next = state
            .used
            .checked_add(bytes)
            .ok_or(GpuMemoryBudgetError::SizeOverflow)?;
        if next > self.inner.limit {
            return Err(GpuMemoryBudgetError::CapacityExceeded {
                requested: bytes,
                available: self.inner.limit - state.used,
            });
        }
        state.used = next;
        Ok(GpuMemoryReservation {
            inner: Arc::clone(&self.inner),
            bytes,
        })
    }
}

/// Non-cloneable charge; keep it alive through asynchronous retirement.
#[derive(Debug)]
pub struct GpuMemoryReservation {
    inner: Arc<Inner>,
    bytes: u64,
}

impl GpuMemoryReservation {
    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    /// Reconcile an estimate with backend-reported physical size. Failed growth is atomic.
    pub fn resize(&mut self, new_bytes: u64) -> Result<(), GpuMemoryBudgetError> {
        let mut state = self
            .inner
            .state
            .lock()
            .map_err(|_| GpuMemoryBudgetError::LockPoisoned)?;
        let base = state
            .used
            .checked_sub(self.bytes)
            .ok_or(GpuMemoryBudgetError::SizeOverflow)?;
        let next = base
            .checked_add(new_bytes)
            .ok_or(GpuMemoryBudgetError::SizeOverflow)?;
        if next > self.inner.limit {
            return Err(GpuMemoryBudgetError::CapacityExceeded {
                requested: new_bytes,
                available: self.inner.limit - base,
            });
        }
        state.used = next;
        self.bytes = new_bytes;
        Ok(())
    }
}

impl Drop for GpuMemoryReservation {
    fn drop(&mut self) {
        // Poisoning leaks the charge rather than permitting unsafe under-accounting.
        if let Ok(mut state) = self.inner.state.lock() {
            if let Some(left) = state.used.checked_sub(self.bytes) {
                state.used = left;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reserve_enforces_limit_and_drop_releases_charge() {
        let budget = GpuMemoryBudget::new(100);
        let reservation = budget.reserve(60).unwrap();
        assert_eq!(budget.used_bytes().unwrap(), 60);
        assert!(matches!(
            budget.reserve(41),
            Err(GpuMemoryBudgetError::CapacityExceeded {
                available: 40,
                ..
            })
        ));
        drop(reservation);
        assert_eq!(budget.used_bytes().unwrap(), 0);
        assert!(budget.reserve(100).is_ok());
    }

    #[test]
    fn resize_is_atomic_on_capacity_failure() {
        let budget = GpuMemoryBudget::new(100);
        let mut reservation = budget.reserve(40).unwrap();
        reservation.resize(70).unwrap();
        assert!(matches!(
            reservation.resize(101),
            Err(GpuMemoryBudgetError::CapacityExceeded { .. })
        ));
        assert_eq!(reservation.bytes(), 70);
        assert_eq!(budget.used_bytes().unwrap(), 70);
        reservation.resize(20).unwrap();
        assert_eq!(budget.used_bytes().unwrap(), 20);
    }

    #[test]
    fn checked_add_rejects_overflow() {
        let budget = GpuMemoryBudget::new(u64::MAX);
        let _reservation = budget.reserve(u64::MAX).unwrap();
        assert_eq!(
            budget.reserve(1).unwrap_err(),
            GpuMemoryBudgetError::SizeOverflow
        );
    }

    #[test]
    fn concurrent_reservations_never_exceed_limit() {
        let budget = GpuMemoryBudget::new(100);
        let threads: Vec<_> = (0..8)
            .map(|_| {
                let budget = budget.clone();
                std::thread::spawn(move || budget.reserve(20).ok())
            })
            .collect();
        let held: Vec<_> = threads
            .into_iter()
            .filter_map(|thread| thread.join().unwrap())
            .collect();
        assert_eq!(held.len(), 5);
        assert_eq!(budget.used_bytes().unwrap(), 100);
    }
}
