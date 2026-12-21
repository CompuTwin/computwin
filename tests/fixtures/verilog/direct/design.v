(* blackbox, rt_spec = "example.server.v1" *)
module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.fiber.v1" *)
module fiber(inout wire a, b); endmodule
module design;
    wire left_end, right_end;
    server left(.uplink(left_end));
    server right(.uplink(right_end));
    fiber cable(.a(left_end), .b(right_end));
endmodule
