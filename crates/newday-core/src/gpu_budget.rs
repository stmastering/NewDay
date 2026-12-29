//! Checked RAII accounting for GPU memory reservations.
//!
//! Acquire a reservation before native allocation, resize it to the backend's
//! physical allocation size, and keep it alive until that allocation is released.
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuMemoryBudgetError {
    LockPoisoned,
    CapacityExceeded { requested: u64, available: u64 },
    SizeOverflow,
}

impl std::fmt::Display for GpuMemoryBudgetError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{self:?}")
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

/// Thread-safe hard ceiling for one GPU device generation.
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

/// Non-cloneable charge. It may be deliberately quarantined when native release
/// is ambiguous; in that case it must not be dropped while the charge is live.
#[derive(Debug)]
pub struct GpuMemoryReservation {
    inner: Arc<Inner>,
    bytes: u64,
}

impl GpuMemoryReservation {
    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    /// Release the accounting charge after the native allocation is known to be gone.
    pub fn release(self) {}

    /// Atomically reconcile the estimated reservation with physical allocation bytes.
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
        // If the mutex is poisoned, retain the charge rather than under-account.
        if let Ok(mut state) = self.inner.state.lock() {
            if let Some(remaining) = state.used.checked_sub(self.bytes) {
                state.used = remaining;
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
            Err(GpuMemoryBudgetError::CapacityExceeded { available: 40, .. })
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
