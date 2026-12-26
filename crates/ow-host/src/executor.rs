//! Owner: lane H1. A std-only way to wait for a future on the current thread, for wgpu's async calls
//! (`request_adapter`, `request_device`). On the native backends those futures are ready on their first poll; the
//! loop below also handles one that is not, by parking the thread until its waker unparks it.
//!
//! AI-assisted (Claude Code). No third-party executor (pollster) on purpose: the maintainer's approval of
//! 2026-11-16 covers wgpu and winit only.

use std::collections::VecDeque;
use std::fmt;
use std::future::Future;
use std::pin::pin;
use std::sync::{Arc, Condvar, Mutex};
use std::task::{Context, Poll, Wake, Waker};
use std::thread::{self, Thread};
use std::time::{Duration, Instant};

/// Wakes the thread that is blocked in [`block_on`] or [`block_on_timeout`].
struct ThreadWaker(Thread);

impl Wake for ThreadWaker {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.0.unpark();
    }
}

/// Polls `future` on this thread until it is ready. Between polls the thread parks; a spurious unpark only costs one
/// more poll.
pub fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    let waker = Waker::from(Arc::new(ThreadWaker(thread::current())));
    let mut cx = Context::from_waker(&waker);
    loop {
        match future.as_mut().poll(&mut cx) {
            Poll::Ready(value) => return value,
            Poll::Pending => thread::park(),
        }
    }
}

/// Polls `future` on this thread until it is ready or `timeout` elapses.
/// Returns `None` cleanly on timeout instead of parking indefinitely (**UNVERIFIED** host helper).
pub fn block_on_timeout<F: Future>(future: F, timeout: Duration) -> Option<F::Output> {
    let mut future = pin!(future);
    let waker = Waker::from(Arc::new(ThreadWaker(thread::current())));
    let mut cx = Context::from_waker(&waker);
    let deadline = Instant::now().checked_add(timeout);
    loop {
        match future.as_mut().poll(&mut cx) {
            Poll::Ready(value) => return Some(value),
            Poll::Pending => {
                if let Some(limit) = deadline {
                    let now = Instant::now();
                    if now >= limit {
                        return None;
                    }
                    thread::park_timeout(limit.saturating_duration_since(now));
                } else {
                    thread::park();
                }
            }
        }
    }
}

/// Error returned by [`BoundedTaskQueue`] operations when the queue is full or shut down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskQueueError {
    /// The queue has reached its configured capacity (returned by `try_send`).
    Full,
    /// The queue has been closed and (for receives) drained.
    Closed,
}

impl fmt::Display for TaskQueueError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TaskQueueError::Full => write!(f, "task queue is full"),
            TaskQueueError::Closed => write!(f, "task queue is closed"),
        }
    }
}

impl std::error::Error for TaskQueueError {}

struct TaskQueueState<T> {
    items: VecDeque<T>,
    closed: bool,
}

struct TaskQueueInner<T> {
    capacity: usize,
    state: Mutex<TaskQueueState<T>>,
    not_empty: Condvar,
    not_full: Condvar,
}

/// Shutdown-safe, bounded MPMC task queue backed purely by `std` primitives (`Mutex` + `Condvar`).
///
/// - Recovers cleanly from poisoned mutexes instead of panicking.
/// - Clamps zero capacity to `1` so senders never deadlock or panic.
/// - On [`Self::close`], wakes all waiting producers and consumers immediately; receivers drain
///   already-enqueued items before returning [`TaskQueueError::Closed`].
/// (**UNVERIFIED** host infrastructure.)
pub struct BoundedTaskQueue<T> {
    inner: Arc<TaskQueueInner<T>>,
}

impl<T> Clone for BoundedTaskQueue<T> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl<T> BoundedTaskQueue<T> {
    /// Creates a bounded queue holding at least 1 item (`capacity == 0` clamps safely to `1`).
    pub fn new(capacity: usize) -> Self {
        let cap = capacity.max(1);
        Self {
            inner: Arc::new(TaskQueueInner {
                capacity: cap,
                state: Mutex::new(TaskQueueState {
                    items: VecDeque::with_capacity(cap.min(256)),
                    closed: false,
                }),
                not_empty: Condvar::new(),
                not_full: Condvar::new(),
            }),
        }
    }

    fn lock_state(&self) -> std::sync::MutexGuard<'_, TaskQueueState<T>> {
        self.inner
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Configured maximum queue capacity (always `>= 1`).
    pub fn capacity(&self) -> usize {
        self.inner.capacity
    }

    /// Current number of queued items.
    pub fn len(&self) -> usize {
        self.lock_state().items.len()
    }

    /// True when no items are currently queued.
    pub fn is_empty(&self) -> bool {
        self.lock_state().items.is_empty()
    }

    /// True once [`Self::close`] has been called.
    pub fn is_closed(&self) -> bool {
        self.lock_state().closed
    }

    /// Closes the queue and wakes every waiting sender and receiver. Idempotent.
    pub fn close(&self) {
        let mut state = self.lock_state();
        if !state.closed {
            state.closed = true;
            drop(state);
            self.inner.not_empty.notify_all();
            self.inner.not_full.notify_all();
        }
    }

