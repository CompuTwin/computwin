//! Share a leave-one-copy-out query when the weighted outside is invariant
//! under rotation of the run's cell index.

use super::{add_counts, repeated_boundary::WireBands, Class, Rollback, WireRun};
use std::collections::{btree_map::Entry, BTreeMap, BTreeSet};

/// Compute the outside of the first cell from one weighted rotation proof.
/// The port address stays fixed when its cell rotates. The proof examines
/// boundary vertices with outside incidence or weight and their component
/// identities. Empty private vertices rotate with the corresponding port.
pub(super) fn add_rotated_children(
    dsu: &mut Rollback,
    vertices: u32,
    run: &WireRun,
    child: &[Class],
    ports: usize,
) -> Option<()> {
    let wires = WireBands::from_run(run, ports, vertices)?;
    let mut contacts = vec![Vec::new(); ports];
    for (vertex, &parent) in dsu.parent[..vertices as usize].iter().enumerate() {
        if parent == vertex && dsu.size[vertex] == 1 && dsu.counts[vertex].is_empty() {
            continue;
        }
        if let Some((cell, port)) = wires.address(vertex) {
            contacts[port].push((cell, dsu.find(vertex)));
        }
    }

    let mut rotation = BTreeMap::new();
    for column in contacts.iter().filter(|column| !column.is_empty()) {
        // All occurrences of a port are in one band with a positive stride,
        // so this column must be stated in increasing physical/cell order.
        if !column.iter().map(|&(cell, _)| cell).eq(0..run.len) {
            return None;
        }
        for (&(_, from), &(_, to)) in column.iter().zip(column.iter().cycle().skip(1)) {
            if dsu.counts[from] != dsu.counts[to] {
                return None;
            }
            match rotation.entry(from) {
                Entry::Vacant(entry) => {
                    entry.insert(to);
                }
                Entry::Occupied(entry) if *entry.get() == to => (),
                Entry::Occupied(_) => return None,
            }
        }
    }
    if rotation.values().collect::<BTreeSet<_>>().len() != rotation.len() {
        return None;
    }

    let mut by_child_class = BTreeMap::<(u64, usize), usize>::new();
    for (class, local) in child.iter().enumerate() {
        for &port in &local.ports {
            for &(cell, root) in contacts[port as usize]
                .iter()
                .filter(|&&(cell, _)| cell != 0)
            {
                match by_child_class.entry((cell, class)) {
                    Entry::Vacant(entry) => {
                        entry.insert(root);
                    }
                    Entry::Occupied(entry) => dsu.union(*entry.get(), root),
                }
            }
        }
    }
    // Uncontacted child classes are private to one of the retained copies
    // and cannot contribute to a port of the queried copy.
    for ((_, class), vertex) in by_child_class {
        let root = dsu.find(vertex);
        add_counts(&mut dsu.counts[root], &child[class].counts, 1);
    }
    Some(())
}
