// Independent original CLOS configurations; no invented vendor rates or NVLink mechanics.

// Black-box leaf cell bound to spec `configured.clos.source.gpu.v1`. Ports:
// inout [7:0] nvlink.
(* blackbox, rt_spec="configured.clos.source.gpu.v1" *)
module rt_clos_source_gpu(inout wire [7:0] nvlink); endmodule

// Black-box leaf cell bound to spec `configured.clos.source.nvswitch.v1`. Ports:
// inout [63:0] nvlink.
(* blackbox, rt_spec="configured.clos.source.nvswitch.v1" *)
module rt_clos_source_nvswitch(inout wire [63:0] nvlink); endmodule

// Black-box leaf cell bound to spec `configured.clos.source.leaf.v1`. Ports:
// inout [31:0] p.
(* blackbox, rt_spec="configured.clos.source.leaf.v1" *)
module rt_clos_source_leaf(inout wire [31:0] p); endmodule

// Black-box leaf cell bound to spec `configured.clos.source.spine.v1`. Ports:
// inout [31:0] p.
(* blackbox, rt_spec="configured.clos.source.spine.v1" *)
module rt_clos_source_spine(inout wire [31:0] p); endmodule

// Black-box leaf cell bound to spec `configured.clos.source.core.v1`. Ports:
// inout [31:0] p.
(* blackbox, rt_spec="configured.clos.source.core.v1" *)
module rt_clos_source_core(inout wire [31:0] p); endmodule

// Black-box leaf cell bound to spec `configured.clos.source.panel16.v1`. Ports:
// inout [15:0] front; inout back.
(* blackbox, rt_spec="configured.clos.source.panel16.v1" *)
module rt_clos_source_panel16(inout wire [15:0] front,back); endmodule

// Black-box leaf cell bound to spec `configured.clos.source.panel32.v1`. Ports:
// inout [31:0] front; inout back.
(* blackbox, rt_spec="configured.clos.source.panel32.v1" *)
module rt_clos_source_panel32(inout wire [31:0] front,back); endmodule

// Black-box leaf cell bound to spec `configured.clos.source.nvlink_incidence.v1`.
// Ports: inout a; inout b.
(* blackbox, rt_spec="configured.clos.source.nvlink_incidence.v1" *)
module rt_clos_source_incidence(inout wire a,b); endmodule

// Black-box leaf cell bound to spec `configured.clos.source.fiber.v1`. Ports: inout a;
// inout b. Parameters: LENGTH_MM=0.
(* blackbox, rt_spec="configured.clos.source.fiber.v1" *)
module rt_clos_source_fiber #(parameter LENGTH_MM=0)(inout wire a,b); endmodule

// Composition bound to spec `configured.clos.source.computer.v1` instantiating
// rt_clos_source_gpu. Ports: inout [3:0] p; inout [63:0] nvlink.
(* rt_spec="configured.clos.source.computer.v1" *)
module rt_clos_source_computer(inout wire [3:0] p,inout wire [63:0] nvlink);
    genvar g; for(g=0;g<8;g=g+1) begin:gpus rt_clos_source_gpu chip(.nvlink(nvlink[g*8+:8])); end
endmodule

