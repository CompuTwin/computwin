// Configured original04 rack population. Logical NVLink has no inferred cable realization.
(* blackbox, rt_spec="configured.onboarding.elevation.gpu.v1" *)
module rt_onboarding_elevation_gpu(inout wire nvlink); endmodule
// Black-box leaf cell bound to spec `configured.onboarding.elevation.nvswitch.v1`.
// Ports: inout [31:0] nvlink.
(* blackbox, rt_spec="configured.onboarding.elevation.nvswitch.v1" *)
module rt_onboarding_elevation_nvswitch(inout wire [31:0] nvlink); endmodule
// Black-box leaf cell bound to spec
// `configured.onboarding.elevation.nvlink_incidence.v1`. Ports: inout a; inout b.
(* blackbox, rt_spec="configured.onboarding.elevation.nvlink_incidence.v1" *)
module rt_onboarding_elevation_incidence(inout wire a,b); endmodule
// Black-box leaf cell bound to spec `configured.onboarding.elevation.leaf.v1`. Ports:
// inout [63:0] p.
(* blackbox, rt_spec="configured.onboarding.elevation.leaf.v1" *)
module rt_onboarding_elevation_leaf(inout wire [63:0] p); endmodule
// Black-box leaf cell bound to spec `configured.onboarding.elevation.spine.v1`. Ports:
// inout [63:0] p.
(* blackbox, rt_spec="configured.onboarding.elevation.spine.v1" *)
module rt_onboarding_elevation_spine(inout wire [63:0] p); endmodule
// Composition bound to spec `configured.onboarding.elevation.computer.v1` instantiating
// rt_onboarding_elevation_gpu. Ports: inout [3:0] p; inout [7:0] nvlink.
(* rt_spec="configured.onboarding.elevation.computer.v1" *)
module rt_onboarding_elevation_computer(inout wire [3:0] p, inout wire [7:0] nvlink);
    genvar g;
    generate for(g=0;g<8;g=g+1) begin:gpus
        rt_onboarding_elevation_gpu chip(.nvlink(nvlink[g]));
    end endgenerate
endmodule
// Composition bound to spec `configured.onboarding.elevation.compute_rack.v1`
// instantiating rt_onboarding_elevation_computer, rt_onboarding_elevation_incidence,
// rt_onboarding_elevation_nvswitch, rt_onboarding_four_fiber, rt_onboarding_panel16.
// Ports: inout [15:0] p. Parameters: PANEL_ROTATION=0.
(* rt_spec="configured.onboarding.elevation.compute_rack.v1" *)
module rt_onboarding_elevation_compute_rack #(parameter PANEL_ROTATION=0)(inout wire [15:0] p);
    wire [15:0] nics,front;
    wire [31:0] gpu_ports,switch_ports;
    rt_onboarding_panel16 panel(.front(front),.back(p));
    rt_onboarding_elevation_nvswitch switching(.nvlink(switch_ports));
    genvar n,k,g;
    generate
        for(n=0;n<4;n=n+1) begin:nodes
            rt_onboarding_elevation_computer node(.p(nics[n*4+:4]),.nvlink(gpu_ports[n*8+:8]));
            for(k=0;k<4;k=k+1) begin:patches
                rt_onboarding_four_fiber #(.LENGTH_MM(1000)) cable(.a(nics[n*4+k]),.b(front[k*4+(n+PANEL_ROTATION)%4]));
            end
        end
        for(g=0;g<32;g=g+1) begin:incidences
            rt_onboarding_elevation_incidence link(.a(gpu_ports[g]),.b(switch_ports[g]));
        end
    endgenerate
endmodule
// Composition bound to spec `configured.onboarding.elevation.leaf_rack.v1`
// instantiating rt_onboarding_elevation_leaf, rt_onboarding_four_fiber,
// rt_onboarding_panel16. Ports: inout [15:0] down; inout up.
(* rt_spec="configured.onboarding.elevation.leaf_rack.v1" *)
module rt_onboarding_elevation_leaf_rack(inout wire [15:0] down,up);
    wire [15:0] front,back;
    wire [63:0] leaf_p;
    // Exact original configured face order: p0,p1,p10..p15,p2..p9.
    function integer panel_position;
        input integer port_index;
        begin panel_position=(port_index<2)?port_index:((port_index>=10)?port_index-8:port_index+6); end
    endfunction
    rt_onboarding_panel16 panel(.front(front),.back(back));
    rt_onboarding_elevation_leaf leaf(.p(leaf_p));
    assign up=leaf_p[32+:16];
    genvar k;
    generate for(k=0;k<16;k=k+1) begin:patches
        assign back[panel_position(k)]=down[k];
        rt_onboarding_four_fiber #(.LENGTH_MM(1000)) cable(.a(front[panel_position(k)]),.b(leaf_p[k]));
    end endgenerate
