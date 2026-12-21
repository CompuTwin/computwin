// Configured translations of getting-started 06 and the two cut-sheet intents.
// No vendor product, chip inventory or unprovided geometry is implied.

// ---------------------------------------------------------------------------
// Getting-started 06: one computer per compute rack, one leaf per in-row leaf
// rack, one two-port spine. COMPUTERS selects one or two complete legs.
(* blackbox, rt_spec="configured.gs06.computer.v1" *)
module rt_gs06_computer(inout wire [0:0] p); endmodule
// Black-box leaf cell bound to spec `configured.gs06.leaf.v1`. Ports: inout [1:0] p.
(* blackbox, rt_spec="configured.gs06.leaf.v1" *)
module rt_gs06_leaf(inout wire [1:0] p); endmodule
// Black-box leaf cell bound to spec `configured.gs06.spine.v1`. Ports: inout [1:0] p.
(* blackbox, rt_spec="configured.gs06.spine.v1" *)
module rt_gs06_spine(inout wire [1:0] p); endmodule
// Black-box leaf cell bound to spec `configured.gs06.fiber.v1`. Ports: inout a;
// inout b. Parameters: LENGTH_MM=0.
(* blackbox, rt_spec="configured.gs06.fiber.v1" *)
module rt_gs06_fiber #(parameter LENGTH_MM=0)(inout wire a,b); endmodule

// Composition bound to spec `configured.gs06.compute_rack.v1` instantiating
// rt_gs06_computer. Ports: inout p.
(* rt_spec="configured.gs06.compute_rack.v1" *)
module rt_gs06_compute_rack(inout wire p);
    rt_gs06_computer node(.p(p));
endmodule
// Composition bound to spec `configured.gs06.leaf_rack.v1` instantiating rt_gs06_leaf.
// Ports: inout down; inout up.
(* rt_spec="configured.gs06.leaf_rack.v1" *)
module rt_gs06_leaf_rack(inout wire down,up);
    rt_gs06_leaf leaf(.p({up,down}));
endmodule
// Composition bound to spec `configured.gs06.spine_rack.v1` instantiating
// rt_gs06_spine. Ports: inout [1:0] p.
(* rt_spec="configured.gs06.spine_rack.v1" *)
module rt_gs06_spine_rack(inout wire [1:0] p);
    rt_gs06_spine spine(.p(p));
endmodule
// Computer i patches 2 m to leaf i port 0.
(* rt_spec="configured.gs06.row.v1" *)
module rt_gs06_row #(parameter COMPUTERS=2)(inout wire [COMPUTERS-1:0] up);
    wire [COMPUTERS-1:0] endpoints,downs;
    genvar i;
    generate for(i=0;i<COMPUTERS;i=i+1) begin:racks
        rt_gs06_compute_rack rack(.p(endpoints[i]));
    end
    for(i=0;i<COMPUTERS;i=i+1) begin:leaves
        rt_gs06_leaf_rack rack(.down(downs[i]),.up(up[i]));
        rt_gs06_fiber #(.LENGTH_MM(2000)) cable(.a(endpoints[i]),.b(downs[i]));
    end endgenerate
endmodule
// Composition bound to spec `configured.gs06.row.v1` instantiating rt_gs06_spine_rack.
// Ports: inout [1:0] p.
(* rt_spec="configured.gs06.row.v1" *)
module rt_gs06_spine_row(inout wire [1:0] p);
    rt_gs06_spine_rack rack(.p(p));
endmodule
// Leaf i port 1 runs 4 m to spine port i.
(* rt_spec="configured.gs06.hall.v1" *)
module rt_gs06_hall #(parameter COMPUTERS=2);
    if(COMPUTERS<1 || COMPUTERS>2) begin:invalid_population
        rt_error_gs06_computers_must_be_one_or_two fail();
    end
    wire [COMPUTERS-1:0] up;
    wire [1:0] spine;
    rt_gs06_row #(.COMPUTERS(COMPUTERS)) row(.up(up));
    rt_gs06_spine_row spine_row(.p(spine));
    genvar i;
    generate for(i=0;i<COMPUTERS;i=i+1) begin:uplinks
        rt_gs06_fiber #(.LENGTH_MM(4000)) cable(.a(up[i]),.b(spine[i]));
    end endgenerate