// Composition bound to spec `configured.clos.source.compute_rack.v1` instantiating
// rt_clos_source_computer, rt_clos_source_fiber, rt_clos_source_incidence,
// rt_clos_source_nvswitch, rt_clos_source_panel32, rt_full_bipartite_ports,
// rt_small_dc_decimal_permutation. Ports: inout [31:0] p. Parameters: INDEX=0.
(* rt_spec="configured.clos.source.compute_rack.v1" *)
module rt_clos_source_compute_rack #(parameter INDEX=0)(inout wire [31:0] p);
    wire [31:0] nics,front,ordered;
    wire [511:0] gpu_ports,link_ends,switch_ports;
    rt_clos_source_panel32 panel(.front(front),.back(p));
    rt_full_bipartite_ports #(.LEFT(64),.RIGHT(8)) matrix(.left(link_ends),.right(switch_ports));
    genvar n,k,g,s;
    for(k=0;k<4;k=k+1) begin:orders
        rt_small_dc_decimal_permutation #(.FIRST(INDEX*8),.COUNT(8)) order(.logical_ports(ordered[k*8+:8]),.physical_ports(front[k*8+:8]));
    end
    for(n=0;n<8;n=n+1) begin:nodes
        rt_clos_source_computer node(.p(nics[n*4+:4]),.nvlink(gpu_ports[n*64+:64]));
        for(k=0;k<4;k=k+1) begin:patches
            rt_clos_source_fiber #(.LENGTH_MM(1000)) cable(.a(nics[n*4+k]),.b(ordered[k*8+n]));
        end
    end
    for(s=0;s<8;s=s+1) begin:switches rt_clos_source_nvswitch switching(.nvlink(switch_ports[s*64+:64])); end
    for(g=0;g<64;g=g+1) begin:gpu_links
        for(s=0;s<8;s=s+1) begin:trays rt_clos_source_incidence link(.a(gpu_ports[g*8+s]),.b(link_ends[g*8+s])); end
    end
endmodule

// Composition bound to spec `configured.clos.source.leaf_rack.v1` instantiating
// rt_clos_source_fiber, rt_clos_source_leaf, rt_clos_source_panel16,
// rt_small_dc_decimal_permutation. Ports: inout [15:0] back; inout up. Parameters:
// INDEX=0.
(* rt_spec="configured.clos.source.leaf_rack.v1" *)
module rt_clos_source_leaf_rack #(parameter INDEX=0)(inout wire [15:0] back,up);
    wire [15:0] front,panel_back;wire [15:0] ordered;wire [31:0] ports;
    rt_clos_source_leaf leaf(.p(ports)); rt_clos_source_panel16 panel(.front(front),.back(panel_back));
    assign back=panel_back[15:0];assign up=ports[16+:16];
    rt_small_dc_decimal_permutation #(.FIRST(INDEX),.STEP(4),.COUNT(16)) order(.logical_ports(ordered),.physical_ports(front[15:0]));
    genvar k;for(k=0;k<16;k=k+1) begin:patches rt_clos_source_fiber #(.LENGTH_MM(1000)) cable(.a(ordered[k]),.b(ports[k]));end
endmodule

// Composition bound to spec `configured.clos.source.spine_rack.v1` instantiating
// rt_clos_source_spine. Ports: inout [31:0] p.
(* rt_spec="configured.clos.source.spine_rack.v1" *)
module rt_clos_source_spine_rack(inout wire [31:0] p); rt_clos_source_spine spine(.p(p)); endmodule

// Composition bound to spec `configured.clos.source.core_rack.v1` instantiating
// rt_clos_source_core. Ports: inout [31:0] p.
(* rt_spec="configured.clos.source.core_rack.v1" *)
module rt_clos_source_core_rack(inout wire [31:0] p); rt_clos_source_core core(.p(p)); endmodule

// Composition bound to spec `configured.clos.source.plane.v1` instantiating
// rt_clos_source_leaf_rack. Ports: inout [63:0] back; inout up. Parameters:
// PLANE_ORDINAL=-1.
(* rt_spec="configured.clos.source.plane.v1" *)
module rt_clos_source_leaf_plane #(parameter PLANE_ORDINAL=-1)(inout wire [63:0] back,up);
    genvar l;for(l=0;l<4;l=l+1) begin:racks rt_clos_source_leaf_rack #(.INDEX(l)) rack(.back(back[l*16+:16]),.up(up[l*16+:16]));end
endmodule

