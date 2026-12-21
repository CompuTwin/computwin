// Illustrative chip inventory. Counts and interfaces are authored fixture facts.
(* blackbox, rt_spec="illustrative.core.v1" *) module rt_core; endmodule
(* blackbox, rt_spec="illustrative.dram.v1" *) module rt_dram(inout wire memory); endmodule
(* blackbox, rt_spec="illustrative.gpu.v1" *) module rt_gpu(inout wire pcie); endmodule
(* blackbox, rt_spec="illustrative.nic.v1" *) module rt_nic(inout wire pcie, uplink); endmodule
(* blackbox, rt_spec="illustrative.nvme_controller.v1" *) module rt_nvme_controller(inout wire pcie); endmodule
(* blackbox, rt_spec="illustrative.pcie_switch.v1" *) module rt_pcie_switch(inout wire upstream, nic, nvme, gpu); endmodule
(* blackbox, rt_spec="illustrative.asic32.v1" *) module rt_asic32(inout wire [31:0] p); endmodule

// Black-box leaf cell bound to spec `illustrative.pcie_x16.v1`. Ports: inout a;
// inout b.
(* blackbox, rt_spec="illustrative.pcie_x16.v1" *) module rt_pcie_x16(inout wire a, b); endmodule
// Black-box leaf cell bound to spec `illustrative.pcie_x8.v1`. Ports: inout a; inout b.
(* blackbox, rt_spec="illustrative.pcie_x8.v1" *) module rt_pcie_x8(inout wire a, b); endmodule
// Black-box leaf cell bound to spec `illustrative.pcie_x4.v1`. Ports: inout a; inout b.
(* blackbox, rt_spec="illustrative.pcie_x4.v1" *) module rt_pcie_x4(inout wire a, b); endmodule
// Black-box leaf cell bound to spec `illustrative.cpu_peer.v1`. Ports: inout a;
// inout b.
(* blackbox, rt_spec="illustrative.cpu_peer.v1" *) module rt_cpu_peer(inout wire a, b); endmodule
// Black-box leaf cell bound to spec `illustrative.ddr_channel.v1`. Ports: inout a;
// inout b.
(* blackbox, rt_spec="illustrative.ddr_channel.v1" *) module rt_ddr_channel(inout wire a, b); endmodule
// Black-box leaf cell bound to spec `illustrative.dimm_bus.v1`. Ports: inout host;
// inout [7:0] chips.
(* blackbox, rt_spec="illustrative.dimm_bus.v1" *) module rt_dimm_bus(inout wire host, inout wire [7:0] chips); endmodule

// Composition bound to spec `illustrative.cpu_die.v1` instantiating rt_core. Ports:
// inout peer; inout pcie; inout [3:0] memory.
(* rt_spec="illustrative.cpu_die.v1" *)
module rt_cpu_die(inout wire peer, pcie, inout wire [3:0] memory);
    genvar c;
    generate for(c=0;c<8;c=c+1) begin: cores
        rt_core core();
    end endgenerate
endmodule

// Composition bound to spec `illustrative.cpu_package.v1` instantiating rt_cpu_die.
// Ports: inout peer; inout pcie; inout [3:0] memory.
(* rt_spec="illustrative.cpu_package.v1" *)
module rt_cpu_package(inout wire peer, pcie, inout wire [3:0] memory);
    rt_cpu_die die(.peer(peer),.pcie(pcie),.memory(memory));
endmodule

// Composition bound to spec `illustrative.dimm.v1` instantiating rt_dimm_bus, rt_dram.
// Ports: inout channel.
(* rt_spec="illustrative.dimm.v1" *)
module rt_dimm(inout wire channel);
    wire [7:0] dram_ports;
    rt_dimm_bus bus(.host(channel),.chips(dram_ports));
    genvar d;
    generate for(d=0;d<8;d=d+1) begin: packages
        rt_dram dram(.memory(dram_ports[d]));
    end endgenerate
endmodule

// Composition bound to spec `illustrative.nvme.v1` instantiating rt_nvme_controller.
// Ports: inout pcie.
(* rt_spec="illustrative.nvme.v1" *)
module rt_nvme(inout wire pcie);
    rt_nvme_controller controller(.pcie(pcie));
endmodule