endmodule
// Composition bound to spec `configured.gs06.datacenter.v1` instantiating rt_gs06_hall.
// Ports: none. Parameters: COMPUTERS=2.
(* rt_spec="configured.gs06.datacenter.v1" *)
module rt_gs06_datacenter #(parameter COMPUTERS=2);
    rt_gs06_hall #(.COMPUTERS(COMPUTERS)) HALL();
endmodule

// ---------------------------------------------------------------------------
// Cut-sheet walkthrough co-constraints: two-computer racks, one four-port leaf
// per leaf rack, one two-port spine per spine rack.
(* blackbox, rt_spec="configured.cutsheet_co.computer.v1" *)
module rt_cutsheet_co_computer(inout wire [0:0] p); endmodule
// Black-box leaf cell bound to spec `configured.cutsheet_co.leaf.v1`. Ports:
// inout [3:0] p.
(* blackbox, rt_spec="configured.cutsheet_co.leaf.v1" *)
module rt_cutsheet_co_leaf(inout wire [3:0] p); endmodule
// Black-box leaf cell bound to spec `configured.cutsheet_co.spine.v1`. Ports:
// inout [1:0] p.
(* blackbox, rt_spec="configured.cutsheet_co.spine.v1" *)
module rt_cutsheet_co_spine(inout wire [1:0] p); endmodule
// Black-box leaf cell bound to spec `configured.cutsheet_co.fiber.v1`. Ports: inout a;
// inout b. Parameters: LENGTH_MM=0.
(* blackbox, rt_spec="configured.cutsheet_co.fiber.v1" *)
module rt_cutsheet_co_fiber #(parameter LENGTH_MM=0)(inout wire a,b); endmodule

// Composition bound to spec `configured.cutsheet_co.compute_rack.v1` instantiating
// rt_cutsheet_co_computer. Ports: inout [1:0] p.
(* rt_spec="configured.cutsheet_co.compute_rack.v1" *)
module rt_cutsheet_co_compute_rack(inout wire [1:0] p);
    genvar n;
    generate for(n=0;n<2;n=n+1) begin:nodes
        rt_cutsheet_co_computer node(.p(p[n]));
    end endgenerate
endmodule
// Composition bound to spec `configured.cutsheet_co.leaf_rack.v1` instantiating
// rt_cutsheet_co_leaf. Ports: inout [1:0] down; inout up.
(* rt_spec="configured.cutsheet_co.leaf_rack.v1" *)
module rt_cutsheet_co_leaf_rack(inout wire [1:0] down,up);
    rt_cutsheet_co_leaf leaf(.p({up,down}));
endmodule
// Composition bound to spec `configured.cutsheet_co.spine_rack.v1` instantiating
// rt_cutsheet_co_spine. Ports: inout [1:0] p.
(* rt_spec="configured.cutsheet_co.spine_rack.v1" *)
module rt_cutsheet_co_spine_rack(inout wire [1:0] p);
    rt_cutsheet_co_spine spine(.p(p));
endmodule
// Computer n of rack r patches 3 m to leaf n port r.
(* rt_spec="configured.cutsheet_co.row.v1" *)
module rt_cutsheet_co_row(inout wire [3:0] up);
    wire [3:0] endpoints,downs;
    genvar r,l;
    generate for(r=0;r<2;r=r+1) begin:racks
        rt_cutsheet_co_compute_rack rack(.p(endpoints[r*2+:2]));
    end
    for(l=0;l<2;l=l+1) begin:leaves
        rt_cutsheet_co_leaf_rack rack(.down(downs[l*2+:2]),.up(up[l*2+:2]));
        for(r=0;r<2;r=r+1) begin:computers
            rt_cutsheet_co_fiber #(.LENGTH_MM(3000)) cable(.a(endpoints[r*2+l]),.b(downs[l*2+r]));
        end
    end endgenerate
