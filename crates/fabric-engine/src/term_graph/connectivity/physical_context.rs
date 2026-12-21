//! Articulation needs the partition and presence of physical members.

use super::{
    repeated_boundary::Ranks, Class, Counts, OutsideClass, Rollback, Signature, WireRun,
    KIND_VERTEX,
};
use std::collections::BTreeMap;
use std::ops::Range;

/// Full port columns in ordered, possibly spaced, banks of equal stride.
fn wire_band(run: &WireRun, ports: usize, vertices: u32) -> Option<(Range<usize>, usize)> {
    let first = run.wires.first().copied().flatten()?;
    let start = usize::try_from(first.base).ok()?;
    let stride = usize::try_from(first.step)
        .ok()
        .filter(|&step| step >= ports)?;
    let length = stride
        .checked_mul(usize::try_from(run.len.checked_sub(1)?).ok()?)?
        .checked_add(ports)?;
    let end = start.checked_add(length)?;
    if end > vertices as usize || run.wires.len() != ports {
        return None;
    }
    for (port, wire) in run.wires.iter().enumerate() {
        let wire = (*wire)?;
        if usize::try_from(wire.base).ok()? != start + port || wire.step != first.step {
            return None;
        }
    }
    Some((start..end, stride))
}

/// A child with one live port per component can only add members to an
/// existing outside class. Prove each class already has a physical member
/// and each physical bank has the same complete port partition.
pub(super) fn physical_outside(
    dsu: &Rollback,
    vertices: u32,
    run: &WireRun,
    child: &[Class],
    ports: usize,
    ranks: &Ranks,
) -> Option<(Signature, Vec<Counts>)> {
    let (band, stride) = wire_band(run, ports, vertices)?;
    if ranks.overlaps(&band) || child.iter().any(|class| class.ports.len() > 1) {
        return None;
    }
    let start = ranks.vertex(band.start);
    let mut by_root = BTreeMap::new();
    let mut classes = Vec::<OutsideClass>::new();
    let mut port_class = Vec::with_capacity(ports);
    for port in 0..ports {
        let root = dsu.find(start + port);
        let class = *by_root.entry(root).or_insert_with(|| {
            classes.push(OutsideClass {
                ports: Vec::new(),
                wired: true,
                has_members: vec![(KIND_VERTEX, 0)],
            });
            classes.len() - 1
        });
        classes[class].ports.push(port as u32);
        port_class.push(class);
    }

    // Walk the already composed local positions. Keep just the last bank
    // using each exterior root to check distinct classes within a bank.
    let mut last_bank = BTreeMap::new();
    for offset in 0..band.len() {
        let port = offset % stride;
        let Some(&class) = port_class.get(port) else {
            continue;
        };
        let first = classes[class].ports[0] as usize;
        let root = dsu.find(start + offset);
        if port == first {
            let bank = offset / stride;
            if dsu.counts[root]
                .get(&(KIND_VERTEX, 0))
                .copied()
                .unwrap_or(0)
                == 0
                || last_bank.insert(root, bank) == Some(bank)
            {
                return None;
            }
        } else if root != dsu.find(start + offset - port + first) {
            return None;
        }
    }
    let counts = vec![Counts::from([((KIND_VERTEX, 0), 1)]); classes.len()];
    Some((Signature { classes }, counts))
}
