//! The placement contexts of a part, by what its nets do above it (RT-ARCH-1019 and 1027).
//!
//! What a part's net reaches is a fact of the context the part is placed in: the net stays inside
//! the block that holds the part, or continues through a parent edge (`PinsOf::net_above`) into
//! the net of the parent, and on. Placements whose nets stop at the same level reach the same
//! things, so they are one context; contexts are paths of parent edges, one per cell of a parent
//! term, never one per placement. A context is named by its first placement in depth-first term
//! order, so every finding of a check run once per context names the placement the flat check
//! names first.
use super::board::Parents;
use super::internal::LocalNet;
use super::wiring::WireSource;
use super::LocalCell;
use anyhow::Result;
use fabric_model::normalized::TermKey;

/// The contexts of a part cell `cell` of `term` whose terminals sit on `nets` of `term`: the first
/// placement of `term` (cells from the root) of each context, sorted. A net that nothing above
/// continues gives one context, named by the first parent edge that stops it; a net that some
/// parent edges continue splits by each continuing edge, recursively.
pub fn contexts<S: WireSource + ?Sized>(
    src: &S,
    parents: &Parents,
    term: TermKey,
    nets: &[(LocalNet, u64)],
) -> Result<Vec<Vec<LocalCell>>> {
    let mut out = Vec::new();
    go(src, parents, term, nets.to_vec(), &[], &mut out)?;
    out.sort();
    out.dedup();
    Ok(out)
}

fn go<S: WireSource + ?Sized>(
    src: &S,
    parents: &Parents,
    term: TermKey,
    live: Vec<(LocalNet, u64)>,
    down: &[LocalCell],
    out: &mut Vec<Vec<LocalCell>>,
) -> Result<()> {
    let root = src.root();
    let place = |at: TermKey, edge: Option<LocalCell>| {
        // The first placement of `at`, then the edge and everything below it down to the part's
        // term: the placement of the part's term in this context.
        let mut chain = parents.first_path(root, at);
        chain.extend(edge);
        chain.extend_from_slice(down);
        chain
    };
    if live.is_empty() || term == root {
        out.push(place(term, None));
        return Ok(());
    }
    let mut stopped: Option<Vec<LocalCell>> = None;
    for (parent, cell) in parents.edges_of(term) {
        let pins = src.pins(parent)?;
        let above: Vec<(LocalNet, u64)> = live
            .iter()
            .filter_map(|&(net, offset)| pins.net_above(cell, net, offset))
            .collect();
        if above.is_empty() {
            let chain = place(parent, Some(cell));
            if stopped.as_ref().map_or(true, |known| chain < *known) {
                stopped = Some(chain);
            }
        } else {
            let mut below = vec![cell];
            below.extend_from_slice(down);
            go(src, parents, parent, above, &below, out)?;
        }
    }
    out.extend(stopped);
    Ok(())
}
