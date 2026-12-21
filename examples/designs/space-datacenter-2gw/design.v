// A faceted spherical radiator surrounds the payload. Pod +y points into space.
// COLUMNS=10 fills the 2 GW design. Smaller populations keep all 32 faces and both cores.
module design #(parameter COLUMNS=10);
    if (COLUMNS < 1 || COLUMNS > 10) begin: invalid
        rt_error_space_columns_must_be_1_to_10 bad();
    end
    space_shell #(.COLUMNS(COLUMNS)) shell();
endmodule

(* rt_spec="space.site.v1" *)
module space_shell #(parameter COLUMNS=10);
    wire [255:0] core_ports;
    genvar p, f, s;
    generate
        for (p=0; p<2; p=p+1) begin: hemispheres
            space_core core(.ports(core_ports[p*128+:128]));
        end
        for (f=0; f<32; f=f+1) begin: faces
            wire [7:0] up;
            space_pod #(.COLUMNS(COLUMNS), .ROWS(f<12 ? 4 : 6)) pod(.up(up));
            for (p=0; p<2; p=p+1) begin: planes
                for (s=0; s<4; s=s+1) begin: spokes
                    space_fiber #(.LENGTH_MM(650000)) radial(
                        .a(up[4*p+s]), .b(core_ports[p*128+s*32+f]));
                end
            end
        end
    endgenerate
endmodule

module space_core(inout wire [127:0] ports);
    genvar s;
    generate for (s=0; s<4; s=s+1) begin: spines
        space_spine_rack rack(.p(ports[s*32+:32]));
    end endgenerate
endmodule

// Each bank is a 1.1 MW aggregate endpoint. One physical NIC per plane.
// The same 64-port edge block leaves the unpopulated downlinks free on a pentagon.
module space_pod #(parameter ROWS=4, COLUMNS=10)(inout wire [7:0] up);
    // The surface is at local y=0. Every side bounds one triangular sector.
    space_radiator #(.SIDES(ROWS==4 ? 5 : 6)) surface();
    localparam BANKS=ROWS*COLUMNS;
    wire [2*BANKS-1:0] nic;
    genvar b, p, r, c;
    generate
        for (r=0; r<ROWS; r=r+1) begin: banks
            for (c=0; c<COLUMNS; c=c+1) begin: slots
                space_bank_rack rack(.p(nic[(r*COLUMNS+c)*2+:2]));
            end
        end
        for (p=0; p<2; p=p+1) begin: planes
            wire [59:0] down;
            space_edge_rack rack(.down(down), .up(up[p*4+:4]));
            for (b=0; b<BANKS; b=b+1) begin: drops
                space_fiber #(.LENGTH_MM(50000)) drop(.a(nic[b*2+p]), .b(down[b]));
            end
        end
    endgenerate
endmodule