// Composition bound to spec `illustrative.socket.v1` instantiating rt_cpu_package,
// rt_ddr_channel, rt_dimm, rt_gpu, rt_nic, rt_nvme, rt_pcie_switch, rt_pcie_x16,
// rt_pcie_x4, rt_pcie_x8. Ports: inout uplink; inout peer. Parameters: GPU_COUNT=0.
// Invalid parameters elaborate rt_error_socket_gpu_count_must_be_zero_or_one.
(* rt_spec="illustrative.socket.v1" *)
module rt_socket #(parameter GPU_COUNT=0)(inout wire uplink, peer);
    wire cpu_pcie, switch_upstream, switch_nic, nic_pcie;
    wire switch_nvme, nvme_pcie, switch_gpu;
    wire [3:0] cpu_memory, dimm_memory;
    rt_cpu_package cpu(.peer(peer),.pcie(cpu_pcie),.memory(cpu_memory));
    rt_pcie_switch pcie_switch(.upstream(switch_upstream),.nic(switch_nic),.nvme(switch_nvme),.gpu(switch_gpu));
    rt_nic nic(.pcie(nic_pcie),.uplink(uplink));
    rt_nvme nvme(.pcie(nvme_pcie));
    rt_pcie_x16 upstream(.a(cpu_pcie),.b(switch_upstream));
    rt_pcie_x8 nic_link(.a(switch_nic),.b(nic_pcie));
    rt_pcie_x4 nvme_link(.a(switch_nvme),.b(nvme_pcie));
    genvar d;
    generate
        for(d=0;d<4;d=d+1) begin: dimms
            rt_dimm dimm(.channel(dimm_memory[d]));
            rt_ddr_channel channel(.a(cpu_memory[d]),.b(dimm_memory[d]));
        end
        if(GPU_COUNT==1) begin: with_gpu
            wire gpu_pcie;
            rt_gpu gpu(.pcie(gpu_pcie));
            rt_pcie_x16 gpu_link(.a(switch_gpu),.b(gpu_pcie));
        end else if(GPU_COUNT!=0) begin: invalid
            rt_error_socket_gpu_count_must_be_zero_or_one fail();
        end
    endgenerate
endmodule

// Composition instantiating rt_cpu_peer, rt_socket. Ports: inout [1:0] uplink.
// Parameters: GPU_COUNT=0.
module rt_computer_components #(parameter GPU_COUNT=0)(inout wire [1:0] uplink);
    wire [1:0] peers;
    genvar s;
    generate for(s=0;s<2;s=s+1) begin: sockets
        rt_socket #(.GPU_COUNT(GPU_COUNT/2)) socket(.uplink(uplink[s]),.peer(peers[s]));
    end endgenerate
    rt_cpu_peer peer_link(.a(peers[0]),.b(peers[1]));
endmodule

// Composition bound to spec `illustrative.computer.v1` instantiating
// rt_computer_components. Ports: inout [1:0] uplink. Parameters: GPU_COUNT=0. Invalid
// parameters elaborate rt_error_computer_gpu_count_must_be_zero_or_two.
(* rt_spec="illustrative.computer.v1" *)
module rt_computer #(parameter GPU_COUNT=0)(inout wire [1:0] uplink);
    generate if(GPU_COUNT!=0 && GPU_COUNT!=2) begin: invalid
        rt_error_computer_gpu_count_must_be_zero_or_two fail();
    end endgenerate
    rt_computer_components #(.GPU_COUNT(GPU_COUNT)) hardware(.uplink(uplink));
endmodule

// Composition instantiating rt_asic32. Ports: inout [31:0] p. Parameters:
// TOR_PROFILE=0.
(* rt_spec=TOR_PROFILE == 0 ? "illustrative.tor32.v1" : "illustrative.tor32.roomy.v1" *)
module rt_tor32 #(parameter TOR_PROFILE=0)(inout wire [31:0] p);
    rt_asic32 asic(.p(p));
endmodule
// Composition bound to spec `illustrative.spine32.v1` instantiating rt_asic32. Ports:
// inout [31:0] p.
(* rt_spec="illustrative.spine32.v1" *)
module rt_spine32(inout wire [31:0] p);
    rt_asic32 asic(.p(p));
endmodule
