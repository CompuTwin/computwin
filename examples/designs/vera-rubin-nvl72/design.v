// NVIDIA Vera Rubin NVL72, one scalable unit of the E/W fabric.
// RACKS=1 or 2 is a reduced experiment, not a second NVIDIA reference design.
module design #(parameter RACKS=3);
    if (RACKS<1 || RACKS>3) begin: invalid
        rt_error_vr_requires_one_to_three_racks fail();
    end
    vr_su #(.RACKS(RACKS)) unit();
endmodule

module vr_su #(parameter RACKS=3);
    localparam HOSTS=18*RACKS;
    wire [HOSTS*8-1:0] nic;
    genvar r, p, g, t;
    generate
        for (r=0; r<RACKS; r=r+1) begin: compute
            vr_rack rack(.nic(nic[r*144+:144]));
        end
        for (p=0; p<2; p=p+1) begin: planes
            wire [HOSTS*4-1:0] inputs;
            vr_network_rack #(.HOSTS(HOSTS)) rack(.down(inputs));
            for (g=0; g<4; g=g+1) begin: rails
                for (t=0; t<HOSTS; t=t+1) begin: hosts
                    // GPU position g always reaches leaf g in each plane.
                    vr_fiber #(.LENGTH_MM(15000)) patch(
                        .a(nic[t*8+g*2+p]), .b(inputs[HOSTS*g+t]));
                end
            end
        end
    endgenerate
endmodule

// At 54 trays each leaf uses 54 host ports and 2 x 27 northbound ports.
// Spine s receives the same number of links from all four leaf switches.
// A populated OSFP carries two circuits. Keep spare ports outside those cages.
(* rt_spec="vr.network_rack.v1" *)
module vr_network_rack #(parameter HOSTS=54)(inout wire [HOSTS*4-1:0] down);
    localparam PARALLEL=HOSTS/2;
    wire [4*HOSTS-1:0] spine;
    genvar l, s, k;
    generate
        for (s=0; s<2; s=s+1) begin: spines
            vr_spine #(.CAGES(HOSTS), .SPARE(128-2*HOSTS)) sw(.p(spine[2*HOSTS*s+:2*HOSTS]));
        end
        for (l=0; l<4; l=l+1) begin: leaves
            wire [2*HOSTS-1:0] ports;
            assign ports[HOSTS-1:0]=down[l*HOSTS+:HOSTS];
            vr_leaf #(.CAGES(HOSTS), .SPARE(128-2*HOSTS)) sw(.p(ports));
            for (s=0; s<2; s=s+1) begin: cores
                for (k=0; k<PARALLEL; k=k+1) begin: links
                    vr_fiber #(.LENGTH_MM(5000)) isl(
                        .a(ports[HOSTS+s*PARALLEL+k]), .b(spine[2*HOSTS*s+l*PARALLEL+k]));
                end
            end
        end
    endgenerate
endmodule

(* blackbox, rt_spec="vr.leaf.v1" *)
module vr_leaf#(parameter CAGES=54, SPARE=20)(
    inout wire [2*CAGES-1:0] p, inout wire [SPARE-1:0] spare); endmodule
(* blackbox, rt_spec="vr.spine.v1" *)
module vr_spine#(parameter CAGES=54, SPARE=20)(
    inout wire [2*CAGES-1:0] p, inout wire [SPARE-1:0] spare); endmodule
(* blackbox, rt_spec="vr.fiber.v1" *)
module vr_fiber #(parameter LENGTH_MM=0)(inout wire a,b); endmodule
