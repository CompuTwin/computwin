// Source-configured mixed heights. Names establish neither vendor products nor chips.

// Black-box leaf cell bound to spec `configured.mixed_height.ai.small.v1`. Ports:
// inout p.
(* blackbox, rt_spec="configured.mixed_height.ai.small.v1" *)
module rt_mixed_ai_small(inout wire p); endmodule

// Black-box leaf cell bound to spec `configured.mixed_height.ai.large.v1`. Ports:
// inout p.
(* blackbox, rt_spec="configured.mixed_height.ai.large.v1" *)
module rt_mixed_ai_large(inout wire p); endmodule

// Black-box leaf cell bound to spec `configured.mixed_height.ai.leaf.v1`. Ports:
// inout [47:0] p.
(* blackbox, rt_spec="configured.mixed_height.ai.leaf.v1" *)
module rt_mixed_ai_leaf(inout wire [47:0] p); endmodule

// Black-box leaf cell bound to spec `configured.mixed_height.ai.spine.v1`. Ports:
// inout [63:0] p.
(* blackbox, rt_spec="configured.mixed_height.ai.spine.v1" *)
module rt_mixed_ai_spine(inout wire [63:0] p); endmodule

// Black-box leaf cell bound to spec `configured.mixed_height.ai.compute_panel.v1`.
// Ports: inout [7:0] front; inout back.
(* blackbox, rt_spec="configured.mixed_height.ai.compute_panel.v1" *)
module rt_mixed_ai_compute_panel(inout wire [7:0] front,back); endmodule

// Black-box leaf cell bound to spec `configured.mixed_height.ai.leaf_panel.v1`. Ports:
// inout [31:0] front; inout back.
(* blackbox, rt_spec="configured.mixed_height.ai.leaf_panel.v1" *)
module rt_mixed_ai_leaf_panel(inout wire [31:0] front,back); endmodule

// Black-box leaf cell bound to spec `configured.mixed_height.ai.fiber.v1`. Ports:
// inout a; inout b. Parameters: LENGTH_MM=0.
(* blackbox, rt_spec="configured.mixed_height.ai.fiber.v1" *)
module rt_mixed_ai_fiber #(parameter LENGTH_MM=0)(inout wire a,b); endmodule

// Composition bound to spec `configured.mixed_height.ai.compute_rack.v1` instantiating
// rt_mixed_ai_compute_panel, rt_mixed_ai_fiber, rt_mixed_ai_large, rt_mixed_ai_small,
// rt_small_dc_decimal_permutation. Ports: inout [7:0] p. Parameters: INDEX=0.
(* rt_spec="configured.mixed_height.ai.compute_rack.v1" *)
module rt_mixed_ai_compute_rack #(parameter INDEX=0)(inout wire [7:0] p);
    wire [7:0] nodes_p,front,ordered;
    rt_mixed_ai_compute_panel panel(.front(front),.back(p));
    rt_small_dc_decimal_permutation #(.FIRST(INDEX*8),.COUNT(8)) order(.logical_ports(ordered),.physical_ports(front));
    genvar n;
    for(n=0;n<4;n=n+1) begin:large
        rt_mixed_ai_large node(.p(nodes_p[0+n]));
    end
    for(n=0;n<4;n=n+1) begin:small
        rt_mixed_ai_small node(.p(nodes_p[4+n]));
    end
    for(n=0;n<8;n=n+1) begin:patches
        rt_mixed_ai_fiber #(.LENGTH_MM(1000)) cable(.a(nodes_p[n]),.b(ordered[n]));
    end
endmodule

// Composition bound to spec `configured.mixed_height.ai.leaf_rack.v1` instantiating
// rt_mixed_ai_fiber, rt_mixed_ai_leaf, rt_mixed_ai_leaf_panel,
// rt_small_dc_decimal_permutation. Ports: inout [31:0] down; inout [10:0] up.
// Parameters: INDEX=0.
(* rt_spec="configured.mixed_height.ai.leaf_rack.v1" *)
module rt_mixed_ai_leaf_rack #(parameter INDEX=0)(inout wire [31:0] down,inout wire [10:0] up);
    wire [31:0] front,ordered; wire [47:0] ports;
    rt_mixed_ai_leaf leaf(.p(ports)); rt_mixed_ai_leaf_panel panel(.front(front),.back(down));
    assign up=ports[36+:11];
    rt_small_dc_decimal_permutation #(.FIRST(INDEX),.STEP(1),.COUNT(32)) order(.logical_ports(ordered),.physical_ports(front));
    genvar p; for(p=0;p<32;p=p+1) begin:patches
        rt_mixed_ai_fiber #(.LENGTH_MM(1000)) cable(.a(ordered[p]),.b(ports[p]));
    end
