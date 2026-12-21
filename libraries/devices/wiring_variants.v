// Explicit whole-connector composition; hardware facts come from project specifications.
(* rt_spec="configured.small_dc.leaf_rack.v1" *)
module rt_variant_leaf_rack #(parameter PORTS=0, ACTIVE_DOWN=0, LEAF_INDEX=0, LEAVES=2)(
    inout wire [ACTIVE_DOWN-1:0] down,up
);
    wire [ACTIVE_DOWN-1:0] front,ordered_front;
    rt_small_dc_decimal_permutation #(.FIRST(LEAF_INDEX),.STEP(LEAVES),.COUNT(ACTIVE_DOWN)) order(.logical_ports(ordered_front),.physical_ports(front));
    wire [PORTS-1:0] p;
    rt_small_dc_leaf_panel #(.POSITIONS(ACTIVE_DOWN)) panel(.front(front),.back(down));
    rt_small_dc_leaf #(.PORTS(PORTS)) leaf(.p(p));
    assign up=p[PORTS/2+:ACTIVE_DOWN];
    genvar k;
    for(k=0;k<ACTIVE_DOWN;k=k+1) begin:patches
        rt_small_dc_fiber #(.LENGTH_MM(1000)) cable(.a(ordered_front[k]),.b(p[k]));
    end
endmodule

// Composition bound to spec `configured.small_dc.row.v1` instantiating
// rt_small_dc_compute_rack, rt_small_dc_decimal_permutation, rt_small_dc_fiber,
// rt_variant_leaf_rack. Ports: inout [31:0] up.
(* rt_spec="configured.small_dc.row.v1" *)
module rt_variant_dedicated_compute_row(inout wire [31:0] up);
    wire [31:0] endpoints,ordered_endpoints,down,ordered_down;
    genvar r,l,c;
    for(r=0;r<8;r=r+1) begin:racks
        rt_small_dc_compute_rack #(.ORDINAL_BASE(r*4)) rack(.p(endpoints[r*4+:4]));
        rt_small_dc_decimal_permutation #(.FIRST(r*4),.COUNT(4)) order(
            .logical_ports(ordered_endpoints[r*4+:4]),.physical_ports(endpoints[r*4+:4]));
    end
    for(l=0;l<4;l=l+1) begin:leaves
        rt_variant_leaf_rack #(.PORTS(32),.ACTIVE_DOWN(8),.LEAF_INDEX(l),.LEAVES(4)) rack(
            .down(down[l*8+:8]),.up(up[l*8+:8]));
        rt_small_dc_decimal_permutation #(.FIRST(l),.STEP(4),.COUNT(8)) order(
            .logical_ports(ordered_down[l*8+:8]),.physical_ports(down[l*8+:8]));
    end
    for(c=0;c<32;c=c+1) begin:computers
        rt_small_dc_fiber #(.LENGTH_MM(2000)) trunk(
            .a(ordered_endpoints[c]),.b(ordered_down[(c%4)*8+c/4]));
    end
endmodule
// Composition bound to spec `configured.small_dc.hall.v1` instantiating
// rt_variant_dedicated_compute_row. Ports: inout [31:0] up.
(* rt_spec="configured.small_dc.hall.v1" *)
module rt_variant_compute_hall(inout wire [31:0] up);
    genvar r;
    for(r=0;r<1;r=r+1) begin:rows
        rt_variant_dedicated_compute_row row(.up(up));
    end
endmodule
// Composition bound to spec `configured.small_dc.hall.v1` instantiating
// rt_small_dc_spine_row. Ports: inout [63:0] p.
(* rt_spec="configured.small_dc.hall.v1" *)
module rt_variant_spine_hall(inout wire [63:0] p);
    rt_small_dc_spine_row #(.PORTS(32)) spine_row(.p(p));
endmodule
// Composition bound to spec `configured.small_dc.datacenter.v1` instantiating
// rt_small_dc_rotated_uplinks, rt_variant_compute_hall, rt_variant_spine_hall. Ports:
// none.
(* rt_spec="configured.small_dc.datacenter.v1" *)
module rt_variant_dedicated_datacenter;
    wire [31:0] up;
    wire [63:0] spines;
    genvar h;
    for(h=0;h<2;h=h+1) begin:halls
        if(h==0) begin:compute
            rt_variant_compute_hall hall(.up(up));
        end else begin:spine
            rt_variant_spine_hall hall(.p(spines));
        end
    end
    rt_small_dc_rotated_uplinks #(.LEAVES(4),.SPINES(2),.UPLINKS(8),
        .SPINE_PORTS(32),.LENGTH_MM(30000)) uplinks(.leaves(up),.spines(spines));
endmodule

