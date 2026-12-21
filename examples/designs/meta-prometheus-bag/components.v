// A computer here is a CPU/GPU grouping for network analysis. The host OS
// boundary, motherboard packing, NVLink wiring and PCIe buses are unspecified.
(* rt_spec="prometheus.ariel_rack.v1" *)
module ariel_rack(inout wire [71:0] nic);
    genvar i;
    for (i=0; i<36; i=i+1) begin: modules
        ariel_group node(.p(nic[2*i+:2]));
    end
endmodule

(* rt_spec="prometheus.clemente_rack.v1" *)
module clemente_rack(inout wire [71:0] nic);
    genvar i;
    for (i=0; i<36; i=i+1) begin: modules
        clemente_group node(.p(nic[2*i+:2]));
    end
endmodule

(* rt_spec="prometheus.ariel_group.v1" *)
module ariel_group(inout wire [1:0] p);
    meta_grace cpu();
    meta_blackwell gpu();
    meta_cx7 nic0(), nic1();
endmodule

(* rt_spec="prometheus.clemente_group.v1" *)
module clemente_group(inout wire [1:0] p);
    meta_grace cpu();
    meta_ultra gpu0(), gpu1();
    meta_cx8 nic0(), nic1();
endmodule
(* blackbox, rt_spec="prometheus.grace.v1" *) module meta_grace; endmodule
(* blackbox, rt_spec="prometheus.blackwell.v1" *) module meta_blackwell; endmodule
(* blackbox, rt_spec="prometheus.ultra.v1" *) module meta_ultra; endmodule
(* blackbox, rt_spec="prometheus.cx7.v1" *) module meta_cx7; endmodule
(* blackbox, rt_spec="prometheus.cx8.v1" *) module meta_cx8; endmodule
(* blackbox, rt_spec="prometheus.leaf_400.v1" *)
module meta_leaf_400(inout wire [35:0] host, inout wire [17:0] up); endmodule
(* blackbox, rt_spec="prometheus.leaf_800.v1" *)
module meta_leaf_800(inout wire [17:0] host, up); endmodule
(* blackbox, rt_spec="prometheus.spine.v1" *)
module meta_spine(inout wire [35:0] leaf, inout wire [7:0] bag); endmodule
(* blackbox, rt_spec="prometheus.bag.v1" *)
module meta_bag(inout wire [3:0] local_side, remote_side); endmodule
(* blackbox, rt_spec="prometheus.400g.v1" *)
module meta_400g #(parameter LENGTH_MM=0)(inout wire a,b); endmodule
(* blackbox, rt_spec="prometheus.800g.v1" *)
module meta_800g #(parameter LENGTH_MM=0)(inout wire a,b); endmodule
