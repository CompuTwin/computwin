// One LUMI-G electrical group. Group ordinals are zero-based. The site guide
// and the architecture course describe different ways to land four endpoints per node.
module design #(parameter GROUP=0, PAIRED=1);
    if (GROUP<0 || GROUP>23 || (PAIRED!=0 && PAIRED!=1)) begin: invalid
        rt_error_lumi_select_group_0_to_23_and_binary_pairing bad();
    end
    lumig_cabinet #(.BLADES(GROUP==23 ? 63 : 62), .PAIRED(PAIRED)) rack();
endmodule

(* rt_spec="lumig.cabinet.v1" *)
module lumig_cabinet #(parameter BLADES=62, PAIRED=1);
    // The first 31 ports on each Rosetta connect to every other local switch.
    // For i < j, switch i skips itself, so j occupies slot j-1 on that switch.
    wire [32*31-1:0] mesh;
    genvar c, i, j;
    for (c=0; c<8; c=c+1) begin: chassis
        // Only the counts are published. Pack the earlier chassis first.
        lumig_chassis #(.OCCUPIED(c<7 ? 8 : BLADES-56), .PAIRED(PAIRED))
            assembly(.mesh(mesh[c*(4*31)+:4*31]));
    end
    for (i=0; i<32; i=i+1) begin: switches
        for (j=i+1; j<32; j=j+1) begin: peers
            lumig_wire #(.LENGTH_MM(2000)) link(.a(mesh[i*31+j-1]), .b(mesh[j*31+i]));
        end
    end
endmodule

// A tray groups the front compute blades with the matching rear switch blades.
// Indices 0, 1, 2, 3 represent switch slots 1, 3, 5, 7 in the training diagram.
(* rt_spec="lumig.chassis.v1" *)
module lumig_chassis #(parameter OCCUPIED=8, PAIRED=1)(inout wire [4*31-1:0] mesh);
    wire [4*16-1:0] down;
    wire [4*17-1:0] external_ports;
    genvar s, b, n, g;
    for (s=0; s<4; s=s+1) begin: switches
        lumig_switch router(.p({external_ports[s*17+:17], down[s*16+:16], mesh[s*31+:31]}));
    end
    for (b=0; b<OCCUPIED; b=b+1) begin: blades
        for (n=0; n<2; n=n+1) begin: positions
            wire [3:0] nic;
            rt_lumig_node node(.p(nic));
            for (g=0; g<4; g=g+1) begin: modules
                // Both layouts use the same two positions per blade on each switch.
                localparam SWITCH=PAIRED ? 2*n+g/2 : g;
                localparam OFFSET=PAIRED ? g%2 : n;
                lumig_wire #(.LENGTH_MM(1000)) circuit(
                    .a(nic[g]), .b(down[SWITCH*16+2*b+OFFSET]));
            end
        end
    end
endmodule

(* blackbox, rt_spec="lumig.rosetta.v1" *)
module lumig_switch(inout wire [63:0] p); endmodule
(* blackbox, rt_spec="lumig.circuit.v1" *)
module lumig_wire #(parameter LENGTH_MM=0)(inout wire a, b); endmodule