// Fixed four-bit permutation table. Each nibble maps a source ordinal to its
// destination ordinal; changing cable order does not change device inventory.
module rt_variant_permuted_panel_order #(parameter BASE=0,
    parameter [63:0] PERMUTATION=64'h69c1a5e38f4b0d27)(
    inout wire [3:0] logical_ports,physical_ports
);
    function integer decimal_order;
        input integer value;
        begin decimal_order=value<2 ? value : (value>=10 ? value-8 : value+6); end
    endfunction
    function integer rank;
        input integer index;
        integer i,value;
        begin
            value=(PERMUTATION >> (4*(BASE+index))) & 15;
            rank=0;
            for(i=0;i<4;i=i+1)
                if(decimal_order((PERMUTATION >> (4*(BASE+i))) & 15)<decimal_order(value))
                    rank=rank+1;
        end
    endfunction
    genvar c;
    for(c=0;c<4;c=c+1) begin:positions
        assign logical_ports[c]=physical_ports[rank(c)];
    end
endmodule
// Composition bound to spec `configured.small_dc.compute_rack.v1` instantiating
// rt_small_dc_compute_panel, rt_small_dc_computer, rt_small_dc_fiber,
// rt_variant_permuted_panel_order. Ports: inout [3:0] p. Parameters: BASE=0.
(* rt_spec="configured.small_dc.compute_rack.v1" *)
module rt_variant_permuted_rack #(parameter BASE=0)(inout wire [3:0] p);
    wire [3:0] front,ordered_front,nic;
    rt_variant_permuted_panel_order #(.BASE(BASE)) order(
        .logical_ports(ordered_front),.physical_ports(front));
    rt_small_dc_compute_panel panel(.front(front),.back(p));
    genvar c;
    for(c=0;c<4;c=c+1) begin:nodes
        rt_small_dc_computer node(.p(nic[c]));
        rt_small_dc_fiber #(.LENGTH_MM(1000)) patch(.a(nic[c]),.b(ordered_front[c]));
    end
endmodule
// Composition bound to spec `configured.small_dc.row.v1` instantiating
// rt_small_dc_decimal_permutation, rt_small_dc_fiber, rt_variant_leaf_rack,
// rt_variant_permuted_panel_order, rt_variant_permuted_rack. Ports: inout [15:0] up.
(* rt_spec="configured.small_dc.row.v1" *)
module rt_variant_permuted_row(inout wire [15:0] up);
    localparam [63:0] PERMUTATION=64'h69c1a5e38f4b0d27;
    wire [15:0] endpoints,ordered_endpoints,down,ordered_down;
    genvar r,l,c;
    for(r=0;r<4;r=r+1) begin:racks
        rt_variant_permuted_rack #(.BASE(r*4)) rack(.p(endpoints[r*4+:4]));
        rt_variant_permuted_panel_order #(.BASE(r*4)) order(
            .logical_ports(ordered_endpoints[r*4+:4]),.physical_ports(endpoints[r*4+:4]));
    end
    for(l=0;l<2;l=l+1) begin:leaves
        rt_variant_leaf_rack #(.PORTS(24),.ACTIVE_DOWN(8),.LEAF_INDEX(l)) rack(
            .down(down[l*8+:8]),.up(up[l*8+:8]));
        rt_small_dc_decimal_permutation #(.FIRST(l),.STEP(2),.COUNT(8)) order(
            .logical_ports(ordered_down[l*8+:8]),.physical_ports(down[l*8+:8]));
    end
    for(c=0;c<16;c=c+1) begin:computers
        localparam DST=(PERMUTATION >> (4*c)) & 15;
        rt_small_dc_fiber #(.LENGTH_MM(1500)) trunk(
            .a(ordered_endpoints[c]),.b(ordered_down[(DST%2)*8+DST/2]));
    end
endmodule
// Composition bound to spec `configured.small_dc.row.v1` instantiating
// rt_small_dc_spine_rack. Ports: inout [31:0] p.
(* rt_spec="configured.small_dc.row.v1" *)
module rt_variant_single_spine_row(inout wire [31:0] p);
    genvar s;
    for(s=0;s<1;s=s+1) begin:spines
        rt_small_dc_spine_rack #(.PORTS(32)) rack(.p(p));
    end
endmodule
// Composition bound to spec `configured.small_dc.hall.v1` instantiating
// rt_small_dc_rotated_uplinks, rt_variant_permuted_row, rt_variant_single_spine_row.
// Ports: none.
(* rt_spec="configured.small_dc.hall.v1" *)
module rt_variant_permuted_hall;
    wire [15:0] up;
    wire [31:0] spines;
    genvar r;
    for(r=0;r<1;r=r+1) begin:rows
        rt_variant_permuted_row row(.up(up));
    end
    rt_variant_single_spine_row spine_row(.p(spines));
    rt_small_dc_rotated_uplinks #(.LEAVES(2),.SPINES(1),.UPLINKS(8),
        .SPINE_PORTS(32),.LENGTH_MM(10000)) uplinks(.leaves(up),.spines(spines));
endmodule
// Composition bound to spec `configured.small_dc.datacenter.v1` instantiating
// rt_variant_permuted_hall. Ports: none.
(* rt_spec="configured.small_dc.datacenter.v1" *)
module rt_variant_permuted_datacenter;
    rt_variant_permuted_hall HALL();
endmodule