endmodule

// Composition bound to spec `configured.mixed_height.ai.spine_rack.v1` instantiating
// rt_mixed_ai_spine. Ports: inout [63:0] p.
(* rt_spec="configured.mixed_height.ai.spine_rack.v1" *)
module rt_mixed_ai_spine_rack(inout wire [63:0] p); rt_mixed_ai_spine spine(.p(p)); endmodule

// Composition bound to spec `configured.mixed_height.ai.row.v1` instantiating
// rt_mixed_ai_spine_rack. Ports: inout [63:0] p.
(* rt_spec="configured.mixed_height.ai.row.v1" *)
module rt_mixed_ai_spine_row(inout wire [63:0] p); rt_mixed_ai_spine_rack rack(.p(p)); endmodule

// Composition bound to spec `configured.mixed_height.ai.row.v1` instantiating
// rt_mixed_ai_compute_rack, rt_mixed_ai_fiber, rt_mixed_ai_leaf_rack,
// rt_small_dc_decimal_permutation. Ports: inout [10:0] up.
(* rt_spec="configured.mixed_height.ai.row.v1" *)
module rt_mixed_ai_row(inout wire [10:0] up);
    wire [31:0] endpoints,ordered_endpoints,leaf_back,ordered_leaves;
    genvar r,l,c;
    for(r=0;r<4;r=r+1) begin:racks
        rt_mixed_ai_compute_rack #(.INDEX(r)) rack(.p(endpoints[r*8+:8]));
        rt_small_dc_decimal_permutation #(.FIRST(r*8),.COUNT(8)) order(.logical_ports(ordered_endpoints[r*8+:8]),.physical_ports(endpoints[r*8+:8]));
    end
    for(l=0;l<1;l=l+1) begin:leaves
        rt_mixed_ai_leaf_rack #(.INDEX(l)) rack(.down(leaf_back[l*32+:32]),.up(up[l*11+:11]));
        rt_small_dc_decimal_permutation #(.FIRST(l),.STEP(1),.COUNT(32)) order(.logical_ports(ordered_leaves[l*32+:32]),.physical_ports(leaf_back[l*32+:32]));
    end
    for(c=0;c<32;c=c+1) begin:trunks
        rt_mixed_ai_fiber #(.LENGTH_MM(3000)) cable(.a(ordered_endpoints[c]),.b(ordered_leaves[(c%1)*32+c/1]));
    end
endmodule

// Composition bound to spec `configured.mixed_height.ai.hall.v1` instantiating
// rt_mixed_ai_fiber, rt_mixed_ai_row, rt_mixed_ai_spine_row. Ports: none.
(* rt_spec="configured.mixed_height.ai.hall.v1" *)
module rt_mixed_ai_hall;
    wire [10:0] up; wire [63:0] spines;
    genvar r,l,k;
    for(r=0;r<1;r=r+1) begin:rows rt_mixed_ai_row row(.up(up)); end
    rt_mixed_ai_spine_row spine_row(.p(spines));
    for(l=0;l<1;l=l+1) begin:leaves
        for(k=0;k<11;k=k+1) begin:ports
            rt_mixed_ai_fiber #(.LENGTH_MM(6000)) cable(.a(up[l*11+k]),.b(spines[l*11+k]));
        end
    end
endmodule

// Composition bound to spec `configured.mixed_height.ai.datacenter.v1` instantiating
// rt_mixed_ai_hall. Ports: none.
(* rt_spec="configured.mixed_height.ai.datacenter.v1" *)
module rt_mixed_ai_datacenter; rt_mixed_ai_hall HALL(); endmodule

// Black-box leaf cell bound to spec `configured.mixed_height.enterprise.small.v1`.
// Ports: inout p.
(* blackbox, rt_spec="configured.mixed_height.enterprise.small.v1" *)
module rt_mixed_enterprise_small(inout wire p); endmodule