// Composition bound to spec `configured.clos.source.row.v1` instantiating
// rt_clos_source_compute_rack, rt_clos_source_fiber, rt_clos_source_leaf_plane,
// rt_small_dc_decimal_permutation. Ports: inout [255:0] up.
(* rt_spec="configured.clos.source.row.v1" *)
module rt_clos_source_row(inout wire [255:0] up);
    wire [255:0] endpoints,ordered_endpoints,leaves,ordered_leaves;
    genvar r,p,l,c;
    for(r=0;r<8;r=r+1) begin:racks
        rt_clos_source_compute_rack #(.INDEX(r)) rack(.p(endpoints[r*32+:32]));
        for(p=0;p<4;p=p+1) begin:orders rt_small_dc_decimal_permutation #(.FIRST(r*8),.COUNT(8)) order(.logical_ports(ordered_endpoints[r*32+p*8+:8]),.physical_ports(endpoints[r*32+p*8+:8]));end
    end
    for(l=0;l<4;l=l+1) begin:planes rt_clos_source_leaf_plane #(.PLANE_ORDINAL(l)) plane(.back(leaves[l*64+:64]),.up(up[l*64+:64]));end
    for(p=0;p<4;p=p+1) begin:trunk_planes
        for(l=0;l<4;l=l+1) begin:orders rt_small_dc_decimal_permutation #(.FIRST(l),.STEP(4),.COUNT(16)) order(.logical_ports(ordered_leaves[p*64+l*16+:16]),.physical_ports(leaves[p*64+l*16+:16]));end
        for(c=0;c<64;c=c+1) begin:computers rt_clos_source_fiber #(.LENGTH_MM(15000)) cable(.a(ordered_endpoints[(c/8)*32+p*8+c%8]),.b(ordered_leaves[p*64+(c%4)*16+c/4]));end
    end
endmodule

// Composition bound to spec `configured.clos.source.row.v1` instantiating
// rt_clos_source_spine_rack. Ports: inout [255:0] p.
(* rt_spec="configured.clos.source.row.v1" *)
module rt_clos_source_spine_row(inout wire [255:0] p);
    genvar s;for(s=0;s<8;s=s+1) begin:racks rt_clos_source_spine_rack rack(.p(p[s*32+:32]));end
endmodule

// Composition bound to spec `configured.clos.source.row.v1` instantiating
// rt_clos_source_core_rack. Ports: inout [127:0] p.
(* rt_spec="configured.clos.source.row.v1" *)
module rt_clos_source_core_row(inout wire [127:0] p);
    genvar s;for(s=0;s<4;s=s+1) begin:racks rt_clos_source_core_rack rack(.p(p[s*32+:32]));end
endmodule

// Composition bound to spec `configured.clos.source.plane.v1` instantiating
// rt_clos_source_core_row, rt_clos_source_spine_row. Ports: inout [255:0] spines;
// inout [127:0] cores. Parameters: PLANE_ORDINAL=-1.
(* rt_spec="configured.clos.source.plane.v1" *)
module rt_clos_source_network_plane #(parameter PLANE_ORDINAL=-1)(inout wire [255:0] spines,inout wire [127:0] cores);
    rt_clos_source_spine_row spine_row(.p(spines));rt_clos_source_core_row core_row(.p(cores));
endmodule

// Composition bound to spec `configured.clos.source.hall.v1` instantiating
// rt_clos_source_fiber, rt_clos_source_network_plane, rt_clos_source_row. Ports: none.
(* rt_spec="configured.clos.source.hall.v1" *)
module rt_clos_source_hall;
    wire [511:0] up;wire [1023:0] spines;wire [511:0] cores;
    genvar r,p,l,k,s;
    for(r=0;r<2;r=r+1) begin:rows rt_clos_source_row row(.up(up[r*256+:256]));end
    for(p=0;p<4;p=p+1) begin:planes
        rt_clos_source_network_plane #(.PLANE_ORDINAL(p)) plane(.spines(spines[p*256+:256]),.cores(cores[p*128+:128]));
        for(r=0;r<2;r=r+1) begin:rows
            for(l=0;l<4;l=l+1) begin:leaves
                for(k=0;k<16;k=k+1) begin:ports
                    rt_clos_source_fiber #(.LENGTH_MM(27000)) cable(.a(up[r*256+p*64+l*16+k]),.b(spines[(p*8+(r*4+l+k)%8)*32+(r*4+l)*2+k/8]));
                end
            end
        end
        for(s=0;s<8;s=s+1) begin:spine_links
            for(k=0;k<16;k=k+1) begin:ports
                rt_clos_source_fiber #(.LENGTH_MM(22000)) cable(.a(spines[(p*8+s)*32+16+k]),.b(cores[(p*4+(s+k)%4)*32+(s*4+k/4)]));
            end
        end
    end
endmodule