endmodule
// Composition bound to spec `configured.cutsheet_co.row.v1` instantiating
// rt_cutsheet_co_spine_rack. Ports: inout [3:0] p.
(* rt_spec="configured.cutsheet_co.row.v1" *)
module rt_cutsheet_co_spine_row(inout wire [3:0] p);
    genvar s;
    generate for(s=0;s<2;s=s+1) begin:racks
        rt_cutsheet_co_spine_rack rack(.p(p[s*2+:2]));
    end endgenerate
endmodule
// Leaf l uplink k runs 18 m to spine (l+k)%2 port l.
(* rt_spec="configured.cutsheet_co.hall.v1" *)
module rt_cutsheet_co_hall;
    wire [3:0] up,spines;
    rt_cutsheet_co_row row(.up(up));
    rt_cutsheet_co_spine_row spine_row(.p(spines));
    genvar l,k;
    generate for(l=0;l<2;l=l+1) begin:leaves
        for(k=0;k<2;k=k+1) begin:uplinks
            rt_cutsheet_co_fiber #(.LENGTH_MM(18000)) cable(.a(up[l*2+k]),.b(spines[((l+k)%2)*2+l]));
        end
    end endgenerate
endmodule
// Composition bound to spec `configured.cutsheet_co.datacenter.v1` instantiating
// rt_cutsheet_co_hall. Ports: none.
(* rt_spec="configured.cutsheet_co.datacenter.v1" *)
module rt_cutsheet_co_datacenter;
    rt_cutsheet_co_hall HALL();
endmodule

// ---------------------------------------------------------------------------
// Cut-sheet sample inference: eight MPO12 computers patch 1 m to the compute
// rack panel, trunk 3 m to the leaf rack panel and drop 1 m to leaf ports 0..7.
// Leaf ports 16..23 run 6 m direct to spine ports 0..7.
(* blackbox, rt_spec="configured.cutsheet_infer.computer.v1" *)
module rt_cutsheet_infer_computer(inout wire [0:0] p); endmodule
// Black-box leaf cell bound to spec `configured.cutsheet_infer.leaf.v1`. Ports:
// inout [31:0] p.
(* blackbox, rt_spec="configured.cutsheet_infer.leaf.v1" *)
module rt_cutsheet_infer_leaf(inout wire [31:0] p); endmodule
// Black-box leaf cell bound to spec `configured.cutsheet_infer.spine.v1`. Ports:
// inout [31:0] p.
(* blackbox, rt_spec="configured.cutsheet_infer.spine.v1" *)
module rt_cutsheet_infer_spine(inout wire [31:0] p); endmodule
// Black-box leaf cell bound to spec `configured.cutsheet_infer.panel8.v1`. Ports:
// inout [7:0] front; inout back.
(* blackbox, rt_spec="configured.cutsheet_infer.panel8.v1" *)
module rt_cutsheet_infer_panel8(inout wire [7:0] front,back); endmodule
// Black-box leaf cell bound to spec `configured.cutsheet_infer.fiber.v1`. Ports:
// inout a; inout b. Parameters: LENGTH_MM=0.
(* blackbox, rt_spec="configured.cutsheet_infer.fiber.v1" *)
module rt_cutsheet_infer_fiber #(parameter LENGTH_MM=0)(inout wire a,b); endmodule

// Composition bound to spec `configured.cutsheet_infer.compute_rack.v1` instantiating
// rt_cutsheet_infer_computer, rt_cutsheet_infer_fiber, rt_cutsheet_infer_panel8. Ports:
// inout [7:0] p.
(* rt_spec="configured.cutsheet_infer.compute_rack.v1" *)
module rt_cutsheet_infer_compute_rack(inout wire [7:0] p);
    wire [7:0] front;
    rt_cutsheet_infer_panel8 panel(.front(front),.back(p));
    genvar n;
    generate for(n=0;n<8;n=n+1) begin:nodes
        wire nic;
        rt_cutsheet_infer_computer node(.p(nic));
        rt_cutsheet_infer_fiber #(.LENGTH_MM(1000)) patch(.a(nic),.b(front[n]));
    end endgenerate
