// One 800G computer and one switch in one rack, joined by two four-lane MPO8 cables: eight logical lane connections share two cables.
(* blackbox, rt_spec="ltd.computer.v1" *) module ltd_computer(inout wire [7:0] p); endmodule
(* blackbox, rt_spec="ltd.leaf.v1" *) module ltd_leaf(inout wire [7:0] p); endmodule
(* blackbox, rt_spec="ltd.cable.v1" *) module ltd_cable(inout wire [3:0] a, b); endmodule
(* rt_spec="ltd.rack.v1" *) module ltd_rack;
    wire [7:0] t, u;
    ltd_computer node(.p(t));
    ltd_leaf leaf(.p(u));
    genvar f;
    generate for (f = 0; f < 2; f = f + 1) begin: faces
        ltd_cable cable(.a(t[f*4 +: 4]), .b(u[f*4 +: 4]));
    end endgenerate
endmodule
module design;
    ltd_rack RACK();
endmodule