// Black-box leaf cell bound to spec `configured.mixed_height.enterprise.large.v1`.
// Ports: inout p.
(* blackbox, rt_spec="configured.mixed_height.enterprise.large.v1" *)
module rt_mixed_enterprise_large(inout wire p); endmodule

// Black-box leaf cell bound to spec `configured.mixed_height.enterprise.leaf.v1`.
// Ports: inout [63:0] p.
(* blackbox, rt_spec="configured.mixed_height.enterprise.leaf.v1" *)
module rt_mixed_enterprise_leaf(inout wire [63:0] p); endmodule

// Black-box leaf cell bound to spec `configured.mixed_height.enterprise.spine.v1`.
// Ports: inout [63:0] p.
(* blackbox, rt_spec="configured.mixed_height.enterprise.spine.v1" *)
module rt_mixed_enterprise_spine(inout wire [63:0] p); endmodule

// Black-box leaf cell bound to spec
// `configured.mixed_height.enterprise.compute_panel.v1`. Ports: inout [9:0] front;
// inout back.
(* blackbox, rt_spec="configured.mixed_height.enterprise.compute_panel.v1" *)
module rt_mixed_enterprise_compute_panel(inout wire [9:0] front,back); endmodule

// Black-box leaf cell bound to spec `configured.mixed_height.enterprise.leaf_panel.v1`.
// Ports: inout [19:0] front; inout back.
(* blackbox, rt_spec="configured.mixed_height.enterprise.leaf_panel.v1" *)
module rt_mixed_enterprise_leaf_panel(inout wire [19:0] front,back); endmodule

// Black-box leaf cell bound to spec `configured.mixed_height.enterprise.fiber.v1`.
// Ports: inout a; inout b. Parameters: LENGTH_MM=0.
(* blackbox, rt_spec="configured.mixed_height.enterprise.fiber.v1" *)
module rt_mixed_enterprise_fiber #(parameter LENGTH_MM=0)(inout wire a,b); endmodule

// Composition bound to spec `configured.mixed_height.enterprise.compute_rack.v1`
// instantiating rt_mixed_enterprise_compute_panel, rt_mixed_enterprise_fiber,
// rt_mixed_enterprise_large, rt_mixed_enterprise_small,
// rt_small_dc_decimal_permutation. Ports: inout [9:0] p. Parameters: INDEX=0.
(* rt_spec="configured.mixed_height.enterprise.compute_rack.v1" *)
module rt_mixed_enterprise_compute_rack #(parameter INDEX=0)(inout wire [9:0] p);
    wire [9:0] nodes_p,front,ordered;
    rt_mixed_enterprise_compute_panel panel(.front(front),.back(p));
    rt_small_dc_decimal_permutation #(.FIRST(INDEX*10),.COUNT(10)) order(.logical_ports(ordered),.physical_ports(front));
    genvar n;
    for(n=0;n<2;n=n+1) begin:large
        rt_mixed_enterprise_large node(.p(nodes_p[8+n]));
    end
    for(n=0;n<8;n=n+1) begin:small
        rt_mixed_enterprise_small node(.p(nodes_p[0+n]));
    end
    for(n=0;n<10;n=n+1) begin:patches
        rt_mixed_enterprise_fiber #(.LENGTH_MM(1000)) cable(.a(nodes_p[n]),.b(ordered[n]));
    end
endmodule

// Composition bound to spec `configured.mixed_height.enterprise.leaf_rack.v1`
// instantiating rt_mixed_enterprise_fiber, rt_mixed_enterprise_leaf,
// rt_mixed_enterprise_leaf_panel, rt_small_dc_decimal_permutation. Ports:
// inout [19:0] down; inout [19:0] up. Parameters: INDEX=0.
(* rt_spec="configured.mixed_height.enterprise.leaf_rack.v1" *)
module rt_mixed_enterprise_leaf_rack #(parameter INDEX=0)(inout wire [19:0] down,inout wire [19:0] up);
    wire [19:0] front,ordered; wire [63:0] ports;
    rt_mixed_enterprise_leaf leaf(.p(ports)); rt_mixed_enterprise_leaf_panel panel(.front(front),.back(down));
    assign up=ports[32+:20];
    rt_small_dc_decimal_permutation #(.FIRST(INDEX),.STEP(2),.COUNT(20)) order(.logical_ports(ordered),.physical_ports(front));
    genvar p; for(p=0;p<20;p=p+1) begin:patches
        rt_mixed_enterprise_fiber #(.LENGTH_MM(1000)) cable(.a(ordered[p]),.b(ports[p]));
    end
