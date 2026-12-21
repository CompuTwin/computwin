// AWS Neuron 2.34 Trn3 UltraServer. GEN selects a system, not a chip generation.
// Peer links join identical server and chip positions across the two racks.
module design #(parameter GEN=2);
    localparam PER_RACK=GEN==2 ? 72 : 32;
    wire [PER_RACK-1:0] a,b;
    genvar i;
    generate
        if (GEN!=1 && GEN!=2) begin: invalid
            rt_error_choose_trn3_generation_1_or_2 fail();
        end
        trn3_rack #(.GEN(GEN)) left(.peers(a)), right(.peers(b));
        for (i=0; i<PER_RACK; i=i+1) begin: peers
            rt_parallel_adjacency cross_rack(.a(a[i]), .b(b[i]));
        end
    endgenerate
endmodule

(* rt_spec="trn3.rack.v1" *)
module trn3_rack #(parameter GEN=2)(inout wire [(GEN==2 ? 72 : 32)-1:0] peers);
    localparam SERVERS=GEN==2 ? 18 : 2;
    localparam CHIPS=GEN==2 ? 4 : 16;
    localparam RADIX=GEN==2 ? 36 : 32;
    wire [SERVERS*CHIPS-1:0] uplinks, ports;
    genvar s,c,k;
    generate
        for (k=0; k<(GEN==2 ? 2 : 1); k=k+1) begin: switches
            trn3_switch #(.RADIX(RADIX)) sw(.p(ports[k*RADIX+:RADIX]));
        end
        for (s=0; s<SERVERS; s=s+1) begin: servers
            trn3_server #(.GEN(GEN)) host(
                .peers(peers[s*CHIPS+:CHIPS]), .uplinks(uplinks[s*CHIPS+:CHIPS]));
            // Gen2 assigns [0,1] to switch 0 and [2,3] to switch 1 in every server.
            for (c=0; c<CHIPS; c=c+1) begin: chips
                rt_parallel_adjacency to_switch(.a(uplinks[s*CHIPS+c]),
                    .b(ports[GEN==2 ? (c/2)*RADIX+2*s+c%2 : s*CHIPS+c]));
            end
        end
    endgenerate
endmodule

module trn3_server #(parameter GEN=2)(inout wire [(GEN==2 ? 4 : 16)-1:0] peers, uplinks);
    localparam CHIPS=GEN==2 ? 4 : 16;
    wire [CHIPS-1:0] local_ports;
    genvar i;
    generate
        for (i=0; i<CHIPS; i=i+1) begin: chips
            wire inject;
            trn3_chip node(.p(inject));
            // Local reach across a chip's three interfaces is a logical proxy.
            rt_parallel_site #(.DEGREE(3)) fabric(.endpoint(inject),
                .neighbor({peers[i], uplinks[i], local_ports[i]}));
        end
        if (GEN==1) begin: paired
            for (i=0; i<8; i=i+1) begin: pairs
                rt_parallel_adjacency direct(.a(local_ports[2*i]), .b(local_ports[2*i+1]));
            end
        end else begin: switched
            wire [3:0] ports;
            trn3_switch #(.RADIX(4)) sw(.p(ports));
            for (i=0; i<4; i=i+1) begin: links
                rt_parallel_adjacency to_switch(.a(local_ports[i]), .b(ports[i]));
            end
        end
    endgenerate
endmodule

(* rt_spec="trn3.chip.v1" *)
module trn3_chip(inout wire p);
    trn3_hbm hbm();
    genvar c;
    generate
        for (c=0; c<8; c=c+1) begin: compute
            trn3_nc core();
        end
        for (c=0; c<16; c=c+1) begin: collectives
            trn3_cc core();
        end
    endgenerate
endmodule
(* blackbox, rt_spec="trn3.switch.v1" *)
module trn3_switch #(parameter RADIX=4)(inout wire [RADIX-1:0] p); endmodule
(* blackbox, rt_spec="trn3.hbm.v1" *) module trn3_hbm; endmodule
(* blackbox, rt_spec="trn3.neuroncore.v1" *) module trn3_nc; endmodule
(* blackbox, rt_spec="trn3.cc.v1" *) module trn3_cc; endmodule
