//! Run a check that reads only a bound specification once per specification (RT-ARCH-814 slice 1c.1).
//!
//! A bound specification is immutable behind its `Arc`, and every placement of one derived module
//! type shares one `Arc` (`module_bindings` in `verilog::lower_with_budget`). A check whose result
//! depends on the specification alone, with the instance path appearing only in an error message,
//! therefore has one answer per `Arc`. The memo runs the check at the first placement of each
//! `Arc` in the caller's iteration order and reuses the answer for the rest. Nothing is cached on
//! failure: the first failing placement returns its error straight away, so the first error, its
//! instance and its text are the ones the unmemoized loop gives. Two `Arc`s with equal content are
//! two keys, so the memo never decides more than pointer identity proves.
use fabric_verilog::specification::BoundSpecification;
use std::{collections::HashMap, sync::Arc};

type Key = *const BoundSpecification;

/// The answers of one check over one iteration; the key pointers stay valid while the caller holds
/// the components the keys came from.
pub(crate) struct SpecMemo<V> {
    answers: HashMap<Key, V>,
}

impl<V> Default for SpecMemo<V> {
    fn default() -> Self {
        Self {
            answers: HashMap::new(),
        }
    }
}

impl<V> SpecMemo<V> {
    /// The answer for `bound`, computed by `check` at its first placement.
    pub(crate) fn get_or_check<E>(
        &mut self,
        bound: &Arc<BoundSpecification>,
        check: impl FnOnce() -> Result<V, E>,
    ) -> Result<&V, E> {
        use std::collections::hash_map::Entry;
        match self.answers.entry(Arc::as_ptr(bound)) {
            Entry::Occupied(entry) => Ok(entry.into_mut()),
            Entry::Vacant(entry) => Ok(entry.insert(check()?)),
        }
    }
}

impl SpecMemo<()> {
    /// Run `check` unless this `Arc` already passed it.
    pub(crate) fn once<E>(
        &mut self,
        bound: &Arc<BoundSpecification>,
        check: impl FnOnce() -> Result<(), E>,
    ) -> Result<(), E> {
        self.get_or_check(bound, check).map(|_| ())
    }
}

/// The (parent, child) specification pairs that passed a check.
#[derive(Default)]
pub(crate) struct PairMemo {
    passed: std::collections::HashSet<(Key, Key)>,
}

impl PairMemo {
    pub(crate) fn once<E>(
        &mut self,
        parent: &Arc<BoundSpecification>,
        child: &Arc<BoundSpecification>,
        check: impl FnOnce() -> Result<(), E>,
    ) -> Result<(), E> {
        let key = (Arc::as_ptr(parent), Arc::as_ptr(child));
        if !self.passed.contains(&key) {
            check()?;
            self.passed.insert(key);
        }
        Ok(())
    }
}
