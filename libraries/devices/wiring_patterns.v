// Configured whole-connector devices. Project specifications declare the exact
// capacities, optical populations and pin maps; these modules infer no facts.
(* blackbox, rt_spec="configured.wiring_pattern.computer.v1" *)
module rt_wp_computer #(parameter NICS=1)(inout wire [NICS-1:0] p); endmodule
// Black-box leaf cell bound to spec `configured.wiring_pattern.leaf.v1`. Ports:
// inout [PORTS-1:0] p. Parameters: PORTS=16.
(* blackbox, rt_spec="configured.wiring_pattern.leaf.v1" *)
module rt_wp_leaf #(parameter PORTS=16)(inout wire [PORTS-1:0] p); endmodule
// Black-box leaf cell bound to spec `configured.wiring_pattern.spine.v1`. Ports:
// inout [PORTS-1:0] p. Parameters: PORTS=16.
(* blackbox, rt_spec="configured.wiring_pattern.spine.v1" *)
module rt_wp_spine #(parameter PORTS=16)(inout wire [PORTS-1:0] p); endmodule
// Black-box leaf cell bound to spec `configured.wiring_pattern.compute_panel.v1`.
// Ports: inout [POSITIONS-1:0] front; inout back. Parameters: POSITIONS=4.
(* blackbox, rt_spec="configured.wiring_pattern.compute_panel.v1" *)
module rt_wp_compute_panel #(parameter POSITIONS=4)(inout wire [POSITIONS-1:0] front,back); endmodule
// Black-box leaf cell bound to spec `configured.wiring_pattern.leaf_panel.v1`. Ports:
// inout [POSITIONS-1:0] front; inout back. Parameters: POSITIONS=4.
(* blackbox, rt_spec="configured.wiring_pattern.leaf_panel.v1" *)
module rt_wp_leaf_panel #(parameter POSITIONS=4)(inout wire [POSITIONS-1:0] front,back); endmodule
// Black-box leaf cell bound to spec `configured.wiring_pattern.fiber.v1`. Ports:
// inout a; inout b. Parameters: LENGTH_MM=1000.
(* blackbox, rt_spec="configured.wiring_pattern.fiber.v1" *)
module rt_wp_fiber #(parameter LENGTH_MM=1000)(inout wire a,b); endmodule

// Composition bound to spec `configured.wiring_pattern.compute_rack.v1` instantiating
// rt_small_dc_decimal_permutation, rt_wp_compute_panel, rt_wp_computer, rt_wp_fiber.
// Ports: inout [4*NICS-1:0] p. Parameters: NICS=1, ORDINAL_BASE=0, PAIRING_PER_NIC=0.
(* rt_spec="configured.wiring_pattern.compute_rack.v1" *)
module rt_wp_compute_rack #(parameter NICS=1,ORDINAL_BASE=0,PAIRING_PER_NIC=0)(inout wire [4*NICS-1:0] p);
    wire [4*NICS-1:0] front,ordered_front,nic;
    rt_wp_compute_panel #(.POSITIONS(4*NICS)) pp1(.front(front),.back(p));
    rt_small_dc_decimal_permutation #(.FIRST(ORDINAL_BASE),.COUNT(4*NICS)) order(
        .logical_ports(ordered_front),.physical_ports(front));
    genvar c,n;
    for(c=0;c<4;c=c+1) begin:nodes
        rt_wp_computer #(.NICS(NICS)) node(.p(nic[c*NICS+:NICS]));
        for(n=0;n<NICS;n=n+1) begin:patches
            rt_wp_fiber patch(.a(nic[c*NICS+n]),.b(ordered_front[PAIRING_PER_NIC ? (c/2)*4+n*2+c%2 : c*NICS+n]));
        end
    end
endmodule
// Composition bound to spec `configured.wiring_pattern.leaf_rack.v1` instantiating
// rt_small_dc_decimal_permutation, rt_wp_fiber, rt_wp_leaf, rt_wp_leaf_panel. Ports:
// inout [ACTIVE-1:0] down; inout up. Parameters: PORTS=16, ACTIVE=4, FIRST=0, STEP=1.
(* rt_spec="configured.wiring_pattern.leaf_rack.v1" *)
module rt_wp_leaf_rack #(parameter PORTS=16,ACTIVE=4,FIRST=0,STEP=1)(
    inout wire [ACTIVE-1:0] down,up
);
    wire [ACTIVE-1:0] front,ordered_front;
    wire [PORTS-1:0] p;
    rt_wp_leaf_panel #(.POSITIONS(ACTIVE)) pp1(.front(front),.back(down));
    rt_small_dc_decimal_permutation #(.FIRST(FIRST),.STEP(STEP),.COUNT(ACTIVE)) order(
        .logical_ports(ordered_front),.physical_ports(front));
    rt_wp_leaf #(.PORTS(PORTS)) leaf(.p(p));
    assign up=p[PORTS/2+:ACTIVE];
    genvar k;
    for(k=0;k<ACTIVE;k=k+1) begin:patches
        rt_wp_fiber patch(.a(ordered_front[k]),.b(p[k]));
    end