// Composition bound to spec `configured.clos.source.datacenter.v1` instantiating
// rt_clos_source_hall. Ports: none.
(* rt_spec="configured.clos.source.datacenter.v1" *)
module rt_clos_source_datacenter;rt_clos_source_hall HALL();endmodule

// Black-box leaf cell bound to spec `configured.clos.structure.gpu.v1`. Ports:
// inout [7:0] nvlink.
(* blackbox, rt_spec="configured.clos.structure.gpu.v1" *)
module rt_clos_structure_gpu(inout wire [7:0] nvlink); endmodule

// Black-box leaf cell bound to spec `configured.clos.structure.nvswitch.v1`. Ports:
// inout [63:0] nvlink.
(* blackbox, rt_spec="configured.clos.structure.nvswitch.v1" *)
module rt_clos_structure_nvswitch(inout wire [63:0] nvlink); endmodule

// Black-box leaf cell bound to spec `configured.clos.structure.leaf.v1`. Ports:
// inout [31:0] p.
(* blackbox, rt_spec="configured.clos.structure.leaf.v1" *)
module rt_clos_structure_leaf(inout wire [31:0] p); endmodule

// Black-box leaf cell bound to spec `configured.clos.structure.spine.v1`. Ports:
// inout [31:0] p.
(* blackbox, rt_spec="configured.clos.structure.spine.v1" *)
module rt_clos_structure_spine(inout wire [31:0] p); endmodule

// Black-box leaf cell bound to spec `configured.clos.structure.core.v1`. Ports:
// inout [31:0] p.
(* blackbox, rt_spec="configured.clos.structure.core.v1" *)
module rt_clos_structure_core(inout wire [31:0] p); endmodule

// Black-box leaf cell bound to spec `configured.clos.structure.panel16.v1`. Ports:
// inout [15:0] front; inout back.
(* blackbox, rt_spec="configured.clos.structure.panel16.v1" *)
module rt_clos_structure_panel16(inout wire [15:0] front,back); endmodule

// Black-box leaf cell bound to spec `configured.clos.structure.panel32.v1`. Ports:
// inout [31:0] front; inout back.
(* blackbox, rt_spec="configured.clos.structure.panel32.v1" *)
module rt_clos_structure_panel32(inout wire [31:0] front,back); endmodule

// Black-box leaf cell bound to spec `configured.clos.structure.nvlink_incidence.v1`.
// Ports: inout a; inout b.
(* blackbox, rt_spec="configured.clos.structure.nvlink_incidence.v1" *)
module rt_clos_structure_incidence(inout wire a,b); endmodule

// Black-box leaf cell bound to spec `configured.clos.structure.fiber.v1`. Ports:
// inout a; inout b. Parameters: LENGTH_MM=0.
(* blackbox, rt_spec="configured.clos.structure.fiber.v1" *)
module rt_clos_structure_fiber #(parameter LENGTH_MM=0)(inout wire a,b); endmodule

// Composition bound to spec `configured.clos.structure.computer.v1` instantiating
// rt_clos_structure_gpu. Ports: inout [3:0] p; inout [63:0] nvlink.
(* rt_spec="configured.clos.structure.computer.v1" *)
module rt_clos_structure_computer(inout wire [3:0] p,inout wire [63:0] nvlink);
    genvar g; for(g=0;g<8;g=g+1) begin:gpus rt_clos_structure_gpu chip(.nvlink(nvlink[g*8+:8])); end
endmodule

