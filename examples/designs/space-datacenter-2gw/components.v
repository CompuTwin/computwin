// Each rack is one budget boundary including its support systems.
// All dimensions, rates and loads are scenario choices. There are no flight-qualified parts.
(* rt_spec="space.bank_rack.v1" *)
module space_bank_rack(inout wire [1:0] p);
    space_endpoint node(.p(p));
endmodule

(* rt_spec="space.edge_rack.v1" *)
module space_edge_rack(inout wire [59:0] down, inout wire [3:0] up);
    space_leaf leaf(.down(down), .up(up));
endmodule

(* rt_spec="space.spine_rack.v1" *)
module space_spine_rack(inout wire [31:0] p);
    space_spine spine(.p(p));
endmodule

(* blackbox, rt_spec="space.endpoint.v1" *)
module space_endpoint(inout wire [1:0] p); endmodule
(* blackbox, rt_spec="space.leaf.v1" *)
module space_leaf(inout wire [59:0] down, inout wire [3:0] up); endmodule
(* blackbox, rt_spec="space.spine.v1" *)
module space_spine(inout wire [31:0] p); endmodule
(* blackbox, rt_spec="space.fiber.v1" *)
module space_fiber #(parameter LENGTH_MM=0)(inout wire a, b); endmodule

(* rt_spec="space.radiator.v1" *)
module space_radiator #(parameter SIDES=5);
    genvar s;
    generate for (s=0; s<SIDES; s=s+1) begin: sectors
        space_sector panel();
    end endgenerate
endmodule

(* blackbox, rt_spec="space.sector.v1" *)
module space_sector; endmodule