endmodule
// Composition bound to spec `configured.onboarding.elevation.plane.v1` instantiating
// rt_onboarding_elevation_leaf_rack. Ports: inout [15:0] down; inout up. Parameters:
// PLANE_ORDINAL=-1.
(* rt_spec="configured.onboarding.elevation.plane.v1" *)
module rt_onboarding_elevation_leaf_plane #(parameter PLANE_ORDINAL=-1)(inout wire [15:0] down,up);
    rt_onboarding_elevation_leaf_rack rack(.down(down),.up(up));
endmodule
// Composition bound to spec `configured.onboarding.elevation.row.v1` instantiating
// rt_onboarding_elevation_compute_rack, rt_onboarding_elevation_leaf_plane,
// rt_onboarding_four_fiber. Ports: inout [63:0] up.
(* rt_spec="configured.onboarding.elevation.row.v1" *)
module rt_onboarding_elevation_row(inout wire [63:0] up);
    wire [63:0] endpoints,leaves;
    genvar r,p,c;
    generate
        for(r=0;r<4;r=r+1) begin:racks
            // Original peer-port lexical order for p8..p11 is p10,p11,p8,p9.
            rt_onboarding_elevation_compute_rack #(.PANEL_ROTATION((r==2)?2:0)) rack(.p(endpoints[r*16+:16]));
        end
        for(p=0;p<4;p=p+1) begin:planes
            rt_onboarding_elevation_leaf_plane #(.PLANE_ORDINAL(p)) plane(.down(leaves[p*16+:16]),.up(up[p*16+:16]));
            for(c=0;c<16;c=c+1) begin:computers
                rt_onboarding_four_fiber #(.LENGTH_MM(16000)) cable(.a(endpoints[(c/4)*16+p*4+(c%4+((c/4==2)?2:0))%4]),.b(leaves[p*16+c]));
            end
        end
    endgenerate
endmodule
// Composition bound to spec `configured.onboarding.elevation.spine_rack.v1`
// instantiating rt_onboarding_elevation_spine. Ports: inout [63:0] p.
(* rt_spec="configured.onboarding.elevation.spine_rack.v1" *)
module rt_onboarding_elevation_spine_rack(inout wire [63:0] p);
    rt_onboarding_elevation_spine spine(.p(p));
endmodule
// Composition bound to spec `configured.onboarding.elevation.row.v1` instantiating
// rt_onboarding_elevation_spine_rack. Ports: inout [63:0] p.
(* rt_spec="configured.onboarding.elevation.row.v1" *)
module rt_onboarding_elevation_spine_row(inout wire [63:0] p);
    rt_onboarding_elevation_spine_rack rack(.p(p));
endmodule
// Composition bound to spec `configured.onboarding.elevation.plane.v1` instantiating
// rt_onboarding_elevation_spine_row. Ports: inout [63:0] p. Parameters:
// PLANE_ORDINAL=-1.
(* rt_spec="configured.onboarding.elevation.plane.v1" *)
module rt_onboarding_elevation_spine_plane #(parameter PLANE_ORDINAL=-1)(inout wire [63:0] p);
    rt_onboarding_elevation_spine_row row(.p(p));
endmodule
// Composition bound to spec `configured.onboarding.elevation.datacenter.v1`
// instantiating rt_onboarding_elevation_hall. Ports: none. Parameters: ROWS=2.
(* rt_spec="configured.onboarding.elevation.datacenter.v1" *)
module rt_onboarding_elevation_datacenter #(parameter ROWS=2);
    rt_onboarding_elevation_hall #(.ROWS(ROWS)) HALL();
endmodule
// Composition bound to spec `configured.onboarding.elevation.hall.v1` instantiating
// rt_onboarding_elevation_row, rt_onboarding_elevation_spine_plane,
// rt_onboarding_four_fiber. Ports: none. Parameters: ROWS=2. Invalid parameters
// elaborate rt_error_onboarding_rows_must_be_one_or_two.
(* rt_spec="configured.onboarding.elevation.hall.v1" *)
module rt_onboarding_elevation_hall #(parameter ROWS=2);
    if(ROWS<1 || ROWS>2) begin:invalid_population
        rt_error_onboarding_rows_must_be_one_or_two fail();
    end
    wire [ROWS*64-1:0] up;
    wire [255:0] spines;
    genvar r,p,k;
    generate
        for(r=0;r<ROWS;r=r+1) begin:rows
            rt_onboarding_elevation_row row(.up(up[r*64+:64]));
        end
        for(p=0;p<4;p=p+1) begin:planes
            rt_onboarding_elevation_spine_plane #(.PLANE_ORDINAL(p)) plane(.p(spines[p*64+:64]));
            for(r=0;r<ROWS;r=r+1) begin:rows
                for(k=0;k<16;k=k+1) begin:ports
                    rt_onboarding_four_fiber #(.LENGTH_MM(24000)) cable(.a(up[(r*4+p)*16+k]),.b(spines[p*64+r*16+k]));
                end
            end
        end
    endgenerate
endmodule