// Composition bound to spec `configured.clos.structure.compute_rack.v1` instantiating
// rt_clos_structure_computer, rt_clos_structure_fiber, rt_clos_structure_incidence,
// rt_clos_structure_nvswitch, rt_clos_structure_panel32, rt_full_bipartite_ports,
// rt_small_dc_decimal_permutation. Ports: inout [31:0] p. Parameters: INDEX=0.
(* rt_spec="configured.clos.structure.compute_rack.v1" *)
module rt_clos_structure_compute_rack #(parameter INDEX=0)(inout wire [31:0] p);
    wire [31:0] nics,front,ordered;
    wire [511:0] gpu_ports,link_ends,switch_ports;
    rt_clos_structure_panel32 panel(.front(front),.back(p));
    rt_full_bipartite_ports #(.LEFT(64),.RIGHT(8)) matrix(.left(link_ends),.right(switch_ports));
    genvar n,k,g,s;
    for(k=0;k<4;k=k+1) begin:orders
        rt_small_dc_decimal_permutation #(.FIRST(INDEX*8),.COUNT(8)) order(.logical_ports(ordered[k*8+:8]),.physical_ports(front[k*8+:8]));
    end
    for(n=0;n<8;n=n+1) begin:nodes
        rt_clos_structure_computer node(.p(nics[n*4+:4]),.nvlink(gpu_ports[n*64+:64]));
        for(k=0;k<4;k=k+1) begin:patches
            rt_clos_structure_fiber #(.LENGTH_MM(1000)) cable(.a(nics[n*4+k]),.b(ordered[k*8+n]));
        end
    end
    for(s=0;s<8;s=s+1) begin:switches rt_clos_structure_nvswitch switching(.nvlink(switch_ports[s*64+:64])); end
    for(g=0;g<64;g=g+1) begin:gpu_links
        for(s=0;s<8;s=s+1) begin:trays rt_clos_structure_incidence link(.a(gpu_ports[g*8+s]),.b(link_ends[g*8+s])); end
    end
endmodule

// Composition bound to spec `configured.clos.structure.leaf_rack.v1` instantiating
// rt_clos_structure_fiber, rt_clos_structure_leaf, rt_clos_structure_panel32,
// rt_small_dc_decimal_permutation. Ports: inout [15:0] back; inout up. Parameters:
// INDEX=0.
(* rt_spec="configured.clos.structure.leaf_rack.v1" *)
module rt_clos_structure_leaf_rack #(parameter INDEX=0)(inout wire [15:0] back,up);
    wire [31:0] front,panel_back;wire [15:0] ordered;wire [31:0] ports;
    rt_clos_structure_leaf leaf(.p(ports)); rt_clos_structure_panel32 panel(.front(front),.back(panel_back));
    assign back=panel_back[15:0];assign up=ports[16+:16];
    rt_small_dc_decimal_permutation #(.FIRST(INDEX),.STEP(4),.COUNT(16)) order(.logical_ports(ordered),.physical_ports(front[15:0]));
    genvar k;for(k=0;k<16;k=k+1) begin:patches rt_clos_structure_fiber #(.LENGTH_MM(1000)) cable(.a(ordered[k]),.b(ports[k]));end
endmodule

// Composition bound to spec `configured.clos.structure.spine_rack.v1` instantiating
// rt_clos_structure_spine. Ports: inout [31:0] p.
(* rt_spec="configured.clos.structure.spine_rack.v1" *)
module rt_clos_structure_spine_rack(inout wire [31:0] p); rt_clos_structure_spine spine(.p(p)); endmodule

// Composition bound to spec `configured.clos.structure.core_rack.v1` instantiating
// rt_clos_structure_core. Ports: inout [31:0] p.
(* rt_spec="configured.clos.structure.core_rack.v1" *)
module rt_clos_structure_core_rack(inout wire [31:0] p); rt_clos_structure_core core(.p(p)); endmodule

// Composition bound to spec `configured.clos.structure.row.v1` instantiating
// rt_clos_structure_compute_rack, rt_clos_structure_fiber, rt_clos_structure_leaf_rack,
// rt_small_dc_decimal_permutation. Ports: inout [255:0] up.
(* rt_spec="configured.clos.structure.row.v1" *)
module rt_clos_structure_row(inout wire [255:0] up);
    wire [255:0] endpoints,ordered_endpoints,leaves,ordered_leaves;
    genvar r,p,l,c;
    for(r=0;r<8;r=r+1) begin:racks
        rt_clos_structure_compute_rack #(.INDEX(r)) rack(.p(endpoints[r*32+:32]));
        for(p=0;p<4;p=p+1) begin:orders rt_small_dc_decimal_permutation #(.FIRST(r*8),.COUNT(8)) order(.logical_ports(ordered_endpoints[r*32+p*8+:8]),.physical_ports(endpoints[r*32+p*8+:8]));end
    end
    for(l=0;l<16;l=l+1) begin:leaves rt_clos_structure_leaf_rack #(.INDEX(l%4)) rack(.back(leaves[l*16+:16]),.up(up[l*16+:16]));end
    for(p=0;p<4;p=p+1) begin:trunk_planes
        for(l=0;l<4;l=l+1) begin:orders rt_small_dc_decimal_permutation #(.FIRST(l),.STEP(4),.COUNT(16)) order(.logical_ports(ordered_leaves[p*64+l*16+:16]),.physical_ports(leaves[p*64+l*16+:16]));end
        for(c=0;c<64;c=c+1) begin:computers rt_clos_structure_fiber #(.LENGTH_MM(8000)) cable(.a(ordered_endpoints[(c/8)*32+p*8+c%8]),.b(ordered_leaves[p*64+(c%4)*16+c/4]));end
    end
