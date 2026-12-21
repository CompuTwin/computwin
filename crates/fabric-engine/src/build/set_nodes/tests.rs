use super::*;
use fabric_verilog::constraints::BlockTermObjects;
use fabric_verilog::constraints_pattern::Pattern;

/// top -> `h<i>` hall -> `r<j>` rack -> `dev<k>` leaf, with `halls x racks` placements of racks.
fn tree(halls: u32, racks: u32) -> BlockInventory {
    let term = |label: &str, cells: Vec<(String, Option<u32>)>| BlockTermObjects {
        label: label.into(),
        module: label.into(),
        cells,
        pins: Vec::new(),
        nets: Vec::new(),
        ports: Vec::new(),
    };
    BlockInventory {
        terms: vec![
            term(
                "top",
                (0..halls).map(|i| (format!("h{i}"), Some(1))).collect(),
            ),
            term(
                "hall",
                (0..racks).map(|j| (format!("r{j}"), Some(2))).collect(),
            ),
            term(
                "rack",
                (0..4).map(|k| (format!("dev{k}"), Some(3))).collect(),
            ),
            term("leaf", Vec::new()),
        ],
        declared: Vec::new(),
        top: 0,
    }
}

fn set(arena: &mut SetArena, blocks: &BlockInventory, pattern: &str) -> RelSet {
    let sets =
        PathSets::of_kind(blocks, Pattern::regexp(pattern).unwrap(), Kind::Cell, 1000).unwrap();
    arena
        .add(blocks, &sets, Kind::Cell)
        .expect("a non-empty set")
}

#[test]
fn the_node_count_does_not_depend_on_the_placements() {
    let mut counts = Vec::new();
    for (halls, racks) in [(2, 2), (40, 30)] {
        let blocks = tree(halls, racks);
        let mut arena = SetArena::new();
        let s = set(&mut arena, &blocks, "^h[0-9]+/r[0-9]+/dev[02]$");
        assert_eq!(arena.count(&s.digest), u128::from(halls * racks * 2));
        counts.push(arena.len());
    }
    assert_eq!(counts[0], counts[1], "nodes by (term, state)");
}

#[test]
fn equal_nodes_merge_by_digest_and_equal_sets_are_one_set() {
    let blocks = tree(3, 3);
    let mut arena = SetArena::new();
    let a = set(&mut arena, &blocks, "^h[0-9]+/r[0-9]+/dev0$");
    let b = set(&mut arena, &blocks, "^h[0-2]/r[0-2]/dev(0)$");
    assert_eq!(a, b);
    let root = arena.node(&a.digest).clone();
    let below: std::collections::HashSet<&String> = root.edges.iter().map(|(_, d)| d).collect();
    assert_eq!(below.len(), 1, "the three halls share one node");
}

#[test]
fn members_equal_the_name_list() {
    let blocks = tree(2, 3);
    let mut arena = SetArena::new();
    let s = set(&mut arena, &blocks, "^h1/r[12]/dev3$");
    let mut out = Vec::new();
    arena.members(&s.digest, &mut out);
    let names: Vec<String> = out
        .iter()
        .map(|(chain, _)| {
            chain
                .iter()
                .map(|(t, c)| blocks.terms[t.0 as usize].cells[c.0 as usize].0.clone())
                .collect::<Vec<_>>()
                .join("/")
        })
        .collect();
    assert_eq!(names, ["h1/r1/dev3", "h1/r2/dev3"]);
}

#[test]
fn a_cut_by_the_deepest_rack_passes_the_members_below_and_keeps_the_racks_themselves() {
    let blocks = tree(2, 2);
    let mut arena = SetArena::new();
    // The racks (own cells of a hall) and the devices below them.
    let s = set(&mut arena, &blocks, "^h[0-9]+/r[0-9]+(/dev0)?$");
    let rack = |t: TermKey| t == TermKey(2);
    let cut = arena.cut_deepest(&s.digest, &rack);
    // At the top, the four rack cells (h*/r*) have no rack ancestor, so the top keeps them; the
    // devices have one, and go below the hall cells.
    assert_eq!(
        arena.count(cut.owned.as_ref().unwrap()),
        4,
        "the rack cells"
    );
    assert_eq!(cut.below.len(), 2);
    let (_, hall) = cut.below[0].clone();
    assert_eq!(cut.below[1].1, hall, "the halls share the node");
    // At the hall only the devices are left, each below a rack cell: they go below it.
    let cut = arena.cut_deepest(&hall, &rack);
    assert!(cut.owned.is_none());
    assert_eq!(cut.below.len(), 2);
    // At the rack: the device is no rack and nothing is deeper, so it is the rack's own.
    let (_, rack_node) = cut.below[0].clone();
    let cut = arena.cut_deepest(&rack_node, &rack);
    assert!(cut.below.is_empty());
    assert_eq!(arena.count(cut.owned.as_ref().unwrap()), 1);
}

