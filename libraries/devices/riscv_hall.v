// Authored hall capacities and envelopes; no vendor rate, reach or power claim.
(* blackbox, rt_spec="configured.riscv-hall.leaf.v1" *)
module rt_riscv_hall_leaf(inout wire [35:0] network); endmodule
// Authored sixteen-port spine capacity, without vendor throughput or reach claims.
(* blackbox, rt_spec="configured.riscv-hall.spine.v1" *)
module rt_riscv_hall_spine(inout wire [15:0] network); endmodule
// Reuse 1 tray(s) of 1 board(s), with no rack switch or traffic aggregation.
(* rt_spec="configured.riscv-hall.compute-rack-11.v1" *)
module rt_riscv_hall_compute_rack_11 #(parameter CHIPS=2)(inout wire [0:0] network);
    genvar t;
    for(t=0;t<1;t=t+1) begin:trays
        rt_riscv_demo_tray #(.BOARDS(1),.CHIPS(CHIPS)) tray(.network(network[t*1+:1]));
    end
endmodule
// Reuse 1 tray(s) of 2 board(s), with no rack switch or traffic aggregation.
(* rt_spec="configured.riscv-hall.compute-rack-12.v1" *)
module rt_riscv_hall_compute_rack_12 #(parameter CHIPS=2)(inout wire [1:0] network);
    genvar t;
    for(t=0;t<1;t=t+1) begin:trays
        rt_riscv_demo_tray #(.BOARDS(2),.CHIPS(CHIPS)) tray(.network(network[t*2+:2]));
    end
endmodule
// Reuse 2 tray(s) of 1 board(s), with no rack switch or traffic aggregation.
(* rt_spec="configured.riscv-hall.compute-rack-21.v1" *)
module rt_riscv_hall_compute_rack_21 #(parameter CHIPS=2)(inout wire [1:0] network);
    genvar t;
    for(t=0;t<2;t=t+1) begin:trays
        rt_riscv_demo_tray #(.BOARDS(1),.CHIPS(CHIPS)) tray(.network(network[t*1+:1]));
    end
endmodule
// Reuse 2 tray(s) of 2 board(s), with no rack switch or traffic aggregation.
(* rt_spec="configured.riscv-hall.compute-rack-22.v1" *)
module rt_riscv_hall_compute_rack_22 #(parameter CHIPS=2)(inout wire [3:0] network);
    genvar t;
    for(t=0;t<2;t=t+1) begin:trays
        rt_riscv_demo_tray #(.BOARDS(2),.CHIPS(CHIPS)) tray(.network(network[t*2+:2]));
    end
endmodule
// Dedicated rack wrapper exporting its one leaf, without another switch tier.
(* rt_spec="configured.riscv-hall.leaf-rack.v1" *)
module rt_riscv_hall_leaf_rack(inout wire [35:0] network);
    rt_riscv_hall_leaf network_switch(.network(network));
endmodule
// Dedicated hall-end rack wrapper exporting its one spine.
(* rt_spec="configured.riscv-hall.spine-rack.v1" *)
module rt_riscv_hall_spine_rack(inout wire [15:0] network);
    rt_riscv_hall_spine network_switch(.network(network));
endmodule
