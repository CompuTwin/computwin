// Source-configured 25G LC fabric; no product or chip identity is inferred.
(* blackbox, rt_spec="configured.minimal.structured.computer.v1" *)
module rt_minimal_structured_computer(inout wire p); endmodule
// Black-box leaf cell bound to spec `configured.minimal.structured.leaf.v1`. Ports:
// inout [31:0] p.
(* blackbox, rt_spec="configured.minimal.structured.leaf.v1" *)
module rt_minimal_structured_leaf(inout wire [31:0] p); endmodule
// Black-box leaf cell bound to spec `configured.minimal.structured.spine.v1`. Ports:
// inout [31:0] p.
(* blackbox, rt_spec="configured.minimal.structured.spine.v1" *)
module rt_minimal_structured_spine(inout wire [31:0] p); endmodule
// Black-box leaf cell bound to spec `configured.minimal.structured.fiber.v1`. Ports:
// inout a; inout b. Parameters: LENGTH_MM=1000.
(* blackbox, rt_spec="configured.minimal.structured.fiber.v1" *)
module rt_minimal_structured_fiber #(parameter LENGTH_MM=1000)(inout wire a,b); endmodule
// Black-box leaf cell bound to spec `configured.minimal.structured.panel1.v1`. Ports:
// inout front; inout back.
(* blackbox, rt_spec="configured.minimal.structured.panel1.v1" *)
module rt_minimal_structured_panel1(inout wire front,back); endmodule
// Black-box leaf cell bound to spec `configured.minimal.structured.panel2.v1`. Ports:
// inout [1:0] front; inout back.
(* blackbox, rt_spec="configured.minimal.structured.panel2.v1" *)
module rt_minimal_structured_panel2(inout wire [1:0] front,back); endmodule
// Composition bound to spec `configured.minimal.structured.compute_rack.v1`
// instantiating rt_minimal_structured_computer, rt_minimal_structured_fiber,
// rt_minimal_structured_panel2. Ports: inout [1:0] p.
(* rt_spec="configured.minimal.structured.compute_rack.v1" *)
module rt_minimal_structured_compute_rack(inout wire [1:0] p);
    wire [1:0] front,nic;
    rt_minimal_structured_panel2 panel(.front(front),.back(p));
    genvar n;
    generate for(n=0;n<2;n=n+1) begin:nodes
        rt_minimal_structured_computer node(.p(nic[n]));
        rt_minimal_structured_fiber cable(.a(nic[n]),.b(front[n]));
    end endgenerate
endmodule
// Composition instantiating rt_minimal_structured_fiber, rt_minimal_structured_leaf,
// rt_minimal_structured_panel1, rt_minimal_structured_panel2. Ports:
// inout [COMPUTE_RACKS-1:0] down; inout up. Parameters: COMPUTE_RACKS=2.
(* rt_spec=COMPUTE_RACKS==1 ? "configured.minimal.structured.leaf_rack1.v1" : "configured.minimal.structured.leaf_rack2.v1" *)
module rt_minimal_structured_leaf_rack #(parameter COMPUTE_RACKS=2)(inout wire [COMPUTE_RACKS-1:0] down,up);
    wire [COMPUTE_RACKS-1:0] front;
    wire [31:0] ports;
    generate if(COMPUTE_RACKS==1) begin:panel_scope
        rt_minimal_structured_panel1 panel(.front(front),.back(down));
    end else begin:panel_scope
        rt_minimal_structured_panel2 panel(.front(front),.back(down));
    end endgenerate
    rt_minimal_structured_leaf leaf(.p(ports));
    assign up=ports[16+:COMPUTE_RACKS];
    genvar r;
    generate for(r=0;r<COMPUTE_RACKS;r=r+1) begin:patches
        rt_minimal_structured_fiber cable(.a(front[r]),.b(ports[r]));
    end endgenerate