endmodule

// Composition bound to spec `configured.mixed_height.enterprise.spine_rack.v1`
// instantiating rt_mixed_enterprise_spine. Ports: inout [63:0] p.
(* rt_spec="configured.mixed_height.enterprise.spine_rack.v1" *)
module rt_mixed_enterprise_spine_rack(inout wire [63:0] p); rt_mixed_enterprise_spine spine(.p(p)); endmodule

// Composition bound to spec `configured.mixed_height.enterprise.row.v1` instantiating
// rt_mixed_enterprise_spine_rack. Ports: inout [63:0] p.
(* rt_spec="configured.mixed_height.enterprise.row.v1" *)
module rt_mixed_enterprise_spine_row(inout wire [63:0] p); rt_mixed_enterprise_spine_rack rack(.p(p)); endmodule

// Composition bound to spec `configured.mixed_height.enterprise.row.v1` instantiating
// rt_mixed_enterprise_compute_rack, rt_mixed_enterprise_fiber,
// rt_mixed_enterprise_leaf_rack, rt_small_dc_decimal_permutation. Ports:
// inout [39:0] up.
(* rt_spec="configured.mixed_height.enterprise.row.v1" *)
module rt_mixed_enterprise_row(inout wire [39:0] up);
    wire [39:0] endpoints,ordered_endpoints,leaf_back,ordered_leaves;
    genvar r,l,c;
    for(r=0;r<4;r=r+1) begin:racks
        rt_mixed_enterprise_compute_rack #(.INDEX(r)) rack(.p(endpoints[r*10+:10]));
        rt_small_dc_decimal_permutation #(.FIRST(r*10),.COUNT(10)) order(.logical_ports(ordered_endpoints[r*10+:10]),.physical_ports(endpoints[r*10+:10]));
    end
    for(l=0;l<2;l=l+1) begin:leaves
        rt_mixed_enterprise_leaf_rack #(.INDEX(l)) rack(.down(leaf_back[l*20+:20]),.up(up[l*20+:20]));
        rt_small_dc_decimal_permutation #(.FIRST(l),.STEP(2),.COUNT(20)) order(.logical_ports(ordered_leaves[l*20+:20]),.physical_ports(leaf_back[l*20+:20]));
    end
    for(c=0;c<40;c=c+1) begin:trunks
        rt_mixed_enterprise_fiber #(.LENGTH_MM(3000)) cable(.a(ordered_endpoints[c]),.b(ordered_leaves[(c%2)*20+c/2]));
    end
endmodule

// Composition bound to spec `configured.mixed_height.enterprise.hall.v1` instantiating
// rt_mixed_enterprise_fiber, rt_mixed_enterprise_row, rt_mixed_enterprise_spine_row.
// Ports: none.
(* rt_spec="configured.mixed_height.enterprise.hall.v1" *)
module rt_mixed_enterprise_hall;
    wire [39:0] up; wire [63:0] spines;
    genvar r,l,k;
    for(r=0;r<1;r=r+1) begin:rows rt_mixed_enterprise_row row(.up(up)); end
    rt_mixed_enterprise_spine_row spine_row(.p(spines));
    for(l=0;l<2;l=l+1) begin:leaves
        for(k=0;k<20;k=k+1) begin:ports
            rt_mixed_enterprise_fiber #(.LENGTH_MM(6000)) cable(.a(up[l*20+k]),.b(spines[l*20+k]));
        end
    end
endmodule

// Composition bound to spec `configured.mixed_height.enterprise.datacenter.v1`
// instantiating rt_mixed_enterprise_hall. Ports: none.
(* rt_spec="configured.mixed_height.enterprise.datacenter.v1" *)
module rt_mixed_enterprise_datacenter; rt_mixed_enterprise_hall HALL(); endmodule
