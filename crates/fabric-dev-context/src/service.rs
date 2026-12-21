//! Runtime-neutral boundary between machine services and protocol adapters.

use std::{
    future::Future,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

/// Upper bound for one `CancellationToken` tree node (counters, waiters, child list).
const TOKEN_NODE_BYTES: usize = 96;

/// Cooperative cancellation shared by an operation and its worker owner.
/// Signalling this flag does not terminate a process: the worker owner must
/// also stop and reap native work before reporting cancellation to a caller.
#[derive(Clone, Debug)]
pub struct Cancellation {
    flag: Arc<AtomicBool>,
    parents: Arc<[Arc<AtomicBool>]>,
    /// Wakes async waiters; mirrors `flag` and every parent's.
    token: tokio_util::sync::CancellationToken,
}
impl Default for Cancellation {
    fn default() -> Self {
        Self {
            flag: Arc::new(AtomicBool::new(false)),
            parents: Arc::from([]),
            token: tokio_util::sync::CancellationToken::new(),
        }
    }
}

impl Cancellation {
    /// Signal cancellation to every clone.
    pub fn cancel(&self) {
        self.flag.store(true, Ordering::Release);
        self.token.cancel();
    }
    /// Create a separately cancellable child scope. Cancelling the parent also
    /// cancels the child; cancelling a child never changes its parent or sibling.
    /// An iterative list of shared flags avoids recursive cancellation checks.
    pub fn child(&self) -> Self {
        let mut parents = self.parents.to_vec();
        parents.push(self.flag.clone());
        Self {
            flag: Arc::new(AtomicBool::new(false)),
            parents: parents.into(),
            token: self.token.child_token(),
        }
    }
    /// Completes once this scope or any ancestor is cancelled, without polling.
    pub fn cancelled(&self) -> impl Future<Output = ()> + Send + '_ {
        self.token.cancelled()
    }
    /// Heap kept alive by this token: its flag, its parents array and each
    /// parent flag (shared with other tokens, so an upper bound).
    pub fn retained_heap_bytes(&self) -> usize {
        use crate::input::arc_heap_bytes;
        let flag = arc_heap_bytes(std::mem::size_of::<AtomicBool>(), 1);
        let parents = arc_heap_bytes(std::mem::size_of::<Arc<AtomicBool>>(), self.parents.len());
        // The wake token is one shared tree node per scope.
        flag.saturating_add(parents)
            .saturating_add(flag.saturating_mul(self.parents.len()))
            .saturating_add(arc_heap_bytes(TOKEN_NODE_BYTES, 1))
    }
    /// Test cancellation at a bounded work checkpoint.
    pub fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::Acquire)
            || self.parents.iter().any(|flag| flag.load(Ordering::Acquire))
    }
}

#[cfg(test)]
mod cancellation_tests {
    use super::*;
    use std::{
        sync::atomic::AtomicUsize,
        task::{Context, Poll, Wake, Waker},
    };
    struct Count(AtomicUsize);
    impl Wake for Count {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }
    /// RT-ARCH-761: a waiter on `cancelled()` is woken by its own, its
    /// parent's and its grandparent's cancellation, and never by a sibling's.
    #[test]
    fn cancellation_wakes_waiters_without_polling() {
        let root = Cancellation::default();
        let middle = root.child();
        let leaf = middle.child();
        let sibling = root.child();
        let woken = Arc::new(Count(AtomicUsize::new(0)));
        let waker = Waker::from(woken.clone());
        let mut cx = Context::from_waker(&waker);
        let mut waiting = Box::pin(leaf.cancelled());
        assert!(waiting.as_mut().poll(&mut cx).is_pending());
        sibling.cancel();
        assert_eq!(
            woken.0.load(Ordering::SeqCst),
            0,
            "a sibling woke the waiter"
        );
        assert!(waiting.as_mut().poll(&mut cx).is_pending());
        root.cancel();
        assert_eq!(
            woken.0.load(Ordering::SeqCst),
            1,
            "an ancestor did not wake the waiter"
        );
        assert_eq!(waiting.as_mut().poll(&mut cx), Poll::Ready(()));
        assert!(leaf.is_cancelled());
        let own = Cancellation::default();
        let mut waiting = Box::pin(own.cancelled());
        assert!(waiting.as_mut().poll(&mut cx).is_pending());
        own.cancel();
        assert_eq!(waiting.as_mut().poll(&mut cx), Poll::Ready(()));
    }
    #[test]
    fn child_cancellation_keeps_parent_and_siblings_independent() {
        let parent = Cancellation::default();
        let first = parent.child();
        let second = parent.child();
        let nested = first.child();
        first.cancel();
        assert!(first.is_cancelled());
        assert!(nested.is_cancelled());
        assert!(!parent.is_cancelled());
        assert!(!second.is_cancelled());
        parent.cancel();
        assert!(second.is_cancelled());
        assert!(parent.child().is_cancelled());
    }
}