endmodule
// Composition bound to spec `configured.cutsheet_infer.leaf_rack.v1` instantiating
// rt_cutsheet_infer_fiber, rt_cutsheet_infer_leaf, rt_cutsheet_infer_panel8. Ports:
// inout [7:0] down; inout up.
(* rt_spec="configured.cutsheet_infer.leaf_rack.v1" *)
module rt_cutsheet_infer_leaf_rack(inout wire [7:0] down,up);
    wire [7:0] front;
    wire [31:0] leaf_p;
    rt_cutsheet_infer_panel8 panel(.front(front),.back(down));
    rt_cutsheet_infer_leaf leaf(.p(leaf_p));
    assign up=leaf_p[16+:8];
    genvar k;
    generate for(k=0;k<8;k=k+1) begin:drops
        rt_cutsheet_infer_fiber #(.LENGTH_MM(1000)) cable(.a(front[k]),.b(leaf_p[k]));
    end endgenerate
endmodule
// Composition bound to spec `configured.cutsheet_infer.spine_rack.v1` instantiating
// rt_cutsheet_infer_spine. Ports: inout [7:0] p.
(* rt_spec="configured.cutsheet_infer.spine_rack.v1" *)
module rt_cutsheet_infer_spine_rack(inout wire [7:0] p);
    wire [23:0] vacant;
    rt_cutsheet_infer_spine spine(.p({vacant,p}));
endmodule
// Composition bound to spec `configured.cutsheet_infer.row.v1` instantiating
// rt_cutsheet_infer_compute_rack, rt_cutsheet_infer_fiber, rt_cutsheet_infer_leaf_rack.
// Ports: inout [7:0] up.
(* rt_spec="configured.cutsheet_infer.row.v1" *)
module rt_cutsheet_infer_row(inout wire [7:0] up);
    wire [7:0] endpoints,downs;
    genvar r,k;
    generate for(r=0;r<1;r=r+1) begin:racks
        rt_cutsheet_infer_compute_rack rack(.p(endpoints));
    end
    for(r=0;r<1;r=r+1) begin:leaves
        rt_cutsheet_infer_leaf_rack rack(.down(downs),.up(up));
    end
    for(k=0;k<8;k=k+1) begin:trunks
        rt_cutsheet_infer_fiber #(.LENGTH_MM(3000)) cable(.a(endpoints[k]),.b(downs[k]));
    end endgenerate
endmodule
// Composition bound to spec `configured.cutsheet_infer.row.v1` instantiating
// rt_cutsheet_infer_spine_rack. Ports: inout [7:0] p.
(* rt_spec="configured.cutsheet_infer.row.v1" *)
module rt_cutsheet_infer_spine_row(inout wire [7:0] p);
    rt_cutsheet_infer_spine_rack rack(.p(p));
endmodule
// Composition bound to spec `configured.cutsheet_infer.hall.v1` instantiating
// rt_cutsheet_infer_fiber, rt_cutsheet_infer_row, rt_cutsheet_infer_spine_row. Ports:
// none.
(* rt_spec="configured.cutsheet_infer.hall.v1" *)
module rt_cutsheet_infer_hall;
    wire [7:0] up,spine;
    rt_cutsheet_infer_row row(.up(up));
    rt_cutsheet_infer_spine_row spine_row(.p(spine));
    genvar k;
    generate for(k=0;k<8;k=k+1) begin:uplinks
        rt_cutsheet_infer_fiber #(.LENGTH_MM(6000)) cable(.a(up[k]),.b(spine[k]));
    end endgenerate
endmodule
// Composition bound to spec `configured.cutsheet_infer.datacenter.v1` instantiating
// rt_cutsheet_infer_hall. Ports: none.
(* rt_spec="configured.cutsheet_infer.datacenter.v1" *)
module rt_cutsheet_infer_datacenter;
    rt_cutsheet_infer_hall HALL();
endmodule
