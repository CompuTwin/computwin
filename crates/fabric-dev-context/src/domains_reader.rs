//! The declared reachability domains of a sealed term model, from its stored domain rows
//! (RT-ARCH-1037): one summary per class, with no build and no listing of instances.

use fabric_engine::build::domains::DomainListing;
use fabric_model::normalized::Model;

#[cfg(test)]
std::thread_local! {
    pub(crate) static SUMMARY_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The classes of the stored domain rows, ordered by the public entity names.
pub(crate) fn catalog(model: &Model) -> Result<DomainListing, String> {
    #[cfg(test)]
    SUMMARY_BUILDS.set(SUMMARY_BUILDS.get() + 1);
    DomainListing::from_model(model).map_err(|error| format!("{error:#}"))
}
