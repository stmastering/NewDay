//! Priority-aware CPU work queue for image tiles.
//!
//! Tasks own their captured resources until completion. Cancellation is cooperative:
//! queued work is skipped, while running work must periodically inspect its token.

use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::sync::{mpsc, Arc, Condvar, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum TaskPriority {
    Background,
    Export,
    Interactive,
    Preview,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskError {
    Cancelled,
    Panicked,
    WorkerStopped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchedulerError {
    ZeroWorkers,
    WorkerSpawnFailed,
}

#[derive(Debug, Default)]
struct CancellationState(AtomicBool);

/// A cloneable cooperative cancellation signal for one scheduled task.
#[derive(Debug, Clone, Default)]
pub struct CancellationToken(Arc<CancellationState>);

impl CancellationToken {
    pub fn is_cancelled(&self) -> bool {
        self.0 .0.load(AtomicOrdering::Acquire)
    }

    /// Returns true only for the call that first requests cancellation.
    pub fn cancel(&self) -> bool {
        !self.0 .0.swap(true, AtomicOrdering::AcqRel)
    }
}

struct QueuedTask {
    priority: TaskPriority,
    sequence: u64,
    token: CancellationToken,
    run: Option<Box<dyn FnOnce() + Send + 'static>>,
}

impl PartialEq for QueuedTask {
    fn eq(&self, other: &Self) -> bool {
        self.priority == other.priority && self.sequence == other.sequence
    }
}
impl Eq for QueuedTask {}
impl PartialOrd for QueuedTask {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for QueuedTask {
    fn cmp(&self, other: &Self) -> Ordering {
        self.priority
            .cmp(&other.priority)
            // BinaryHeap is a max-heap; lower sequence means earlier submission.
            .then_with(|| other.sequence.cmp(&self.sequence))
    }
}

#[derive(Default)]
struct QueueState {
    queue: BinaryHeap<QueuedTask>,
    active: HashMap<u64, CancellationToken>,
    next_sequence: u64,
    shutting_down: bool,
}

struct SharedQueue {
    state: Mutex<QueueState>,
    ready: Condvar,
}

impl SharedQueue {
    fn lock(&self) -> MutexGuard<'_, QueueState> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

fn worker_loop(shared: Arc<SharedQueue>) {
    loop {
        let task = {
            let mut state = shared.lock();
            loop {
                if let Some(task) = state.queue.pop() {
                    // Register before releasing the queue lock so shutdown cannot
                    // miss a task moving from queued to running.
                    state.active.insert(task.sequence, task.token.clone());
                    break Some(task);
                }
                if state.shutting_down {
                    break None;
                }
                state = shared
                    .ready
                    .wait(state)
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
            }
        };

        let Some(mut task) = task else {
            return;
        };
        if !task.token.is_cancelled() {
            if let Some(run) = task.run.take() {
                run();
            }
        }

        // Always unregister, including the path where cancellation arrived
        // immediately after the task was removed from the queue.
        shared.lock().active.remove(&task.sequence);
    }
}

/// Fixed-size CPU worker pool with priority ordering and cooperative cancellation.
///
/// Dropping the pool cancels queued and running tasks, then joins all workers.
/// Running closures must observe their token regularly; otherwise shutdown waits
/// for that closure to return. Captured task resources remain alive until exit.
pub struct CpuScheduler {
    shared: Arc<SharedQueue>,
    workers: Vec<JoinHandle<()>>,
}

impl CpuScheduler {
    pub fn new(worker_count: usize) -> Result<Self, SchedulerError> {
        if worker_count == 0 {
            return Err(SchedulerError::ZeroWorkers);
        }
        let shared = Arc::new(SharedQueue {
            state: Mutex::new(QueueState::default()),
            ready: Condvar::new(),
        });
        let mut workers = Vec::with_capacity(worker_count);
        for index in 0..worker_count {
            let worker_shared = Arc::clone(&shared);
            match thread::Builder::new()
                .name(format!("newday-cpu-{index}"))
                .spawn(move || worker_loop(worker_shared))
            {
                Ok(worker) => workers.push(worker),
                Err(_) => {
                    {
                        let mut state = shared.lock();
                        state.shutting_down = true;
                        for task in state.queue.drain() {
                            task.token.cancel();
                        }
                    }
                    shared.ready.notify_all();
                    for worker in workers {
                        let _ = worker.join();
                    }
                    return Err(SchedulerError::WorkerSpawnFailed);
                }
            }
        }
        Ok(Self { shared, workers })
    }

    /// Submit work. Higher priorities run first; equal priorities are FIFO.
    /// The closure receives a token and should check it between bounded units of work.
    pub fn schedule<T, F>(&self, priority: TaskPriority, work: F) -> JobHandle<T>
    where
        T: Send + 'static,
        F: FnOnce(CancellationToken) -> T + Send + 'static,
    {
        let token = CancellationToken::default();
        let task_token = token.clone();
        let (sender, receiver) = mpsc::sync_channel(1);
        let run = Box::new(move || {
            let outcome = catch_unwind(AssertUnwindSafe(|| work(task_token.clone())));
            let result = match outcome {
                Ok(_) if task_token.is_cancelled() => Err(TaskError::Cancelled),
                Ok(value) => Ok(value),
                Err(_) => Err(TaskError::Panicked),
            };
            let _ = sender.send(result);
        });

        let mut state = self.shared.lock();
        let sequence = state.next_sequence;
        state.next_sequence = state.next_sequence.saturating_add(1);
        state.queue.push(QueuedTask {
            priority,
            sequence,
            token: token.clone(),
            run: Some(run),
        });
        drop(state);
        self.shared.ready.notify_one();

        JobHandle { token, receiver }
    }
}

impl Drop for CpuScheduler {
    fn drop(&mut self) {
        {
            let mut state = self.shared.lock();
            state.shutting_down = true;
            for task in state.queue.drain() {
                task.token.cancel();
            }
            // Running tasks are cooperatively cancelled as part of pool shutdown.
            for token in state.active.values() {
                token.cancel();
            }
        }
        self.shared.ready.notify_all();
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}

/// Completion and cancellation handle for one task.
pub struct JobHandle<T> {
    token: CancellationToken,
    receiver: mpsc::Receiver<Result<T, TaskError>>,
}

impl<T> JobHandle<T> {
    pub fn cancel(&self) -> bool {
        self.token.cancel()
    }

    pub fn cancellation_token(&self) -> CancellationToken {
        self.token.clone()
    }

    pub fn wait(self) -> Result<T, TaskError> {
        self.receiver.recv().unwrap_or_else(|_| {
            if self.token.is_cancelled() {
                Err(TaskError::Cancelled)
            } else {
                Err(TaskError::WorkerStopped)
            }
        })
    }

    pub fn try_wait(&self) -> Result<Option<T>, TaskError> {
        match self.receiver.try_recv() {
            Ok(result) => result.map(Some),
            Err(mpsc::TryRecvError::Empty) => Ok(None),
            Err(mpsc::TryRecvError::Disconnected) => {
                if self.token.is_cancelled() {
                    Err(TaskError::Cancelled)
                } else {
                    Err(TaskError::WorkerStopped)
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::sync::{Arc, Weak};

    #[test]
    fn rejects_zero_workers() {
        assert_eq!(
            CpuScheduler::new(0).err(),
            Some(SchedulerError::ZeroWorkers)
        );
    }

    #[test]
    fn higher_priority_runs_first_and_equal_priority_is_fifo() {
        let scheduler = CpuScheduler::new(1).unwrap();
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let blocker = scheduler.schedule(TaskPriority::Background, move |_| {
            started_tx.send(()).unwrap();
            release_rx.recv().unwrap();
        });
        started_rx.recv().unwrap();

        let (order_tx, order_rx) = mpsc::channel();
        let low_tx = order_tx.clone();
        let low = scheduler.schedule(TaskPriority::Export, move |_| {
            low_tx.send("export").unwrap();
        });
        let first_tx = order_tx.clone();
        let first = scheduler.schedule(TaskPriority::Interactive, move |_| {
            first_tx.send("interactive-1").unwrap();
        });
        let second_tx = order_tx;
        let second = scheduler.schedule(TaskPriority::Interactive, move |_| {
            second_tx.send("interactive-2").unwrap();
        });

        release_tx.send(()).unwrap();
        blocker.wait().unwrap();
        assert_eq!(order_rx.recv().unwrap(), "interactive-1");
        assert_eq!(order_rx.recv().unwrap(), "interactive-2");
        assert_eq!(order_rx.recv().unwrap(), "export");
        low.wait().unwrap();
        first.wait().unwrap();
        second.wait().unwrap();
    }

    #[test]
    fn queued_cancellation_skips_work() {
        let scheduler = CpuScheduler::new(1).unwrap();
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let blocker = scheduler.schedule(TaskPriority::Preview, move |_| {
            started_tx.send(()).unwrap();
            release_rx.recv().unwrap();
        });
        started_rx.recv().unwrap();

        let ran = Arc::new(AtomicBool::new(false));
        let ran_by_task = Arc::clone(&ran);
        let cancelled = scheduler.schedule(TaskPriority::Background, move |_| {
            ran_by_task.store(true, AtomicOrdering::Release);
        });
        assert!(cancelled.cancel());
        release_tx.send(()).unwrap();
        blocker.wait().unwrap();
        assert_eq!(cancelled.wait(), Err(TaskError::Cancelled));
        assert!(!ran.load(AtomicOrdering::Acquire));
    }

    #[test]
    fn running_task_keeps_captured_resources_alive_until_exit() {
        let scheduler = CpuScheduler::new(1).unwrap();
        let resource = Arc::new(String::from("tile input"));
        let weak: Weak<String> = Arc::downgrade(&resource);
        let captured = Arc::clone(&resource);
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let job = scheduler.schedule(TaskPriority::Interactive, move |token| {
            started_tx.send(()).unwrap();
            release_rx.recv().unwrap();
            assert!(token.is_cancelled());
            captured.len()
        });
        started_rx.recv().unwrap();
        drop(resource);
        assert!(weak.upgrade().is_some());
        assert!(job.cancel());
        assert!(weak.upgrade().is_some());

        release_tx.send(()).unwrap();
        assert_eq!(job.wait(), Err(TaskError::Cancelled));
        assert!(weak.upgrade().is_none());
    }

    #[test]
    fn dropping_scheduler_cancels_running_tasks_before_joining_workers() {
        let scheduler = CpuScheduler::new(1).unwrap();
        let (started_tx, started_rx) = mpsc::channel();
        let job = scheduler.schedule(TaskPriority::Interactive, move |token| {
            started_tx.send(()).unwrap();
            while !token.is_cancelled() {
                thread::yield_now();
            }
            42
        });
        started_rx.recv().unwrap();

        // Dropping the pool requests cancellation; the worker exits once the
        // bounded/cooperative task observes its token and returns.
        drop(scheduler);
        assert_eq!(job.wait(), Err(TaskError::Cancelled));
    }

    #[test]
    fn task_panics_are_reported_without_killing_the_worker() {
        let scheduler = CpuScheduler::new(1).unwrap();
        let panicked = scheduler.schedule(TaskPriority::Interactive, |_| {
            panic!("test task panic");
        });
        assert_eq!(panicked.wait(), Err(TaskError::Panicked));
        let next = scheduler.schedule(TaskPriority::Background, |_| 42);
        assert_eq!(next.wait(), Ok(42));
    }

    #[test]
    fn cancellation_token_is_cooperative_and_idempotent() {
        let token = CancellationToken::default();
        assert!(!token.is_cancelled());
        assert!(token.cancel());
        assert!(!token.cancel());
        assert!(token.is_cancelled());
    }
}
