// The functional chip contract is specifications/riscv/mesh128-contract.json.
// These are structural wrappers, never behavioral RTL or hardware timing claims.
(* blackbox, rt_spec="riscv.mesh128.core.v1" *)
module rt_riscv_core(inout wire east,west,north,south,memory,ingress); endmodule
// 32 KiB local bank from specifications/riscv/mesh128-contract.json; no rate or power claim.
(* blackbox, rt_spec="riscv.mesh128.bank.v1" *)
module rt_riscv_bank(inout wire memory); endmodule
// Functional directional mesh adjacency from the pinned mesh128 contract; no physical link timing.
(* blackbox, rt_spec="riscv.mesh128.mesh-link.v1" *)
module rt_riscv_mesh_link(inout wire a,b); endmodule
// Explicit core-to-local-bank ownership from the pinned mesh128 contract.
(* blackbox, rt_spec="riscv.mesh128.bank-link.v1" *)
module rt_riscv_bank_link(inout wire a,b); endmodule
// Fixed 16 by 8, 128-core chip from the pinned mesh128 contract; ingress is an authored host-mux anchor.
(* rt_spec="riscv.mesh128.chip.v1" *)
module rt_riscv_chip(inout wire ingress);
    rt_riscv_mesh mesh(.ingress(ingress));
endmodule

// Proposed standalone-chip attachment. This is NOT the FPGA U250/XDMA shell,
// nor an RTL PCIe endpoint, coherent host memory, or a bandwidth assertion.
(* blackbox, rt_spec="configured.riscv-demo.root.v1" *)
module rt_riscv_demo_root(inout wire chip0,chip1,nic); endmodule
// Authored demo PCIe-to-host adapter; no corresponding physical RTL endpoint is asserted.
(* blackbox, rt_spec="configured.riscv-demo.bridge.v1" *)
module rt_riscv_demo_bridge(inout wire pcie,host); endmodule
// Authored demo network adapter with unknown physical throughput and power.
(* blackbox, rt_spec="configured.riscv-demo.nic.v1" *)
module rt_riscv_demo_nic(inout wire pcie,inout wire network); endmodule
// Authored demo PCIe attachment; generation, width and bandwidth remain unknown.
(* blackbox, rt_spec="configured.riscv-demo.pcie-link.v1" *)
module rt_riscv_demo_pcie_link(inout wire a,b); endmodule
// Authored stopped-chip host-bank access attachment; not a CPU physical host port.
(* blackbox, rt_spec="configured.riscv-demo.host-link.v1" *)
module rt_riscv_demo_host_link(inout wire a,b); endmodule
// Authored demo cable with configured millimetre length; no vendor bandwidth or reach claim.
(* blackbox, rt_spec="configured.riscv-demo.cable.v1" *)
module rt_riscv_demo_cable #(parameter LENGTH_MM=3000)(inout wire a,b); endmodule

// Authored six-port demo switch; four board terminals and two inter-rack terminals.
(* blackbox, rt_spec="configured.riscv-demo.switch.v1" *)
module rt_riscv_demo_switch(inout wire [5:0] network); endmodule

// Authored board population of one or two fixed 128-core chips with modeled adapters.
(* rt_spec="configured.riscv-demo.board.v1" *)
module rt_riscv_demo_board #(parameter CHIPS=2)(inout wire network);
    wire [1:0] root_chips;
    wire root_nic,nic_pcie;
    rt_riscv_demo_root root(.chip0(root_chips[0]),.chip1(root_chips[1]),.nic(root_nic));
    rt_riscv_demo_nic nic(.pcie(nic_pcie),.network(network));
    rt_riscv_demo_pcie_link nic_attachment(.a(root_nic),.b(nic_pcie));
    genvar c;
    for(c=0;c<CHIPS;c=c+1) begin:chips
        wire pcie,host,ingress;
        rt_riscv_chip chip(.ingress(ingress));
        rt_riscv_demo_bridge adapter(.pcie(pcie),.host(host));
        rt_riscv_demo_pcie_link attachment(.a(root_chips[c]),.b(pcie));
        rt_riscv_demo_host_link control(.a(host),.b(ingress));
    end
endmodule
// Authored computer owner of one board; CHIPS is configured in the range one to two.
(* rt_spec="configured.riscv-demo.computer.v1" *)
module rt_riscv_demo_computer #(parameter CHIPS=2)(inout wire network);
    rt_riscv_demo_board #(.CHIPS(CHIPS)) board(.network(network));
endmodule
// Authored tray containing one or two boards, each with one or two chips.
(* rt_spec="configured.riscv-demo.tray.v1" *)
module rt_riscv_demo_tray #(parameter BOARDS=2,CHIPS=2)(inout wire [BOARDS-1:0] network);
    genvar b;
    for(b=0;b<BOARDS;b=b+1) begin:boards
        rt_riscv_demo_computer #(.CHIPS(CHIPS)) computer(.network(network[b]));
    end
endmodule
// Authored rack with one or two trays and one or two boards per tray; configured network wiring.
(* rt_spec="configured.riscv-demo.rack.v1" *)
module rt_riscv_demo_rack #(parameter TRAYS=2,BOARDS=2,CHIPS=2)(inout wire left,right);
    wire [TRAYS*BOARDS-1:0] network;
    wire [5:0] switched;
    rt_riscv_demo_switch network_switch(.network(switched));
    assign left=switched[4];
    assign right=switched[5];
    genvar t,b;
    for(t=0;t<TRAYS;t=t+1) begin:trays
        rt_riscv_demo_tray #(.BOARDS(BOARDS),.CHIPS(CHIPS)) tray(.network(network[t*BOARDS+:BOARDS]));
    end
    for(b=0;b<TRAYS*BOARDS;b=b+1) begin:links
        rt_riscv_demo_cable board_network(.a(network[b]),.b(switched[b]));
    end
endmodule
// Authored datacenter: each population parameter is one or two; geometry/counts are demo assumptions.
(* rt_spec="configured.riscv-demo.datacenter.v1" *)
module rt_riscv_demo_datacenter #(parameter RACKS=2,TRAYS=2,BOARDS=2,CHIPS=2);
    wire [RACKS-1:0] left,right;
    genvar r;
    if(RACKS<1 || RACKS>2 || TRAYS<1 || TRAYS>2 || BOARDS<1 || BOARDS>2 || CHIPS<1 || CHIPS>2) begin:invalid
        rt_error_riscv_demo_population_out_of_range fail();
    end
    for(r=0;r<RACKS;r=r+1) begin:racks
        rt_riscv_demo_rack #(.TRAYS(TRAYS),.BOARDS(BOARDS),.CHIPS(CHIPS)) rack(.left(left[r]),.right(right[r]));
        rt_riscv_demo_cable #(.LENGTH_MM(6000)) cross_rack(.a(right[r]),.b(left[(r+1)%RACKS]));
    end
endmodule