endmodule
// Composition bound to spec `configured.minimal.structured.row.v1` instantiating
// rt_minimal_structured_compute_rack, rt_minimal_structured_fiber,
// rt_minimal_structured_leaf_rack. Ports: inout [2*COMPUTE_RACKS-1:0] up. Parameters:
// COMPUTE_RACKS=2.
(* rt_spec="configured.minimal.structured.row.v1" *)
module rt_minimal_structured_compute_row #(parameter COMPUTE_RACKS=2)(inout wire [2*COMPUTE_RACKS-1:0] up);
    wire [2*COMPUTE_RACKS-1:0] endpoints,down;
    genvar r,l;
    generate
        for(r=0;r<COMPUTE_RACKS;r=r+1) begin:racks
            rt_minimal_structured_compute_rack rack(.p(endpoints[r*2+:2]));
        end
        for(l=0;l<2;l=l+1) begin:leaves
            rt_minimal_structured_leaf_rack #(.COMPUTE_RACKS(COMPUTE_RACKS)) rack(.down(down[l*COMPUTE_RACKS+:COMPUTE_RACKS]),.up(up[l*COMPUTE_RACKS+:COMPUTE_RACKS]));
            for(r=0;r<COMPUTE_RACKS;r=r+1) begin:trunks
                rt_minimal_structured_fiber #(.LENGTH_MM(5000)) cable(.a(endpoints[r*2+l]),.b(down[l*COMPUTE_RACKS+r]));
            end
        end
    endgenerate
endmodule
// Composition bound to spec `configured.minimal.structured.spine_rack.v1` instantiating
// rt_minimal_structured_spine. Ports: inout [31:0] p.
(* rt_spec="configured.minimal.structured.spine_rack.v1" *)
module rt_minimal_structured_spine_rack(inout wire [31:0] p);
    rt_minimal_structured_spine spine(.p(p));
endmodule
// Composition bound to spec `configured.minimal.structured.row.v1` instantiating
// rt_minimal_structured_spine_rack. Ports: inout [31:0] p.
(* rt_spec="configured.minimal.structured.row.v1" *)
module rt_minimal_structured_spine_row(inout wire [31:0] p);
    rt_minimal_structured_spine_rack rack(.p(p));
endmodule
// Composition bound to spec `configured.minimal.structured.hall.v1` instantiating
// rt_minimal_structured_compute_row, rt_minimal_structured_fiber,
// rt_minimal_structured_spine_row. Ports: none. Parameters: COMPUTE_RACKS=2. Invalid
// parameters elaborate rt_error_minimal_compute_racks_must_be_one_or_two.
(* rt_spec="configured.minimal.structured.hall.v1" *)
module rt_minimal_structured_hall #(parameter COMPUTE_RACKS=2);
    if(COMPUTE_RACKS<1 || COMPUTE_RACKS>2) begin:invalid_population
        rt_error_minimal_compute_racks_must_be_one_or_two fail();
    end
    wire [2*COMPUTE_RACKS-1:0] up;
    wire [31:0] spine;
    rt_minimal_structured_spine_row spine_row(.p(spine));
    genvar r,k;
    generate for(r=0;r<1;r=r+1) begin:rows
        rt_minimal_structured_compute_row #(.COMPUTE_RACKS(COMPUTE_RACKS)) row(.up(up));
    end
    for(k=0;k<2*COMPUTE_RACKS;k=k+1) begin:uplinks
        rt_minimal_structured_fiber #(.LENGTH_MM(10000)) cable(.a(up[k]),.b(spine[k]));
    end endgenerate
endmodule
// Composition bound to spec `configured.minimal.structured.datacenter.v1` instantiating
// rt_minimal_structured_hall. Ports: none. Parameters: COMPUTE_RACKS=2.
(* rt_spec="configured.minimal.structured.datacenter.v1" *)
module rt_minimal_structured_datacenter #(parameter COMPUTE_RACKS=2);
    rt_minimal_structured_hall #(.COMPUTE_RACKS(COMPUTE_RACKS)) HALL();
endmodule
