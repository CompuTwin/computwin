// CM-5 original (examples/showcase/cm-5/cm5.intent.yaml): 16 rows of eight
// compute racks and two leaf racks, 1,024 single-NIC computers and a 16-spine
// row. Lengths are the source-authored patch/trunk/drop and leaf-spine facts.
module design;
    rt_scl_datacenter #(.SYSTEM(0),.ROWS(16),.RACKS(8),.NODES(8),.NICS(1),.COMPUTE_PANEL(8),
        .LEAVES(2),.SPINES(16),.PORTS(64),.LEAF_PANEL(32),.UPLINK_PORT(32),.UPLINKS(32),
        .PATCH_MM(1000),.TRUNK_MM(3000),.DROP_MM(1000),.SPINE_MM(6000)) DC();
endmodule
