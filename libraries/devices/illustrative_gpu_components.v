// Authored illustrative capacities and CUDA ordinals; not a vendor product claim.
(* blackbox, rt_spec="illustrative.gpu-capacity.gpu.v1" *)
module rt_illustrative_gpu #(parameter CAPACITY_BYTES=-1, parameter ORDINAL=-1)(inout wire pcie); endmodule

// Composition bound to spec `illustrative.socket.v1` instantiating rt_cpu_package,
// rt_ddr_channel, rt_dimm, rt_illustrative_gpu, rt_nic, rt_nvme, rt_pcie_switch,
// rt_pcie_x16, rt_pcie_x4, rt_pcie_x8. Ports: inout uplink; inout peer. Parameters:
// GPU_COUNT=0, CAPACITY_BYTES=-1, ORDINAL=-1. Invalid parameters elaborate
// rt_error_socket_gpu_count_must_be_zero_or_one.
(* rt_spec="illustrative.socket.v1" *)
module rt_illustrative_gpu_socket #(parameter GPU_COUNT=0, parameter CAPACITY_BYTES=-1, parameter ORDINAL=-1)(inout wire uplink, peer);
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
            rt_illustrative_gpu #(.CAPACITY_BYTES(CAPACITY_BYTES),.ORDINAL(ORDINAL)) gpu(.pcie(gpu_pcie));
            rt_pcie_x16 gpu_link(.a(switch_gpu),.b(gpu_pcie));
        end else if(GPU_COUNT!=0) begin: invalid
            rt_error_socket_gpu_count_must_be_zero_or_one fail();
        end
    endgenerate
endmodule

// Composition instantiating rt_cpu_peer, rt_illustrative_gpu_socket. Ports:
// inout [1:0] uplink. Parameters: GPU_COUNT=0.
module rt_illustrative_gpu_computer_components #(parameter GPU_COUNT=0)(inout wire [1:0] uplink);
    wire [1:0] peers;
    genvar s;
    generate for(s=0;s<2;s=s+1) begin: sockets
        rt_illustrative_gpu_socket #(.GPU_COUNT(GPU_COUNT/2),.CAPACITY_BYTES(s==0 ? 64'd42949672960 : 64'd85899345920),.ORDINAL(s)) socket(.uplink(uplink[s]),.peer(peers[s]));
    end endgenerate
    rt_cpu_peer peer_link(.a(peers[0]),.b(peers[1]));
endmodule

// Composition bound to spec `illustrative.gpu-capacity.computer.v1` instantiating
// rt_illustrative_gpu_computer_components. Ports: inout [1:0] uplink. Parameters:
// GPU_COUNT=0. Invalid parameters elaborate
// rt_error_computer_gpu_count_must_be_zero_or_two.
(* rt_spec="illustrative.gpu-capacity.computer.v1" *)
module rt_illustrative_gpu_computer #(parameter GPU_COUNT=0)(inout wire [1:0] uplink);
    generate if(GPU_COUNT!=0 && GPU_COUNT!=2) begin: invalid
        rt_error_computer_gpu_count_must_be_zero_or_two fail();
    end endgenerate
    rt_illustrative_gpu_computer_components #(.GPU_COUNT(GPU_COUNT)) hardware(.uplink(uplink));
endmodule

