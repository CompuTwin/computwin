//! Independent checks run side by side with the outcome of running them one after another
//! (RT-ARCH-846).
//!
//! A saved model is validated by dozens of checks that read the same data and do not depend
//! on each other. Written as a chain of `check()?;` they run on one core. The helpers here run
//! such checks on the ambient rayon pool and still report what the chain reports: every check
//! is run, and the failure returned is the one of the first failing check in the order the
//! checks were given (for a loop, the lowest index). A panic is kept the same way: it is
//! re-raised only when every check before it passed, as the chain would have reached it.
//!
//! In a pool of one thread everything runs inline, in order, and stops at the first failure,
//! exactly as the chain did: the helpers create no pool and no thread of their own.
use rayon::prelude::*;
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::sync::Mutex;

/// One independent check that may run on any pool thread.
pub type Task<'a, E> = Box<dyn FnOnce() -> Result<(), E> + Send + 'a>;

/// One independent check that must run on the calling thread: it reads thread-local state of
/// the caller (a `TopologyScope`, a counter) or holds a value that is not `Send`.
pub type LocalTask<'a, E> = Box<dyn FnOnce() -> Result<(), E> + 'a>;

enum Entry<'a, E> {
    Pool(Task<'a, E>),
    Local(LocalTask<'a, E>),
}

type Outcome<E> = std::thread::Result<Result<(), E>>;

/// The checks of one aggregation, in the order the serial chain ran them.
pub struct Ordered<'a, E> {
    entries: Vec<Entry<'a, E>>,
}

impl<E: Send> Default for Ordered<'_, E> {
    fn default() -> Self {
        Self::new()
    }
}

impl<'a, E: Send> Ordered<'a, E> {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    /// The next check in serial order; it may run on any pool thread.
    pub fn push(&mut self, task: impl FnOnce() -> Result<(), E> + Send + 'a) -> &mut Self {
        self.entries.push(Entry::Pool(Box::new(task)));
        self
    }

    /// The next check in serial order, run on the calling thread while the others run on the
    /// pool: for a check that uses the caller's thread-local state or is not `Send`.
    pub fn push_local(&mut self, task: impl FnOnce() -> Result<(), E> + 'a) -> &mut Self {
        self.entries.push(Entry::Local(Box::new(task)));
        self
    }

    /// Run every check; the failure of the first failing one in serial order, else `Ok`.
    ///
    /// In a pool of one thread the checks run inline in order and stop at the first failure.
    /// Otherwise every check runs: the pool tasks are spawned, the local ones run on the calling
    /// thread in order, and a panic is kept for its place in the order.
    pub fn run(self) -> Result<(), E> {
        let entries = self.entries;
        if entries.len() < 2 || rayon::current_num_threads() <= 1 {
            for entry in entries {
                match entry {
                    Entry::Pool(task) => task()?,
                    Entry::Local(task) => task()?,
                }
            }
            return Ok(());
        }
        let slots: Vec<Mutex<Option<Outcome<E>>>> =
            entries.iter().map(|_| Mutex::new(None)).collect();
        rayon::in_place_scope(|scope| {
            let mut local = Vec::new();
            for (entry, slot) in entries.into_iter().zip(&slots) {
                match entry {
                    Entry::Pool(task) => scope.spawn(move |_| {
                        let outcome = catch_unwind(AssertUnwindSafe(task));
                        *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(outcome);
                    }),
                    Entry::Local(task) => local.push((task, slot)),
                }
            }
            for (task, slot) in local {
                let outcome = catch_unwind(AssertUnwindSafe(task));
                *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(outcome);
            }
        });
        for slot in slots {
            let outcome = slot
                .into_inner()
                .unwrap_or_else(|e| e.into_inner())
                .expect("every check finished");
            match outcome {
                Ok(Ok(())) => {}
                Ok(Err(error)) => return Err(error),
                Err(panic) => resume_unwind(panic),
            }
        }
        Ok(())
    }
}

