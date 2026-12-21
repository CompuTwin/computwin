// Summit original (examples/showcase/summit/summit.intent.yaml): 24 rows of 24
// compute racks, 4,608 computers with two NICs, two fully isolated planes. Each
// row holds an 11-leaf rack plane per NIC; each hall plane holds a 264-spine
// row and a 132-core row of configured 36-port switches. Lengths are the
// source-authored patch/trunk/drop, leaf-spine and spine-core cable facts.
module design;
    rt_scl_planar_datacenter #(.SYSTEM(1),.ROWS(24),.RACKS(24),.NODES(8),.PLANES(2),
        .COMPUTE_PANEL(16),.LEAVES(11),.SPINES(264),.CORES(132),.PORTS(36),.LEAF_PANEL(18),
        .UPLINK_PORT(18),.UPLINKS(18),.SPINE_UPLINK_PORT(18),.PATCH_MM(1000),.TRUNK_MM(3000),
        .DROP_MM(1000),.SPINE_MM(6000),.CORE_MM(10000)) DC();
endmodule
