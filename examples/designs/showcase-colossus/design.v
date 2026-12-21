// Colossus original (examples/showcase/colossus/colossus.intent.yaml): 17 halls
// of eight rows, 3,125 compute racks and 25,000 computers with eight NICs. Each
// hall has seven 24-rack rows and a final row of 16 racks (halls 0-13) or 15
// racks (halls 14-16). Every row holds a leaf plane per NIC; plane p's 782
// spines and 391 cores span the plane-p spine and core rows of all 17 halls.
// Lengths are the source-authored patch/trunk/drop, leaf-spine and spine-core
// cable facts.
module design;
    rt_scl_multihall_datacenter #(.SYSTEM(2),.HALLS(17),.LONG_HALLS(14),.ROWS(8),.RACKS(24),
        .LONG_LAST(16),.SHORT_LAST(15),.NODES(8),.PLANES(8),.COMPUTE_PANEL(64),.SPINES(46),
        .CORES(23),.PORTS(64),.LEAF_PANEL(32),.UPLINK_PORT(32),.UPLINKS(32),
        .SPINE_UPLINK_PORT(32),.PATCH_MM(1000),.TRUNK_MM(3000),.DROP_MM(1000),
        .SPINE_MM(6000),.CORE_MM(10000)) DC();
endmodule
