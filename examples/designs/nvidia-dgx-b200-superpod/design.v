// One compute SU of the DGX B200 SuperPOD reference architecture (Table 4).
// The UFM reservation removes a *system*, not a GPU from every node.
// Fabric index is the rail number. Rack packing, port order and stock are configured.
module design;
    b200_su unit();
endmodule

module b200_su;
    wire [247:0] nics;
    wire [511:0] leaf;
    wire [255:0] spine;
    wire [3:0] ufm;
    b200_network_rack network(.leaves(leaf), .spines(spine), .ufm(ufm));
    genvar r, n, s, k;
    generate
        for (r=0; r<8; r=r+1) begin: racks
            b200_rack #(.NODES(r==7 ? 3 : 4)) rack(
                .p(nics[r*32+:(r==7 ? 24 : 32)]));
        end
        for (r=0; r<8; r=r+1) begin: rails
            for (n=0; n<31; n=n+1) begin: hosts
                rt_hardware_fiber_infiniband #(.LENGTH_MM(15000)) patch(
                    .a(nics[n*8+r]), .b(leaf[64*r+n]));
            end
            // Ports 32..63 go north. Every spine receives eight links per leaf.
            for (s=0; s<4; s=s+1) begin: spines
                for (k=0; k<8; k=k+1) begin: parallel_links
                    rt_hardware_fiber_infiniband #(.LENGTH_MM(8000)) trunk(
                        .a(leaf[r*64+32+s*8+k]), .b(spine[s*64+r*8+k]));
                end
            end
        end
        for (k=0; k<4; k=k+1) begin: control
            rt_hardware_fiber_infiniband #(.LENGTH_MM(8000)) lead(
                .a(ufm[k]), .b(leaf[k*64+31]));
        end
    endgenerate
endmodule

(* rt_spec="b200.rack.v1" *)
module b200_rack #(parameter NODES=4)(inout wire [NODES*8-1:0] p);
    genvar i;
    generate for (i=0; i<NODES; i=i+1) begin: hosts
        dgx_b200 node(.p(p[i*8+:8]));
    end endgenerate
endmodule

// Four UFM connections grouped into two peers. This support rack is a layout choice.
(* rt_spec="b200.rack.v1" *)
module b200_network_rack(inout wire [511:0] leaves, inout wire [255:0] spines, inout wire [3:0] ufm);
    genvar i;
    generate
        for (i=0; i<8; i=i+1) begin: rails
            b200_leaf edge_switch(.p(leaves[i*64+:64]));
        end
        for (i=0; i<4; i=i+1) begin: cores
            b200_spine core(.p(spines[i*64+:64]));
        end
        for (i=0; i<2; i=i+1) begin: managers
            b200_ufm peer(.p(ufm[2*i+:2]));
        end
    endgenerate
endmodule