endmodule
// Composition bound to spec `configured.wiring_pattern.spine_rack.v1` instantiating
// rt_wp_spine. Ports: inout [PORTS-1:0] p. Parameters: PORTS=16.
(* rt_spec="configured.wiring_pattern.spine_rack.v1" *)
module rt_wp_spine_rack #(parameter PORTS=16)(inout wire [PORTS-1:0] p);
    rt_wp_spine #(.PORTS(PORTS)) spine(.p(p));
endmodule
// Composition bound to spec `configured.wiring_pattern.row.v1` instantiating
// rt_wp_spine_rack. Ports: inout [PORTS-1:0] p. Parameters: PORTS=16.
(* rt_spec="configured.wiring_pattern.row.v1" *)
module rt_wp_spine_row #(parameter PORTS=16)(inout wire [PORTS-1:0] p);
    genvar r;
    for(r=0;r<1;r=r+1) begin:racks
        rt_wp_spine_rack #(.PORTS(PORTS)) rack(.p(p));
    end
endmodule
// Composition bound to spec `configured.wiring_pattern.plane.v1` instantiating
// rt_wp_spine_row. Ports: inout [15:0] p. Parameters: PLANE_ORDINAL=-1.
(* rt_spec="configured.wiring_pattern.plane.v1" *)
module rt_wp_spine_plane #(parameter PLANE_ORDINAL=-1)(inout wire [15:0] p);
    rt_wp_spine_row spine_row(.p(p));
endmodule
// Composition bound to spec `configured.wiring_pattern.plane.v1` instantiating
// rt_wp_leaf_rack. Ports: inout [7:0] down; inout up. Parameters: PLANE_ORDINAL=-1,
// PLANE=0.
(* rt_spec="configured.wiring_pattern.plane.v1" *)
module rt_wp_custom_leaf_plane #(parameter PLANE_ORDINAL=-1,PLANE=0)(inout wire [7:0] down,up);
    genvar l;
    for(l=0;l<2;l=l+1) begin:leaf_racks
        rt_wp_leaf_rack #(.FIRST(2*PLANE+l),.STEP(4)) rack(
            .down(down[l*4+:4]),.up(up[l*4+:4]));
    end
endmodule
// Composition bound to spec `configured.wiring_pattern.row.v1` instantiating
// rt_small_dc_decimal_permutation, rt_wp_compute_rack, rt_wp_custom_leaf_plane,
// rt_wp_fiber. Ports: inout [15:0] up. Parameters: PAIRING_PER_NIC=0.
(* rt_spec="configured.wiring_pattern.row.v1" *)
module rt_wp_custom_row #(parameter PAIRING_PER_NIC=0)(inout wire [15:0] up);
    wire [15:0] endpoints,ordered_endpoints,down,ordered_down;
    genvar r,p,l,c,n;
    for(r=0;r<2;r=r+1) begin:racks
        rt_wp_compute_rack #(.NICS(2),.ORDINAL_BASE(r*8),.PAIRING_PER_NIC(PAIRING_PER_NIC)) rack(.p(endpoints[r*8+:8]));
        rt_small_dc_decimal_permutation #(.FIRST(r*8),.COUNT(8)) order(
            .logical_ports(ordered_endpoints[r*8+:8]),.physical_ports(endpoints[r*8+:8]));
    end
    for(p=0;p<2;p=p+1) begin:planes
        rt_wp_custom_leaf_plane #(.PLANE_ORDINAL(p),.PLANE(p)) plane(.down(down[p*8+:8]),.up(up[p*8+:8]));
        for(l=0;l<2;l=l+1) begin:leaf_order
            rt_small_dc_decimal_permutation #(.FIRST(2*p+l),.STEP(4),.COUNT(4)) order(
                .logical_ports(ordered_down[p*8+l*4+:4]),.physical_ports(down[p*8+l*4+:4]));
        end
    end
    // Preserve the authored custom callback's flat ordinal: c*2+n.
    // Original pairing uses computer parity planes. PAIRING_PER_NIC instead
    // permutes the computer patches so each NIC owns its corresponding plane.
    for(c=0;c<8;c=c+1) begin:computers
        for(n=0;n<2;n=n+1) begin:nics
            rt_wp_fiber #(.LENGTH_MM(3000)) trunk(
                .a(ordered_endpoints[c*2+n]),.b(ordered_down[(c%2)*8+n*4+c/2]));
        end
    end
