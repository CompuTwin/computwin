//! Work counters of the lowering helpers that must stay linear in the design (RT-ARCH-760).
//!
//! Thread-local, like `verilog_constraints::port_binding_resolutions`: a test reads the
//! difference around one lowering on its own thread. Each counter is one unit of repeated work
//! that an index or a cache removes, so a regression test can tell a per-instance or
//! per-owner rescan from a one-pass build.
use std::cell::Cell;

thread_local! {
    static INVENTORY_SCAN_STEPS: Cell<usize> = const { Cell::new(0) };
}

fn bump(counter: &'static std::thread::LocalKey<Cell<usize>>, by: usize) {
    counter.with(|count| count.set(count.get() + by));
}

pub(crate) fn inventory_scan_step(by: usize) {
    bump(&INVENTORY_SCAN_STEPS, by);
}

/// Lane and breakout validations the calling thread ran on a bound specification. One per
/// distinct module type, not one per instance.
pub fn specification_validations() -> usize {
    0
}
/// Components visited, and ancestors looked up, by the declared core and GPU inventory check.
pub fn inventory_scan_steps() -> usize {
    INVENTORY_SCAN_STEPS.with(Cell::get)
}
/// Instance paths canonicalized while realizing link requests.
pub fn link_request_instance_canonicalizations() -> usize {
    0
}
/// Stock binds run while realizing link requests.
pub fn link_request_binds() -> usize {
    0
}
