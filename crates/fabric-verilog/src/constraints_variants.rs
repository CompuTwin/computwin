//! Variants of a term by context (RT-ARCH-1009). The types and their counting live in
//! `fabric_model::variants`, because the stored `Model` holds a `VariantTable` and `fabric-model`
//! sits below this crate; this module re-exports them so the evaluator's users keep one path.
pub use fabric_model::variants::*;
