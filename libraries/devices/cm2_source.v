// Configured CM-2 showcase original (examples/showcase/cm-2/cm2.intent.yaml).
// This is the repository's CM-2-style corpus sketch, not a historical hardware BOM.
// Every topology node owns one 42U rack holding one 2U single-NIC endpoint and one
// 1U 14-port processor router. The endpoint NIC mates router p0 over a 1 m duplex-LC
// fiber; p1 stays spare and p2..p13 form the hypercube bank exported by the rack.
// Node index n = row*GRID_X + column, GRID_X = 2^floor(D/2), GRID_Y = 2^ceil(D/2),
// matching the original hypercube grid. The final DIMENSIONS ports of the bank carry
// dimensions 0..D-1. Only authored facts are bound: 1G SFP optical capacity,
// device and rack heights, and fiber lengths. Processor/RAM internals stay unspecified.
(* blackbox, rt_spec="configured.cm2.endpoint.v1" *)
module rt_cm2_endpoint(inout wire p); endmodule
// Black-box leaf cell bound to spec `configured.cm2.router.v1`. Ports: inout [13:0] p.
(* blackbox, rt_spec="configured.cm2.router.v1" *)
module rt_cm2_router(inout wire [13:0] p); endmodule
// Black-box leaf cell bound to spec `configured.cm2.fiber.v1`. Ports: inout a; inout b.
// Parameters: LENGTH_MM=0.
(* blackbox, rt_spec="configured.cm2.fiber.v1" *)
module rt_cm2_fiber #(parameter LENGTH_MM=0)(inout wire a, b); endmodule

// Composition bound to spec `configured.cm2.rack.v1` instantiating rt_cm2_endpoint,
// rt_cm2_fiber, rt_cm2_router. Ports: inout [11:0] hc.
(* rt_spec="configured.cm2.rack.v1" *)
module rt_cm2_rack(inout wire [11:0] hc);
    wire [13:0] p;
    wire nic;
    rt_cm2_endpoint endpoint(.p(nic));
    rt_cm2_router router(.p(p));
    rt_cm2_fiber #(.LENGTH_MM(1000)) endpoint_cable(.a(nic), .b(p[0]));
    assign hc = p[13:2];
endmodule

// A logical Hypercube node owns one rack inside its distinct physical grid Row.
(* rt_spec="configured.cm2.node.v1" *)
module rt_cm2_node(inout wire [11:0] hc);
    rt_cm2_rack rack(.hc(hc));
endmodule

// Composition bound to spec `configured.cm2.grid_row.v1` instantiating rt_cm2_node.
// Ports: inout [GRID_X*12-1:0] hc. Parameters: GRID_X=0.
(* rt_spec="configured.cm2.grid_row.v1" *)
module rt_cm2_row #(parameter GRID_X=0)(inout wire [GRID_X*12-1:0] hc);
    genvar k;
    for (k=0; k<GRID_X; k=k+1) begin : nodes
        rt_cm2_node node(.hc(hc[k*12+:12]));
    end
endmodule

// Composition bound to spec `configured.cm2.hall.v1` instantiating rt_cm2_fiber,
// rt_cm2_row, rt_hypercube_ports. Ports: none. Parameters: DIMENSIONS=12. Invalid
// parameters elaborate rt_error_cm2_dimensions_outside_authored_router.
(* rt_spec="configured.cm2.hall.v1" *)
module rt_cm2_hall #(parameter DIMENSIONS=12);
    // The original's 14 router ports reserve two endpoint ports; twelve dimensions
    // are the authored maximum. Bound before computing vector widths.
    localparam VALID=(DIMENSIONS>=1 && DIMENSIONS<=12);
    localparam D=VALID ? DIMENSIONS : 1;
    localparam GRID_X=1<<(D/2);
    localparam GRID_Y=1<<((D+1)/2);
    localparam NODES=GRID_X*GRID_Y;
    localparam LINKS=D*(NODES/2);
    wire [NODES*12-1:0] hc;
    wire [LINKS-1:0] a, b;
    genvar r, l;
    if (!VALID) begin : invalid
        rt_error_cm2_dimensions_outside_authored_router fail();
    end
    for (r=0; r<GRID_Y; r=r+1) begin : rows
        rt_cm2_row #(.GRID_X(GRID_X)) row(.hc(hc[r*GRID_X*12+:GRID_X*12]));
    end
    rt_hypercube_ports #(.DIMENSIONS(D), .PORTS_PER_NODE(12), .PORT_BASE(12-D))
        topology(.ports(hc), .a(a), .b(b));
    for (l=0; l<LINKS; l=l+1) begin : links
        rt_cm2_fiber #(.LENGTH_MM(2000)) cable(.a(a[l]), .b(b[l]));
    end
endmodule

// Composition bound to spec `configured.cm2.datacenter.v1` instantiating rt_cm2_hall.
// Ports: none. Parameters: DIMENSIONS=12.
(* rt_spec="configured.cm2.datacenter.v1" *)
module rt_cm2_datacenter #(parameter DIMENSIONS=12);
    rt_cm2_hall #(.DIMENSIONS(DIMENSIONS)) HALL();
endmodule
