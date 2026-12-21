// Configured external faces; vendor scope is recorded separately from optic assumptions.

// Black-box leaf cell bound to spec `configured.hardware.computer.ethernet.v1`. Ports:
// inout [1:0] p.
(* blackbox, rt_spec="configured.hardware.computer.ethernet.v1" *) module rt_hardware_host_ethernet(inout wire [1:0] p); endmodule

// Black-box leaf cell bound to spec `configured.hardware.fiber.ethernet.v1`. Ports:
// inout a; inout b. Parameters: LENGTH_MM=2000.
(* blackbox, rt_spec="configured.hardware.fiber.ethernet.v1" *) module rt_hardware_fiber_ethernet #(parameter LENGTH_MM=2000)(inout wire a,b); endmodule

// Black-box leaf cell bound to spec `configured.hardware.computer.infiniband.v1`.
// Ports: inout [1:0] p.
(* blackbox, rt_spec="configured.hardware.computer.infiniband.v1" *) module rt_hardware_host_infiniband(inout wire [1:0] p); endmodule

// Black-box leaf cell bound to spec `configured.hardware.fiber.infiniband.v1`. Ports:
// inout a; inout b. Parameters: LENGTH_MM=2000.
(* blackbox, rt_spec="configured.hardware.fiber.infiniband.v1" *) module rt_hardware_fiber_infiniband #(parameter LENGTH_MM=2000)(inout wire a,b); endmodule

// Black-box leaf cell bound to spec `configured.hardware.nvidia-sn5600.leaf.v1`. Ports:
// inout [127:0] p.
(* blackbox, rt_spec="configured.hardware.nvidia-sn5600.leaf.v1" *) module rt_nvidia_sn5600_leaf(inout wire [127:0] p); endmodule

// Black-box leaf cell bound to spec `configured.hardware.nvidia-sn5600.spine.v1`.
// Ports: inout [127:0] p.
(* blackbox, rt_spec="configured.hardware.nvidia-sn5600.spine.v1" *) module rt_nvidia_sn5600_spine(inout wire [127:0] p); endmodule

// Black-box leaf cell bound to spec `configured.hardware.nvidia-qm9700.leaf.v1`. Ports:
// inout [63:0] p.
(* blackbox, rt_spec="configured.hardware.nvidia-qm9700.leaf.v1" *) module rt_nvidia_qm9700_leaf(inout wire [63:0] p); endmodule

// Black-box leaf cell bound to spec `configured.hardware.nvidia-qm9700.spine.v1`.
// Ports: inout [63:0] p.
(* blackbox, rt_spec="configured.hardware.nvidia-qm9700.spine.v1" *) module rt_nvidia_qm9700_spine(inout wire [63:0] p); endmodule

// Black-box leaf cell bound to spec `configured.hardware.arista-7060x6-64pe.leaf.v1`.
// Ports: inout [127:0] p.
(* blackbox, rt_spec="configured.hardware.arista-7060x6-64pe.leaf.v1" *) module rt_arista_7060x6_64pe_leaf(inout wire [127:0] p); endmodule

// Black-box leaf cell bound to spec `configured.hardware.arista-7060x6-64pe.spine.v1`.
// Ports: inout [127:0] p.
(* blackbox, rt_spec="configured.hardware.arista-7060x6-64pe.spine.v1" *) module rt_arista_7060x6_64pe_spine(inout wire [127:0] p); endmodule

// Black-box leaf cell bound to spec `configured.hardware.cisco-n9364e-sg2-o.leaf.v1`.
// Ports: inout [127:0] p.
(* blackbox, rt_spec="configured.hardware.cisco-n9364e-sg2-o.leaf.v1" *) module rt_cisco_n9364e_sg2_o_leaf(inout wire [127:0] p); endmodule

// Black-box leaf cell bound to spec `configured.hardware.cisco-n9364e-sg2-o.spine.v1`.
// Ports: inout [127:0] p.
(* blackbox, rt_spec="configured.hardware.cisco-n9364e-sg2-o.spine.v1" *) module rt_cisco_n9364e_sg2_o_spine(inout wire [127:0] p); endmodule

// Black-box leaf cell bound to spec `configured.hardware.computer.sn5600.v1`. Ports:
// inout [1:0] p.
(* blackbox, rt_spec="configured.hardware.computer.sn5600.v1" *) module rt_hardware_host_sn5600(inout wire [1:0] p); endmodule
