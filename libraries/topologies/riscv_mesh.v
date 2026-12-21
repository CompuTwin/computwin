// Source-correspondent functional mesh: x increases east, y increases north.
// ingress at (0,0) is an authored discovery/transport anchor for the host
// bank-select mux, NOT an RTL CPU port or a physical traffic route via core0.
// Each bidirectional edge projects functional adjacency of the separate RTL
// request/response fabrics; it is not an electrical wire or a packet-level model.
// No link rate, latency, electrical interface or routed timing is asserted.
module rt_riscv_mesh(inout wire ingress);
    wire [127:0] east, west, north, south, memory, bank;
    genvar x,y;
    generate for(y=0;y<8;y=y+1) begin:rows
        for(x=0;x<16;x=x+1) begin:columns
            if(x==0 && y==0) begin:entry
                rt_riscv_core core(.east(east[y*16+x]),.west(west[y*16+x]),
                    .north(north[y*16+x]),.south(south[y*16+x]),
                    .memory(memory[y*16+x]),.ingress(ingress));
            end else begin:ordinary
                wire unused_ingress;
                rt_riscv_core core(.east(east[y*16+x]),.west(west[y*16+x]),
                    .north(north[y*16+x]),.south(south[y*16+x]),
                    .memory(memory[y*16+x]),.ingress(unused_ingress));
            end
            rt_riscv_bank bank(.memory(bank[y*16+x]));
            rt_riscv_bank_link local_memory(.a(memory[y*16+x]),.b(bank[y*16+x]));
            if(x<15) begin:horizontal
                rt_riscv_mesh_link edge(.a(east[y*16+x]),.b(west[y*16+x+1]));
            end
            if(y<7) begin:vertical
                rt_riscv_mesh_link edge(.a(north[y*16+x]),.b(south[(y+1)*16+x]));
            end
        end
    end endgenerate
endmodule
