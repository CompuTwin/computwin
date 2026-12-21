// Reachability adapters for the architectural studies. A local edge splits a
// processor's injection point from its router. No real optic or NIC is implied.
(* blackbox, rt_spec="parallel.router.v1" *)
module rt_parallel_router #(parameter DEGREE=6)(inout wire local_port, inout wire [DEGREE-1:0] neighbor); endmodule

// Local processor-to-router edge.
(* blackbox, rt_spec="parallel.injection.v1" *)
module rt_parallel_injection(inout wire a, b); endmodule

// Bidirectional architectural adjacency.
(* blackbox, rt_spec="parallel.adjacency.v1" *)
module rt_parallel_adjacency(inout wire a, b); endmodule

// The host and the router are two views of one processing element.
module rt_parallel_site #(parameter DEGREE=6)(inout wire endpoint, inout wire [DEGREE-1:0] neighbor);
    wire local_port;
    rt_parallel_router #(.DEGREE(DEGREE)) router(.local_port(local_port), .neighbor(neighbor));
    rt_parallel_injection injection(.a(endpoint), .b(local_port));
endmodule
