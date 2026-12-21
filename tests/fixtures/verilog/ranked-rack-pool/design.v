(* blackbox, rt_spec = "example.server.v1" *)
module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "face.switch.v1" *)
module leaf(inout wire p); endmodule
(* blackbox, rt_spec = "example.stock-a.v1" *)
module fiber(inout wire a, b); endmodule
(* rt_spec = "face.rack.v1" *)
module rack_type(inout wire export); leaf sw(.p(export)); endmodule
(* rt_spec = "face.row.v1" *)
module row_type(inout wire export); rack_type rack(.export(export)); endmodule
(* rt_spec = "example.site.v1" *)
module site;
    wire client_pin, leaf_pin;
    server client(.uplink(client_pin));
    row_type row(.export(leaf_pin));
    fiber cable(.a(client_pin), .b(leaf_pin));
endmodule
module design; site site(); endmodule