endmodule

// Composition bound to spec `configured.clos.structure.row.v1` instantiating
// rt_clos_structure_spine_rack. Ports: inout [255:0] p.
(* rt_spec="configured.clos.structure.row.v1" *)
module rt_clos_structure_spine_row(inout wire [255:0] p);
    genvar s;for(s=0;s<8;s=s+1) begin:racks rt_clos_structure_spine_rack rack(.p(p[s*32+:32]));end
endmodule

// Composition bound to spec `configured.clos.structure.row.v1` instantiating
// rt_clos_structure_core_rack. Ports: inout [127:0] p.
(* rt_spec="configured.clos.structure.row.v1" *)
module rt_clos_structure_core_row(inout wire [127:0] p);
    genvar s;for(s=0;s<4;s=s+1) begin:racks rt_clos_structure_core_rack rack(.p(p[s*32+:32]));end
endmodule

// Composition bound to spec `configured.clos.structure.plane.v1` instantiating
// rt_clos_structure_core_row, rt_clos_structure_spine_row. Ports: inout [255:0] spines;
// inout [127:0] cores.
(* rt_spec="configured.clos.structure.plane.v1" *)
module rt_clos_structure_network_plane(inout wire [255:0] spines,inout wire [127:0] cores);
    rt_clos_structure_spine_row spine_row(.p(spines));rt_clos_structure_core_row core_row(.p(cores));
endmodule

// Composition bound to spec `configured.clos.structure.hall.v1` instantiating
// rt_clos_structure_fiber, rt_clos_structure_network_plane, rt_clos_structure_row.
// Ports: none.
(* rt_spec="configured.clos.structure.hall.v1" *)
module rt_clos_structure_hall;
    wire [511:0] up;wire [1023:0] spines;wire [511:0] cores;
    genvar r,p,l,k,s;
    for(r=0;r<2;r=r+1) begin:rows rt_clos_structure_row row(.up(up[r*256+:256]));end
    for(p=0;p<4;p=p+1) begin:planes
        rt_clos_structure_network_plane plane(.spines(spines[p*256+:256]),.cores(cores[p*128+:128]));
        for(r=0;r<2;r=r+1) begin:rows
            for(l=0;l<4;l=l+1) begin:leaves
                for(k=0;k<16;k=k+1) begin:ports
                    rt_clos_structure_fiber #(.LENGTH_MM(20000)) cable(.a(up[r*256+p*64+l*16+k]),.b(spines[(((r*4+l+k)%8)*4+p)*32+(r*4+l)*2+k/8]));
                end
            end
        end
        for(s=0;s<8;s=s+1) begin:spine_links
            for(k=0;k<16;k=k+1) begin:ports
                rt_clos_structure_fiber #(.LENGTH_MM(20000)) cable(.a(spines[(p*8+s)*32+16+k]),.b(cores[((((p*8+s)/4+k)%4)*4+(p*8+s)%4)*32+((p*8+s)/4*4+k/4)]));
            end
        end
    end
endmodule

// Composition bound to spec `configured.clos.structure.datacenter.v1` instantiating
// rt_clos_structure_hall. Ports: none.
(* rt_spec="configured.clos.structure.datacenter.v1" *)
module rt_clos_structure_datacenter;rt_clos_structure_hall HALL();endmodule
