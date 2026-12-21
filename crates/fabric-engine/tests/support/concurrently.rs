//! Independent builds of one test, side by side (RT-ARCH-814 suite speed).
//!
//! A test that builds several unrelated designs one after another takes the sum of the builds
//! while most of the machine is idle. `map` runs the items on at most `limit` threads and returns
//! the results in input order; a panic in an item is raised again on the caller with its own
//! payload (the first one in input order, the failure the sequential loop would have met first),
//! after every item has finished. Nothing is skipped and nothing is weakened: every item runs the
//! same body as before.
#![allow(dead_code)]
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::thread;

pub fn map<T: Sync, R: Send>(
    items: &[T],
    limit: usize,
    work: impl Fn(usize, &T) -> R + Sync,
) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let slots: Vec<Mutex<Option<thread::Result<R>>>> =
        items.iter().map(|_| Mutex::new(None)).collect();
    thread::scope(|scope| {
        for _ in 0..limit.clamp(1, items.len().max(1)) {
            scope.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::SeqCst);
                if i >= items.len() {
                    break;
                }
                let result = catch_unwind(AssertUnwindSafe(|| work(i, &items[i])));
                *slots[i].lock().unwrap_or_else(|e| e.into_inner()) = Some(result);
            });
        }
    });
    slots
        .into_iter()
        .map(|slot| {
            match slot
                .into_inner()
                .unwrap_or_else(|e| e.into_inner())
                .expect("every item ran")
            {
                Ok(result) => result,
                Err(payload) => resume_unwind(payload),
            }
        })
        .collect()
}
