// Structural inventory primitives. Ports denote physical attachment points;
// they do not simulate signals, packet forwarding, or device behavior.
(* blackbox, rt_kind = "compute", rt_port_prefix = "nic" *)
module rt_compute #(parameter NICS = 1, HEIGHT_U = 1) (
    inout wire [NICS-1:0] nic
);
endmodule

(* blackbox, rt_kind = "switch", rt_port_prefix = "p" *)
module rt_switch #(parameter PORTS = 16, HEIGHT_U = 1) (
    inout wire [PORTS-1:0] p
);
endmodule

// Unknown internal connectivity is represented by no connections.
(* blackbox *) module rt_component;
endmodule

(* blackbox, rt_internal_kind = "nic" *)
module rt_nic(inout wire fabric);
endmodule

// An explicit cable is an inventory object with TWO distinct attachment nets.
// A plain shared HDL net alone does not assert that a physical cable exists.
(* blackbox, rt_kind = "cable", rt_medium = "fiber",
   rt_connector = "LcDuplex" *)
module rt_fiber #(parameter LENGTH_MM = 2000, STRANDS = 2) (
    inout wire a, b
);
endmodule