/// `for index in 0..len { check(index)?; }` with the iterations side by side: the failure of
/// the lowest failing index. Every iteration must be independent of the others.
pub fn first_failure<E: Send>(
    len: usize,
    check: impl Fn(usize) -> Result<(), E> + Sync,
) -> Result<(), E> {
    if len < 2 || rayon::current_num_threads() <= 1 {
        for index in 0..len {
            check(index)?;
        }
        return Ok(());
    }
    // `find_map_first` returns the leftmost hit and stops work to its right; a panic is a hit
    // at its index, re-raised if it is the leftmost, as the chain would have reached it.
    let first = (0..len).into_par_iter().find_map_first(|index| {
        match catch_unwind(AssertUnwindSafe(|| check(index))) {
            Ok(Ok(())) => None,
            Ok(Err(error)) => Some(Ok(error)),
            Err(panic) => Some(Err(panic)),
        }
    });
    match first {
        None => Ok(()),
        Some(Ok(error)) => Err(error),
        Some(Err(panic)) => resume_unwind(panic),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn pool(threads: usize) -> rayon::ThreadPool {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
    }

    fn two_faults(threads: usize) -> (Result<(), String>, usize) {
        let ran = AtomicUsize::new(0);
        let outcome = pool(threads).install(|| {
            let mut ordered = Ordered::new();
            for index in 0..8usize {
                let ran = &ran;
                let check = move || {
                    ran.fetch_add(1, Ordering::SeqCst);
                    // The later fault is the quicker one: it finishes first in a pool.
                    if index == 2 {
                        std::thread::sleep(std::time::Duration::from_millis(60));
                        Err(format!("fault {index}"))
                    } else if index == 5 {
                        Err(format!("fault {index}"))
                    } else {
                        Ok(())
                    }
                };
                if index % 2 == 0 {
                    ordered.push(check);
                } else {
                    ordered.push_local(check);
                }
            }
            ordered.run()
        });
        (outcome, ran.load(Ordering::SeqCst))
    }

    #[test]
    fn the_first_failure_in_serial_order_is_reported_in_one_thread_and_in_eight() {
        let (one, ran_one) = two_faults(1);
        assert_eq!(one, Err("fault 2".to_string()));
        assert_eq!(ran_one, 3, "one thread stops at the first failure");
        let (eight, ran_eight) = two_faults(8);
        assert_eq!(eight, Err("fault 2".to_string()));
        assert_eq!(ran_eight, 8, "side by side every check runs");
    }

    #[test]
    fn the_lowest_failing_index_of_a_loop_is_reported_in_one_thread_and_in_eight() {
        for threads in [1, 8] {
            let outcome = pool(threads).install(|| {
                first_failure(1000, |index| {
                    if index == 700 {
                        Err(format!("fault {index}"))
                    } else if index == 300 {
                        std::thread::sleep(std::time::Duration::from_millis(60));
                        Err(format!("fault {index}"))
                    } else {
                        Ok(())
                    }
                })
            });
            assert_eq!(outcome, Err("fault 300".to_string()), "{threads} threads");
        }
    }

    #[test]
    fn a_panic_after_the_first_failure_does_not_replace_it_and_one_before_it_is_raised() {
        for threads in [1, 8] {
            let after = pool(threads).install(|| {
                let mut ordered = Ordered::new();
                ordered.push(|| Ok(()));
                ordered.push(|| Err("fault 1".to_string()));
                ordered.push(|| -> Result<(), String> { panic!("later panic") });
                ordered.run()
            });
            assert_eq!(after, Err("fault 1".to_string()), "{threads} threads");
            let before = std::panic::catch_unwind(|| {
                pool(threads).install(|| {
                    let mut ordered = Ordered::new();
                    ordered.push(|| -> Result<(), String> { panic!("first panic") });
                    ordered.push(|| Err("fault 1".to_string()));
                    ordered.run()
                })
            });
            let payload = before.expect_err("the earlier panic is raised");
            assert_eq!(payload.downcast_ref::<&str>(), Some(&"first panic"));
        }
    }
}
