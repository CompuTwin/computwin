//! One of the three full-sized named-200MW journeys (RT-ARCH-833 piece R5b), in its own test
//! binary so that the gate runs them side by side: `computwin build` builds the design as a term
//! project, then, source-free, `design`, `inspect`, `validate` and `artifacts`. The shared code is
//! `tests/support/hyperscale_200mw.rs`.

include!("support/hyperscale_200mw.rs");

#[test]
fn hyperscale_200mw_planar_full_project_builds_and_reopens_without_sources() {
    // Four disjoint planes, one MPO8 NIC each.
    project_builds_and_reopens_without_sources(Expected {
        project: "hyperscale-200mw-planar",
        dimensions: FULL.with_nics(4),
        optic: "osfp_400g_mpo8",
    });
}

/// RT-ARCH-891: the journey on the minimal copy of the design (every repeated module placed at
/// least twice) with its connections and segments compared with the flat view: the full-size
/// journey does not expand the design flat.
#[test]
fn hyperscale_200mw_planar_minimal_copy_journey_equals_the_flat_view() {
    minimal_copy_journey_equals_the_flat_view(Expected {
        project: "hyperscale-200mw-planar",
        dimensions: FULL.with_nics(4),
        optic: "osfp_400g_mpo8",
    });
}
