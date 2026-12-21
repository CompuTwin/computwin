//! Portable authored design data. This crate never executes authoring tools or reads sources.
//! Structural admission is not source refinement and does not mint checked authority.
pub mod attachments;
pub mod capture;
pub mod constraint_diagnostics;
pub mod constraint_domains;
pub mod constraints;
pub mod generation_lock;
pub mod identity;
pub mod ir;
pub mod project;
pub mod root;
pub mod specification;

pub mod hierarchy;

/// Exact declarative constraint sources used to bind the installed Tcl evaluator.
/// Keep ownership here so consumers also work from independently extracted packages.
pub fn constraint_source_bytes() -> [&'static [u8]; 3] {
    [
        include_bytes!("constraints.rs"),
        include_bytes!("constraint_domains.rs"),
        include_bytes!("constraint_diagnostics.rs"),
    ]
}
