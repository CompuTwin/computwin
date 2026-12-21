// Family: topologies/hyperscale_200mw_fabric.v
// Supported dimensions: rt_hs200_hall and _datacenter require NICS = 2 for PRODUCT 0
// and 4 otherwise, ROWS, RACKS, LEAF_RACKS and SPINES >= 1, UPLINKS 1 to 32, and
// ceil(RACKS*8/LEAF_RACKS) <= 30 ordinals per leaf-rack panel. Otherwise they
// elaborate rt_error_hyperscale_200mw_dimensions_exceed_authored_envelope. Each row
// also checks that every rack's panel order is a rotation of its decimal order, or
// elaborates rt_error_hyperscale_200mw_panel_order_is_not_a_rotation. Spine port capacity is
// enforced by the striping module. The authored original is ROWS=8, RACKS=22,
// LEAF_RACKS=6, UPLINKS=30, SPINES=48. The example is a small configuration in the
// same envelope.
module rt_example_topologies_hyperscale_200mw_fabric;
    rt_hs200_datacenter #(.PRODUCT(0), .NICS(2), .ROWS(1), .RACKS(2), .LEAF_RACKS(1),
        .UPLINKS(16), .SPINES(1)) datacenter();
endmodule
