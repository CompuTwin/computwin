// Illustrative power equipment; facts live in specifications/configured/illustrative-power.json.
// Power is authored as connections: a source has power-out terminals (Verilog `output`), a load has
// power-in terminals (`input`), a converter has both, and a rt_power_cord joins one output to one
// input. `computwin validate` then checks the budget (P1), the voltage match (P2) and that every
// required power-in has a cord (P3). Declare "bundled:specifications/configured/illustrative-power.json"
// in design.json. To ask what loses power when a feed or PDU fails, put the feed outputs and the
// loads' power-in terminals in one reachability domain (create_network_domain, then
// RT_REACHABILITY_TERMINALS) and run `computwin simulate GRAPH --fail-vertex PATH`.

// Utility feed (source): four circuits out[3:0], each 207-253 V and limited to 63 A.
// Ports: output [3:0] out. Connect each circuit to a PDU feed with rt_power_cord.
(* blackbox, rt_spec = "illustrative.power.feed.v1" *)
module rt_power_feed(output wire [3:0] out); endmodule

// PDU (converter, forwards power, current-limited): feed in is limited to 32 A and each of six outlets
// out[5:0] to 10 A, so the budget check fails when the servers behind it draw more.
// Ports: input feed; output [5:0] out.
(* blackbox, rt_spec = "illustrative.power.pdu.v1" *)
module rt_pdu(input wire feed, output wire [5:0] out); endmodule

// Server PSU (converter): AC in (limited to 6 A) to a 12 V DC out (limited to 70 A).
// Ports: input ac; output dc.
(* blackbox, rt_spec = "illustrative.power.server-psu.v1" *)
module rt_server_psu(input wire ac, output wire dc); endmodule

// Power cord (two-port connection, copper, rated 32 A): joins a power output to a power input.
// Ports: inout a; inout b. Parameters: LENGTH_MM=0.
(* blackbox, rt_spec = "illustrative.power.cord.v1" *)
module rt_power_cord #(parameter LENGTH_MM = 0)(inout wire a, b); endmodule

// Server with two ethernet ports and two redundant power inputs (800 W configured draw).
// Ports: uplink[0] and uplink[1] are nic0 and nic1; ac[0] and ac[1] are the two power inputs.
// Cable ac[0] and ac[1] to different feeds and the server keeps power when either fails.
(* blackbox, rt_spec = "illustrative.power.server.v1" *)
module rt_powered_server(inout wire [1:0] uplink, input wire [1:0] ac); endmodule

// 16-port leaf switch with two redundant power inputs (150 W configured draw).
// Ports: p[15:0] are the ethernet ports; ac[0] and ac[1] are the two power inputs.
// Cable ac[0] and ac[1] to different feeds and the switch keeps power when either fails.
(* blackbox, rt_spec = "illustrative.power.leaf16.v1" *)
module rt_powered_leaf16(inout wire [15:0] p, input wire [1:0] ac); endmodule