    /// Enqueues `item` without blocking. Returns the original `item` on `Full` or `Closed`.
    pub fn try_send(&self, item: T) -> Result<(), (TaskQueueError, T)> {
        let mut state = self.lock_state();
        if state.closed {
            return Err((TaskQueueError::Closed, item));
        }
        if state.items.len() >= self.inner.capacity {
            return Err((TaskQueueError::Full, item));
        }
        state.items.push_back(item);
        drop(state);
        self.inner.not_empty.notify_one();
        Ok(())
    }

    /// Blocks until `item` is enqueued or the queue is closed.
    pub fn send(&self, item: T) -> Result<(), (TaskQueueError, T)> {
        let mut state = self.lock_state();
        loop {
            if state.closed {
                return Err((TaskQueueError::Closed, item));
            }
            if state.items.len() < self.inner.capacity {
                state.items.push_back(item);
                drop(state);
                self.inner.not_empty.notify_one();
                return Ok(());
            }
            state = self
                .inner
                .not_full
                .wait(state)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
    }

    /// Attempts to dequeue one item without blocking.
    ///
    /// Returns `Ok(Some(item))` if an item was available (even after close, allowing graceful
    /// shutdown drain), `Ok(None)` if open and empty, or `Err(Closed)` if closed and empty.
    pub fn try_recv(&self) -> Result<Option<T>, TaskQueueError> {
        let mut state = self.lock_state();
        if let Some(item) = state.items.pop_front() {
            drop(state);
            self.inner.not_full.notify_one();
            Ok(Some(item))
        } else if state.closed {
            Err(TaskQueueError::Closed)
        } else {
            Ok(None)
        }
    }

    /// Blocks until an item is dequeued, or returns `Err(Closed)` once closed and drained.
    pub fn recv(&self) -> Result<T, TaskQueueError> {
        let mut state = self.lock_state();
        loop {
            if let Some(item) = state.items.pop_front() {
                drop(state);
                self.inner.not_full.notify_one();
                return Ok(item);
            }
            if state.closed {
                return Err(TaskQueueError::Closed);
            }
            state = self
                .inner
                .not_empty
                .wait(state)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
    }

    /// Blocks up to `timeout` for an item.
    ///
    /// Returns `Ok(Some(item))`, `Ok(None)` on timeout while still open, or `Err(Closed)` once
    /// closed and drained.
    pub fn recv_timeout(&self, timeout: Duration) -> Result<Option<T>, TaskQueueError> {
        let deadline = Instant::now().checked_add(timeout);
        let mut state = self.lock_state();
        loop {
            if let Some(item) = state.items.pop_front() {
                drop(state);
                self.inner.not_full.notify_one();
                return Ok(Some(item));
            }
            if state.closed {
                return Err(TaskQueueError::Closed);
            }
            if let Some(limit) = deadline {
                let now = Instant::now();
                if now >= limit {
                    return Ok(None);
                }
                let remaining = limit.saturating_duration_since(now);
                let (next_state, _timed_out) = self
                    .inner
                    .not_empty
                    .wait_timeout(state, remaining)
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                state = next_state;
            } else {
                state = self
                    .inner
                    .not_empty
                    .wait(state)
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
            }
        }
    }

    /// Drains all currently queued items in FIFO order and wakes waiting producers.
    pub fn drain(&self) -> Vec<T> {
        let mut state = self.lock_state();
        let drained: Vec<T> = state.items.drain(..).collect();
        drop(state);
        if !drained.is_empty() {
            self.inner.not_full.notify_all();
        }
        drained
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::pin::Pin;
    use std::sync::Mutex;

    #[test]
    fn a_ready_future_returns_its_value() {
        assert_eq!(block_on(async { 7 }), 7);
    }

    /// Pending on the first poll; wakes itself, so the second poll is ready.
    struct YieldOnce(bool);

    impl Future for YieldOnce {
        type Output = &'static str;
        fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
            if self.0 {
                Poll::Ready("second poll")
            } else {
                self.0 = true;
                cx.waker().wake_by_ref();
                Poll::Pending
            }
        }
    }

    #[test]
    fn a_future_that_wakes_itself_is_polled_again() {
        assert_eq!(block_on(YieldOnce(false)), "second poll");
    }

    type Shared = Arc<Mutex<(Option<u32>, Option<Waker>)>>;

    /// Ready once another thread has set the value and called the stored waker.
    struct Slot(Shared);

    impl Future for Slot {
        type Output = u32;
        fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<u32> {
            let mut guard = self.0.lock().unwrap();
            match guard.0 {
                Some(value) => Poll::Ready(value),
                None => {
                    guard.1 = Some(cx.waker().clone());
                    Poll::Pending
                }
            }
        }
    }

    #[test]
    fn a_future_woken_from_another_thread_completes() {
        let shared: Shared = Arc::new(Mutex::new((None, None)));
        let writer = Arc::clone(&shared);
        let handle = thread::spawn(move || {
            loop {
                let mut guard = writer.lock().unwrap();
                if let Some(waker) = guard.1.take() {
                    guard.0 = Some(42);
                    drop(guard);
                    waker.wake();
                    return;
                }
                drop(guard);
                thread::yield_now();
            }
        });
        assert_eq!(block_on(Slot(shared)), 42);
        handle.join().unwrap();
    }
}
