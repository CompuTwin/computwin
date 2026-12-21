// Source-envelope entrypoint: the two GPU placeholders inside the original's
// authored display envelope (Lab datacenter, 4U FillIn rack at the origin, 1U
// node0/node1 trays and accelerator slots), carried as configured source facts.
// GPU inventory and physical realization remain unknown.
(* blackbox, rt_spec="configured.fill-in.compute-boundary.source-envelope.v1" *)
module rt_fill_in_compute_boundary_source(inout wire uplink); endmodule
(* rt_spec="configured.fill-in.compute-boundary.source-envelope.tray.v1" *)
module fill_in_source_node;
    wire fabric;
    rt_fill_in_compute_boundary_source accelerator(.uplink(fabric));
endmodule
(* rt_spec="configured.fill-in.compute-boundary.source-envelope.rack.v1" *)
module fill_in_source_rack;
    fill_in_source_node node0(), node1();
endmodule
(* rt_spec="configured.fill-in.compute-boundary.source-envelope.datacenter.v1" *)
module fill_in_source_lab;
    fill_in_source_rack FillIn();
endmodule
module source_envelope;
    fill_in_source_lab Lab();
endmodule
