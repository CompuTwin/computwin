// Family: devices/hyperscale_200mw.v
// Supported dimensions: rt_hs200_computer and rt_hs200_compute_rack take NICS
// uplinks per computer (eight computers per rack, NICS*8 rack faces). The hall
// fixes NICS at 2 for PRODUCT 0 and 4 otherwise. The compute panel width follows
// POSITIONS, and the leaf rack takes L, LEAF_RACKS, ORDINALS and UPLINKS. The
// device modules declare no guard of their own; the hall in
// topologies/hyperscale_200mw_fabric.v bounds them.
module rt_example_devices_hyperscale_200mw;
    rt_hs200_compute_rack #(.PRODUCT(1), .NICS(4)) compute();
    rt_hs200_spine_rack #(.PRODUCT(1)) spine();
endmodule
