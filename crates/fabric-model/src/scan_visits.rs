//! Test-only counters of the rows a validator visits (RT-ARCH-760).
//!
//! A validator that scans a whole collection for every item it checks visits
//! items x rows; one that indexes the collection once visits each row once.
//! The regression tests read these counters on a scaled design. Outside tests
//! `visit` compiles to nothing.

/// The collection scans the counters cover.
#[derive(Clone, Copy)]
pub(crate) enum Scan {
    /// Cables and connectors visited to check binary position maps.
    BinaryMapRows,
    /// Racks, devices and panels visited to check passive rack equipment.
    RackEquipmentRows,
    /// Connectors visited to check the medium of cable assembly members.
    AssemblyConnectorRows,
    /// Fabric links visited to match internal-topology service annotations.
    ServiceLinkRows,
    /// Hierarchy rows visited to list the descendants of one node.
    HierarchyRows,
}

#[cfg(test)]
thread_local! {
    static VISITS: [std::cell::Cell<usize>; 5] = const {
        [
            std::cell::Cell::new(0),
            std::cell::Cell::new(0),
            std::cell::Cell::new(0),
            std::cell::Cell::new(0),
            std::cell::Cell::new(0),
        ]
    };
}

/// Count one visited row.
#[cfg(test)]
pub(crate) fn visit(scan: Scan) {
    VISITS.with(|visits| {
        let cell = &visits[scan as usize];
        cell.set(cell.get() + 1);
    });
}

/// Count `rows` visited rows.
#[cfg(test)]
pub(crate) fn visit_all(scan: Scan, rows: usize) {
    VISITS.with(|visits| {
        let cell = &visits[scan as usize];
        cell.set(cell.get() + rows);
    });
}

/// Count one visited row.
#[cfg(not(test))]
#[inline(always)]
pub(crate) fn visit(_scan: Scan) {}

/// Count `rows` visited rows.
#[cfg(not(test))]
#[inline(always)]
pub(crate) fn visit_all(_scan: Scan, _rows: usize) {}

/// The rows visited since the last call, and reset.
#[cfg(test)]
pub(crate) fn take(scan: Scan) -> usize {
    VISITS.with(|visits| visits[scan as usize].replace(0))
}
