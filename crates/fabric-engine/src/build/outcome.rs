//! The outcome of a composed check (RT-ARCH-814 step 7).

/// What a composed check decided when it did not fail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The check ran and holds.
    Passed,
    /// The design has nothing this check applies to; the predicate that decided it.
    NotApplicable(&'static str),
    /// An invariant of the design is violated (E2, E4, E7, MK0): the words of the violation,
    /// without the `[<invariant>]` prefix. A row of the report, not an error of the build
    /// (RT-ARCH-966).
    Violated(String),
    /// Not composed: `check` and `step` for `uncomposed::refusal`.
    Refused { check: String, step: &'static str },
}