#[test]
fn a_pin_set_cut_shares_the_child_pin_tails_of_repeated_owners() {
    use fabric_verilog::constraints::BlockBus;
    let mut node_counts = Vec::new();
    for (halls, racks) in [(2, 3), (40, 30)] {
        let mut blocks = tree(halls, racks);
        blocks.terms[2].pins = (0..4)
            .map(|k| BlockBus {
                path: format!("dev{k}/p"),
                width: 1,
                offset: 0,
                upto: false,
            })
            .collect();
        let pattern = Pattern::regexp("^h[0-9]+/r[0-9]+/dev[02]/p$").unwrap();
        let selected = PathSets::of_kind(&blocks, pattern, Kind::Pin, 1_000).unwrap();
        let mut arena = SetArena::new();
        let top = arena.add(&blocks, &selected, Kind::Pin).unwrap();
        assert_eq!(arena.count(&top.digest), u128::from(halls * racks * 2));
        let physical = |term: TermKey| matches!(term.0, 1 | 2);
        let at_top = arena.cut_deepest_of(&top.digest, top.kind, &physical);
        assert!(at_top.owned.is_none());
        assert_eq!(at_top.below.len(), halls as usize);
        let hall_digest = &at_top.below[0].1;
        assert!(at_top.below.iter().all(|(_, digest)| digest == hall_digest));
        let at_hall = arena.cut_deepest_of(hall_digest, top.kind, &physical);
        assert!(at_hall.owned.is_none(), "pins belong below the rack cell");
        assert_eq!(at_hall.below.len(), racks as usize);
        let rack_digest = &at_hall.below[0].1;
        assert!(at_hall
            .below
            .iter()
            .all(|(_, digest)| digest == rack_digest));
        let mut pins = Vec::new();
        arena.members(rack_digest, &mut pins);
        assert_eq!(
            pins,
            [
                (Vec::new(), Some("dev0/p".to_owned())),
                (Vec::new(), Some("dev2/p".to_owned())),
            ]
        );
        node_counts.push(arena.len());
    }
    assert_eq!(node_counts[0], node_counts[1]);
}

#[test]
fn a_cut_along_a_cell_follows_one_edge_and_keeps_the_rest() {
    let blocks = tree(3, 1);
    let mut arena = SetArena::new();
    let s = set(&mut arena, &blocks, "^h[0-9]+/r0/dev1$");
    let cut = arena.cut_along(&s.digest, Some(LocalCell(1)), &|_| false);
    assert_eq!(cut.below.len(), 1);
    assert_eq!(arena.count(&cut.below[0].1), 1);
    assert_eq!(arena.count(cut.owned.as_ref().unwrap()), 2);
    let all = arena.cut_along(&s.digest, None, &|_| false);
    assert!(all.below.is_empty());
    assert_eq!(arena.count(all.owned.as_ref().unwrap()), 3);
}

#[test]
fn a_view_has_one_run_for_equal_neighbours_whatever_their_number() {
    for racks in [2, 14, 1200] {
        let blocks = tree(3, racks);
        let mut arena = SetArena::new();
        let s = set(&mut arena, &blocks, "^h[0-9]+/r[0-9]+/dev0$");
        let top = arena.view(&s.digest);
        assert_eq!(top.runs.len(), 1, "the three halls are one run");
        assert_eq!((top.runs[0].0.start, top.runs[0].0.end), (0, 3));
        let hall = arena.view(&top.runs[0].1);
        assert_eq!(hall.runs.len(), 1);
        assert_eq!(hall.runs[0].0.len(), racks);
        assert!(!hall.own && hall.tails.is_empty());
    }
}

#[test]
fn a_cut_into_cells_passes_every_member_below_a_cell_with_cells_and_keeps_leaf_members() {
    let blocks = tree(2, 2);
    let mut arena = SetArena::new();
    let leaf = |t: TermKey| t == TermKey(3);
    // Devices are leaf cells of the rack: they stay with the rack; racks and halls pass below.
    let s = set(&mut arena, &blocks, "^h[0-9]+/r[0-9]+/dev0$");
    let top = arena.cut_into_cells(&s.digest, &leaf);
    assert!(top.owned.is_none());
    assert_eq!(top.below.len(), 2);
    let hall = arena.cut_into_cells(&top.below[0].1, &leaf);
    assert!(hall.owned.is_none());
    assert_eq!(hall.below.len(), 2);
    let rack = arena.cut_into_cells(&hall.below[0].1, &leaf);
    assert!(rack.below.is_empty());
    assert_eq!(arena.count(rack.owned.as_ref().unwrap()), 1);
}
