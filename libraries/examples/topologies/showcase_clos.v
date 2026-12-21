// Family: topologies/showcase_clos.v
// Supported dimensions: three hall forms; SYSTEM selects the configured original
// and is not range-checked.
// rt_scl_hall/_datacenter: ROWS rows of RACKS racks of NODES*NICS entries on
// LEAVES leaves. Entries must divide by LEAVES, the per-leaf entries must fit
// below UPLINK_PORT, and UPLINK_PORT + UPLINKS <= PORTS, otherwise
// rt_error_showcase_clos_row_dimensions. The ROWS*LEAVES*UPLINKS uplinks stripe
// onto SPINES spines through rt_rotating_tier_ports.
// rt_scl_planar_*: per-plane leaves need ENTRIES >= LEAVES, the per-leaf entries
// below UPLINK_PORT, and UPLINK_PORT + UPLINKS <= PORTS, otherwise
// rt_error_showcase_clos_leaf_plane_dimensions.
// rt_scl_multihall_*: 1 <= LONG_HALLS <= HALLS, SHORT_LAST <= LONG_LAST with equal
// final-row leaf counts, and UPLINKS <= SPINE_UPLINK_PORT < PORTS, otherwise
// rt_error_showcase_clos_multihall_dimensions. Each hall needs ROWS >= 1,
// 1 <= LAST_RACKS <= RACKS and LAST_LEAVES <= LEAVES, otherwise
// rt_error_showcase_clos_multihall_hall_dimensions.
// rt_decimal_order_slots needs COUNT and STEP >= 1 and FIRST >= 0
// (rt_error_decimal_order_slots_dimensions). The example is a small hall inside
// these bounds.
module rt_example_topologies_showcase_clos;
    rt_scl_datacenter #(.SYSTEM(0), .ROWS(1), .RACKS(2), .NODES(8), .NICS(1),
        .COMPUTE_PANEL(8), .LEAVES(1), .SPINES(1), .PORTS(64), .LEAF_PANEL(32),
        .UPLINK_PORT(32), .UPLINKS(16), .PATCH_MM(1000), .TRUNK_MM(3000), .DROP_MM(1000),
        .SPINE_MM(6000)) datacenter();
endmodule