endmodule
// Composition bound to spec `configured.wiring_pattern.hall.v1` instantiating
// rt_wp_custom_row, rt_wp_fiber, rt_wp_spine_plane. Ports: none. Parameters:
// PAIRING_PER_NIC=0.
(* rt_spec="configured.wiring_pattern.hall.v1" *)
module rt_wp_custom_hall #(parameter PAIRING_PER_NIC=0);
    wire [15:0] up;
    wire [31:0] spines;
    genvar r,p,k;
    for(r=0;r<1;r=r+1) begin:rows
        rt_wp_custom_row #(.PAIRING_PER_NIC(PAIRING_PER_NIC)) row(.up(up));
    end
    for(p=0;p<2;p=p+1) begin:planes
        rt_wp_spine_plane #(.PLANE_ORDINAL(p)) plane(.p(spines[p*16+:16]));
        for(k=0;k<8;k=k+1) begin:uplinks
            rt_wp_fiber #(.LENGTH_MM(12000)) cable(.a(up[p*8+k]),.b(spines[p*16+k]));
        end
    end
endmodule
// Composition bound to spec `configured.wiring_pattern.datacenter.v1` instantiating
// rt_wp_custom_hall. Ports: none. Parameters: PAIRING_PER_NIC=0.
(* rt_spec="configured.wiring_pattern.datacenter.v1" *)
module rt_wp_custom_datacenter #(parameter PAIRING_PER_NIC=0);
    rt_wp_custom_hall #(.PAIRING_PER_NIC(PAIRING_PER_NIC)) HALL();
endmodule
// Composition bound to spec `configured.wiring_pattern.row.v1` instantiating
// rt_small_dc_decimal_permutation, rt_wp_compute_rack, rt_wp_fiber, rt_wp_leaf_rack.
// Ports: inout [15:0] up.
(* rt_spec="configured.wiring_pattern.row.v1" *)
module rt_wp_mpo_row(inout wire [15:0] up);
    wire [15:0] endpoints,ordered_endpoints,down,ordered_down;
    genvar r,l,c;
    for(r=0;r<4;r=r+1) begin:racks
        rt_wp_compute_rack #(.ORDINAL_BASE(r*4)) rack(.p(endpoints[r*4+:4]));
        rt_small_dc_decimal_permutation #(.FIRST(r*4),.COUNT(4)) order(
            .logical_ports(ordered_endpoints[r*4+:4]),.physical_ports(endpoints[r*4+:4]));
    end
    for(l=0;l<2;l=l+1) begin:leaf_racks
        rt_wp_leaf_rack #(.PORTS(24),.ACTIVE(8),.FIRST(l),.STEP(2)) rack(
            .down(down[l*8+:8]),.up(up[l*8+:8]));
        rt_small_dc_decimal_permutation #(.FIRST(l),.STEP(2),.COUNT(8)) order(
            .logical_ports(ordered_down[l*8+:8]),.physical_ports(down[l*8+:8]));
    end
    for(c=0;c<16;c=c+1) begin:computers
        rt_wp_fiber #(.LENGTH_MM(1500)) trunk(.a(ordered_endpoints[c]),.b(ordered_down[(c%2)*8+c/2]));
    end
endmodule
// Composition bound to spec `configured.wiring_pattern.hall.v1` instantiating
// rt_wp_fiber, rt_wp_mpo_row, rt_wp_spine_row. Ports: none.
(* rt_spec="configured.wiring_pattern.hall.v1" *)
module rt_wp_mpo_hall;
    wire [15:0] up;
    wire [31:0] spines;
    genvar r,k;
    for(r=0;r<1;r=r+1) begin:rows
        rt_wp_mpo_row row(.up(up));
    end
    rt_wp_spine_row #(.PORTS(32)) spine_row(.p(spines));
    for(k=0;k<16;k=k+1) begin:uplinks
        rt_wp_fiber #(.LENGTH_MM(10000)) cable(.a(up[k]),.b(spines[k]));
    end
endmodule
// Composition bound to spec `configured.wiring_pattern.datacenter.v1` instantiating
// rt_wp_mpo_hall. Ports: none.
(* rt_spec="configured.wiring_pattern.datacenter.v1" *)
module rt_wp_mpo_datacenter;
    rt_wp_mpo_hall HALL();
endmodule
