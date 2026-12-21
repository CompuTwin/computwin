// Configured InfiniBand devices; no vendor SKU, chip inventory or electrical lane mapping is implied.

// Black-box leaf cell bound to spec `configured.ib32.computer.v1`. Ports:
// inout [3:0] p.
(* blackbox, rt_spec="configured.ib32.computer.v1" *)
module rt_ib32_computer(inout wire [3:0] p); endmodule

// Black-box leaf cell bound to spec `configured.ib32.leaf.v1`. Ports: inout [31:0] p.
(* blackbox, rt_spec="configured.ib32.leaf.v1" *)
module rt_ib32_leaf(inout wire [31:0] p); endmodule

// Black-box leaf cell bound to spec `configured.ib32.spine.v1`. Ports: inout [31:0] p.
(* blackbox, rt_spec="configured.ib32.spine.v1" *)
module rt_ib32_spine(inout wire [31:0] p); endmodule

// Black-box leaf cell bound to spec `configured.ib32.core.v1`. Ports: inout [31:0] p.
(* blackbox, rt_spec="configured.ib32.core.v1" *)
module rt_ib32_core(inout wire [31:0] p); endmodule

// Black-box leaf cell bound to spec `configured.ib32.panel16.v1`. Ports:
// inout [15:0] front; inout back.
(* blackbox, rt_spec="configured.ib32.panel16.v1" *)
module rt_ib32_panel16(inout wire [15:0] front,back); endmodule

// Black-box leaf cell bound to spec `configured.ib32.panel32.v1`. Ports:
// inout [31:0] front; inout back.
(* blackbox, rt_spec="configured.ib32.panel32.v1" *)
module rt_ib32_panel32(inout wire [31:0] front,back); endmodule

// Composition bound to spec `configured.ib32.compute_rack.v1` instantiating
// rt_ib32_computer, rt_ib32_panel32, rt_ib_fiber. Ports: inout [31:0] back. Parameters:
// RACK_INDEX=0.
(* rt_spec="configured.ib32.compute_rack.v1" *)
module rt_ib32_compute_rack #(parameter RACK_INDEX=0)(inout wire [31:0] back);
    // Preserve the source panel schedule: lexical decimal cable-key order.
    function integer decimal_key;
        input integer n;
        begin decimal_key = n<10 ? (48+n)*65536 : (48+n/10)*65536+(48+n%10)*256; end
    endfunction
    function integer rack_face;
        input integer node_index;
        integer j;
        begin
            rack_face=0;
            for(j=0;j<8;j=j+1)
                if(decimal_key((node_index/8)*8+j)<decimal_key(node_index)) rack_face=rack_face+1;
        end
    endfunction
    function integer leaf_face;
        input integer node_index;
        input integer leaves;
        integer j;
        begin
            leaf_face=0;
            for(j=0;j<64;j=j+1)
                if(j%leaves==node_index%leaves && decimal_key(j)<decimal_key(node_index)) leaf_face=leaf_face+1;
        end
    endfunction

    wire [31:0] devices,front;
    rt_ib32_panel32 pp1(.front(front),.back(back));
    genvar n,r;
    generate for(n=0;n<8;n=n+1) begin:nodes
        rt_ib32_computer node(.p(devices[n*4+:4]));
        for(r=0;r<4;r=r+1) begin:rails
            rt_ib_fiber #(.LENGTH_MM(1000)) patch(.a(devices[n*4+r]),.b(front[r*8+rack_face(RACK_INDEX*8+n)]));
        end
    end endgenerate
endmodule

// Composition bound to spec `configured.ib32.leaf_rack.v1` instantiating rt_ib32_leaf,
// rt_ib32_panel16, rt_ib_fiber. Ports: inout [15:0] back; inout up. Parameters:
// LEAF_INDEX=0.
(* rt_spec="configured.ib32.leaf_rack.v1" *)
module rt_ib32_leaf_rack #(parameter LEAF_INDEX=0)(inout wire [15:0] back,up);
    // Preserve the source panel schedule: lexical decimal cable-key order.
    function integer decimal_key;
        input integer n;
        begin decimal_key = n<10 ? (48+n)*65536 : (48+n/10)*65536+(48+n%10)*256; end
    endfunction
    function integer rack_face;
        input integer node_index;
        integer j;
        begin
            rack_face=0;
            for(j=0;j<8;j=j+1)
                if(decimal_key((node_index/8)*8+j)<decimal_key(node_index)) rack_face=rack_face+1;
        end
    endfunction
    function integer leaf_face;
        input integer node_index;
        input integer leaves;
        integer j;
        begin
            leaf_face=0;
            for(j=0;j<64;j=j+1)
                if(j%leaves==node_index%leaves && decimal_key(j)<decimal_key(node_index)) leaf_face=leaf_face+1;
        end
    endfunction

    wire [31:0] device;
    wire [15:0] front;
    rt_ib32_leaf leaf(.p(device));
    rt_ib32_panel16 pp1(.front(front),.back(back));
    assign up=device[16+:16];
    genvar n;
    generate for(n=0;n<16;n=n+1) begin:patches
        rt_ib_fiber #(.LENGTH_MM(1000)) patch(.a(device[n]),.b(front[leaf_face(n*4+LEAF_INDEX,4)]));
    end endgenerate
endmodule

// Composition bound to spec `configured.ib32.spine_rack.v1` instantiating
// rt_ib32_spine. Ports: inout [31:0] p.
(* rt_spec="configured.ib32.spine_rack.v1" *)
module rt_ib32_spine_rack(inout wire [31:0] p); rt_ib32_spine spine(.p(p)); endmodule

// Composition bound to spec `configured.ib32.row.v1` instantiating rt_ib32_spine_rack.
// Ports: inout [COUNT*32-1:0] p. Parameters: COUNT=1.
(* rt_spec="configured.ib32.row.v1" *)
module rt_ib32_spine_row #(parameter COUNT=1)(inout wire [COUNT*32-1:0] p);
 genvar k; generate for(k=0;k<COUNT;k=k+1) begin:racks rt_ib32_spine_rack rack(.p(p[k*32+:32])); end endgenerate
endmodule

// Composition bound to spec `configured.ib32.core_rack.v1` instantiating rt_ib32_core.
// Ports: inout [31:0] p.
(* rt_spec="configured.ib32.core_rack.v1" *)
module rt_ib32_core_rack(inout wire [31:0] p); rt_ib32_core core(.p(p)); endmodule

// Composition bound to spec `configured.ib32.row.v1` instantiating rt_ib32_core_rack.
// Ports: inout [COUNT*32-1:0] p. Parameters: COUNT=1.
(* rt_spec="configured.ib32.row.v1" *)
module rt_ib32_core_row #(parameter COUNT=1)(inout wire [COUNT*32-1:0] p);
 genvar k; generate for(k=0;k<COUNT;k=k+1) begin:racks rt_ib32_core_rack rack(.p(p[k*32+:32])); end endgenerate
endmodule

// Composition bound to spec `configured.ib32.plane.v1` instantiating rt_ib32_leaf_rack.
// Ports: inout [63:0] back; inout up. Parameters: PLANE_ORDINAL=-1.
(* rt_spec="configured.ib32.plane.v1" *)
module rt_ib32_leaf_plane #(parameter PLANE_ORDINAL=-1)(inout wire [63:0] back,up);
 genvar k; generate for(k=0;k<4;k=k+1) begin:racks rt_ib32_leaf_rack #(.LEAF_INDEX(k)) rack(.back(back[k*16+:16]),.up(up[k*16+:16])); end endgenerate
endmodule

// Composition bound to spec `configured.ib32.row.v1` instantiating
// rt_ib32_compute_rack, rt_ib32_leaf_plane, rt_ib_fiber. Ports: inout [255:0] up.
(* rt_spec="configured.ib32.row.v1" *)
module rt_ib32_compute_row(inout wire [255:0] up);

    // Preserve the source panel schedule: lexical decimal cable-key order.
    function integer decimal_key;
        input integer n;
        begin decimal_key = n<10 ? (48+n)*65536 : (48+n/10)*65536+(48+n%10)*256; end
    endfunction
    function integer rack_face;
        input integer node_index;
        integer j;
        begin
            rack_face=0;
            for(j=0;j<8;j=j+1)
                if(decimal_key((node_index/8)*8+j)<decimal_key(node_index)) rack_face=rack_face+1;
        end
    endfunction
    function integer leaf_face;
        input integer node_index;
        input integer leaves;
        integer j;
        begin
            leaf_face=0;
            for(j=0;j<64;j=j+1)
                if(j%leaves==node_index%leaves && decimal_key(j)<decimal_key(node_index)) leaf_face=leaf_face+1;
        end
    endfunction

    wire [255:0] computes,leaves;
    genvar k,r,n;
    generate
        for(k=0;k<8;k=k+1) begin:racks
            rt_ib32_compute_rack #(.RACK_INDEX(k)) rack(.back(computes[k*32+:32]));
        end
        for(r=0;r<4;r=r+1) begin:planes
            rt_ib32_leaf_plane #(.PLANE_ORDINAL(r)) plane(.back(leaves[r*64+:64]),.up(up[r*64+:64]));
            for(n=0;n<64;n=n+1) begin:nodes
                rt_ib_fiber #(.LENGTH_MM(3000)) trunk(
                    .a(computes[(n/8)*32+r*8+rack_face(n)]),
                    .b(leaves[r*64+(n%4)*16+leaf_face(n,4)]));
            end
        end
    endgenerate
endmodule

// Composition bound to spec `configured.ib32.plane.v1` instantiating rt_ib32_core_row,
// rt_ib32_spine_row. Ports: inout [SPINES*32-1:0] spines;
// inout [(CORES>0?CORES:1)*32-1:0] cores. Parameters: PLANE_ORDINAL=-1, SPINES=1,
// CORES=0.
(* rt_spec="configured.ib32.plane.v1" *)
module rt_ib32_upper_plane #(parameter PLANE_ORDINAL=-1,SPINES=1, CORES=0)(inout wire [SPINES*32-1:0] spines, inout wire [(CORES>0?CORES:1)*32-1:0] cores);
 rt_ib32_spine_row #(.COUNT(SPINES)) spine_row(.p(spines));
 generate if(CORES>0) begin:with_core rt_ib32_core_row #(.COUNT(CORES)) core_row(.p(cores)); end endgenerate
endmodule

// Composition bound to spec `configured.ib32.datacenter.v1` instantiating rt_ib32_hall.
// Ports: none. Parameters: ROWS=1, CORE_TIER=0.
(* rt_spec="configured.ib32.datacenter.v1" *)
module rt_ib32_datacenter #(parameter ROWS=1, CORE_TIER=0)(); rt_ib32_hall #(.ROWS(ROWS),.CORE_TIER(CORE_TIER)) HALL(); endmodule

// Composition bound to spec `configured.ib32.hall.v1` instantiating
// rt_ib32_compute_row, rt_ib32_upper_plane, rt_ib_tier_links. Ports: none. Parameters:
// ROWS=1, CORE_TIER=0. Invalid parameters elaborate
// rt_error_invalid_ib_population_or_tier_count.
(* rt_spec="configured.ib32.hall.v1" *)
module rt_ib32_hall #(parameter ROWS=1, CORE_TIER=0)();
    localparam SPINES=ROWS*64/(CORE_TIER?16:32);
    localparam CORES=CORE_TIER?ROWS*64/32:0;
    if(ROWS<1 || ROWS>4 || (ROWS!=1 && ROWS!=2 && ROWS!=4) || (CORE_TIER!=0 && CORE_TIER!=1)
       || (CORE_TIER && ROWS!=4) || (32==32 && (ROWS!=1 || CORE_TIER))) begin:invalid
        rt_error_invalid_ib_population_or_tier_count fail();
    end
    wire [ROWS*4*64-1:0] up;
    wire [4*SPINES*32-1:0] spines;
    wire [4*(CORES>0?CORES:1)*32-1:0] cores;
    genvar r,p;
    generate
        for(r=0;r<ROWS;r=r+1) begin:rows
            rt_ib32_compute_row row(.up(up[r*4*64+:4*64]));
        end
        for(p=0;p<4;p=p+1) begin:planes
            rt_ib32_upper_plane #(.PLANE_ORDINAL(p),.SPINES(SPINES),.CORES(CORES)) plane(
                .spines(spines[p*SPINES*32+:SPINES*32]),
                .cores(cores[p*(CORES>0?CORES:1)*32+:(CORES>0?CORES:1)*32]));
        end
    endgenerate
    rt_ib_tier_links #(.ROWS(ROWS),.RAILS(4),.PORTS(32),.SPINES(SPINES),.CORES(CORES)) links(
        .leaf_up(up),.spines(spines),.cores(cores));
endmodule

// Black-box leaf cell bound to spec `configured.ib64.computer.v1`. Ports:
// inout [1:0] p.
(* blackbox, rt_spec="configured.ib64.computer.v1" *)
module rt_ib64_computer(inout wire [1:0] p); endmodule

// Black-box leaf cell bound to spec `configured.ib64.leaf.v1`. Ports: inout [63:0] p.
(* blackbox, rt_spec="configured.ib64.leaf.v1" *)
module rt_ib64_leaf(inout wire [63:0] p); endmodule

// Black-box leaf cell bound to spec `configured.ib64.spine.v1`. Ports: inout [63:0] p.
(* blackbox, rt_spec="configured.ib64.spine.v1" *)
module rt_ib64_spine(inout wire [63:0] p); endmodule

// Black-box leaf cell bound to spec `configured.ib64.core.v1`. Ports: inout [63:0] p.
(* blackbox, rt_spec="configured.ib64.core.v1" *)
module rt_ib64_core(inout wire [63:0] p); endmodule

// Black-box leaf cell bound to spec `configured.ib64.panel16.v1`. Ports:
// inout [15:0] front; inout back.
(* blackbox, rt_spec="configured.ib64.panel16.v1" *)
module rt_ib64_panel16(inout wire [15:0] front,back); endmodule

// Black-box leaf cell bound to spec `configured.ib64.panel32.v1`. Ports:
// inout [31:0] front; inout back.
(* blackbox, rt_spec="configured.ib64.panel32.v1" *)
module rt_ib64_panel32(inout wire [31:0] front,back); endmodule

// Composition bound to spec `configured.ib64.compute_rack.v1` instantiating
// rt_ib64_computer, rt_ib64_panel16, rt_ib_fiber. Ports: inout [15:0] back. Parameters:
// RACK_INDEX=0.
(* rt_spec="configured.ib64.compute_rack.v1" *)
module rt_ib64_compute_rack #(parameter RACK_INDEX=0)(inout wire [15:0] back);
    // Preserve the source panel schedule: lexical decimal cable-key order.
    function integer decimal_key;
        input integer n;
        begin decimal_key = n<10 ? (48+n)*65536 : (48+n/10)*65536+(48+n%10)*256; end
    endfunction
    function integer rack_face;
        input integer node_index;
        integer j;
        begin
            rack_face=0;
            for(j=0;j<8;j=j+1)
                if(decimal_key((node_index/8)*8+j)<decimal_key(node_index)) rack_face=rack_face+1;
        end
    endfunction
    function integer leaf_face;
        input integer node_index;
        input integer leaves;
        integer j;
        begin
            leaf_face=0;
            for(j=0;j<64;j=j+1)
                if(j%leaves==node_index%leaves && decimal_key(j)<decimal_key(node_index)) leaf_face=leaf_face+1;
        end
    endfunction

    wire [15:0] devices,front;
    rt_ib64_panel16 pp1(.front(front),.back(back));
    genvar n,r;
    generate for(n=0;n<8;n=n+1) begin:nodes
        rt_ib64_computer node(.p(devices[n*2+:2]));
        for(r=0;r<2;r=r+1) begin:rails
            rt_ib_fiber #(.LENGTH_MM(1000)) patch(.a(devices[n*2+r]),.b(front[r*8+rack_face(RACK_INDEX*8+n)]));
        end
    end endgenerate
endmodule

// Composition bound to spec `configured.ib64.leaf_rack.v1` instantiating rt_ib64_leaf,
// rt_ib64_panel32, rt_ib_fiber. Ports: inout [31:0] back; inout up. Parameters:
// LEAF_INDEX=0.
(* rt_spec="configured.ib64.leaf_rack.v1" *)
module rt_ib64_leaf_rack #(parameter LEAF_INDEX=0)(inout wire [31:0] back,up);
    // Preserve the source panel schedule: lexical decimal cable-key order.
    function integer decimal_key;
        input integer n;
        begin decimal_key = n<10 ? (48+n)*65536 : (48+n/10)*65536+(48+n%10)*256; end
    endfunction
    function integer rack_face;
        input integer node_index;
        integer j;
        begin
            rack_face=0;
            for(j=0;j<8;j=j+1)
                if(decimal_key((node_index/8)*8+j)<decimal_key(node_index)) rack_face=rack_face+1;
        end
    endfunction
    function integer leaf_face;
        input integer node_index;
        input integer leaves;
        integer j;
        begin
            leaf_face=0;
            for(j=0;j<64;j=j+1)
                if(j%leaves==node_index%leaves && decimal_key(j)<decimal_key(node_index)) leaf_face=leaf_face+1;
        end
    endfunction

    wire [63:0] device;
    wire [31:0] front;
    rt_ib64_leaf leaf(.p(device));
    rt_ib64_panel32 pp1(.front(front),.back(back));
    assign up=device[32+:32];
    genvar n;
    generate for(n=0;n<32;n=n+1) begin:patches
        rt_ib_fiber #(.LENGTH_MM(1000)) patch(.a(device[n]),.b(front[leaf_face(n*2+LEAF_INDEX,2)]));
    end endgenerate
endmodule

// Composition bound to spec `configured.ib64.spine_rack.v1` instantiating
// rt_ib64_spine. Ports: inout [63:0] p.
(* rt_spec="configured.ib64.spine_rack.v1" *)
module rt_ib64_spine_rack(inout wire [63:0] p); rt_ib64_spine spine(.p(p)); endmodule

// Composition bound to spec `configured.ib64.row.v1` instantiating rt_ib64_spine_rack.
// Ports: inout [COUNT*64-1:0] p. Parameters: COUNT=1.
(* rt_spec="configured.ib64.row.v1" *)
module rt_ib64_spine_row #(parameter COUNT=1)(inout wire [COUNT*64-1:0] p);
 genvar k; generate for(k=0;k<COUNT;k=k+1) begin:racks rt_ib64_spine_rack rack(.p(p[k*64+:64])); end endgenerate
endmodule

// Composition bound to spec `configured.ib64.core_rack.v1` instantiating rt_ib64_core.
// Ports: inout [63:0] p.
(* rt_spec="configured.ib64.core_rack.v1" *)
module rt_ib64_core_rack(inout wire [63:0] p); rt_ib64_core core(.p(p)); endmodule

// Composition bound to spec `configured.ib64.row.v1` instantiating rt_ib64_core_rack.
// Ports: inout [COUNT*64-1:0] p. Parameters: COUNT=1.
(* rt_spec="configured.ib64.row.v1" *)
module rt_ib64_core_row #(parameter COUNT=1)(inout wire [COUNT*64-1:0] p);
 genvar k; generate for(k=0;k<COUNT;k=k+1) begin:racks rt_ib64_core_rack rack(.p(p[k*64+:64])); end endgenerate
endmodule

// Composition bound to spec `configured.ib64.plane.v1` instantiating rt_ib64_leaf_rack.
// Ports: inout [63:0] back; inout up. Parameters: PLANE_ORDINAL=-1.
(* rt_spec="configured.ib64.plane.v1" *)
module rt_ib64_leaf_plane #(parameter PLANE_ORDINAL=-1)(inout wire [63:0] back,up);
 genvar k; generate for(k=0;k<2;k=k+1) begin:racks rt_ib64_leaf_rack #(.LEAF_INDEX(k)) rack(.back(back[k*32+:32]),.up(up[k*32+:32])); end endgenerate
endmodule

// Composition bound to spec `configured.ib64.row.v1` instantiating
// rt_ib64_compute_rack, rt_ib64_leaf_plane, rt_ib_fiber. Ports: inout [127:0] up.
(* rt_spec="configured.ib64.row.v1" *)
module rt_ib64_compute_row(inout wire [127:0] up);

    // Preserve the source panel schedule: lexical decimal cable-key order.
    function integer decimal_key;
        input integer n;
        begin decimal_key = n<10 ? (48+n)*65536 : (48+n/10)*65536+(48+n%10)*256; end
    endfunction
    function integer rack_face;
        input integer node_index;
        integer j;
        begin
            rack_face=0;
            for(j=0;j<8;j=j+1)
                if(decimal_key((node_index/8)*8+j)<decimal_key(node_index)) rack_face=rack_face+1;
        end
    endfunction
    function integer leaf_face;
        input integer node_index;
        input integer leaves;
        integer j;
        begin
            leaf_face=0;
            for(j=0;j<64;j=j+1)
                if(j%leaves==node_index%leaves && decimal_key(j)<decimal_key(node_index)) leaf_face=leaf_face+1;
        end
    endfunction

    wire [127:0] computes,leaves;
    genvar k,r,n;
    generate
        for(k=0;k<8;k=k+1) begin:racks
            rt_ib64_compute_rack #(.RACK_INDEX(k)) rack(.back(computes[k*16+:16]));
        end
        for(r=0;r<2;r=r+1) begin:planes
            rt_ib64_leaf_plane #(.PLANE_ORDINAL(r)) plane(.back(leaves[r*64+:64]),.up(up[r*64+:64]));
            for(n=0;n<64;n=n+1) begin:nodes
                rt_ib_fiber #(.LENGTH_MM(3000)) trunk(
                    .a(computes[(n/8)*16+r*8+rack_face(n)]),
                    .b(leaves[r*64+(n%2)*32+leaf_face(n,2)]));
            end
        end
    endgenerate
endmodule

// Composition bound to spec `configured.ib64.plane.v1` instantiating rt_ib64_core_row,
// rt_ib64_spine_row. Ports: inout [SPINES*64-1:0] spines;
// inout [(CORES>0?CORES:1)*64-1:0] cores. Parameters: PLANE_ORDINAL=-1, SPINES=1,
// CORES=0.
(* rt_spec="configured.ib64.plane.v1" *)
module rt_ib64_upper_plane #(parameter PLANE_ORDINAL=-1,SPINES=1, CORES=0)(inout wire [SPINES*64-1:0] spines, inout wire [(CORES>0?CORES:1)*64-1:0] cores);
 rt_ib64_spine_row #(.COUNT(SPINES)) spine_row(.p(spines));
 generate if(CORES>0) begin:with_core rt_ib64_core_row #(.COUNT(CORES)) core_row(.p(cores)); end endgenerate
endmodule

// Composition bound to spec `configured.ib64.datacenter.v1` instantiating rt_ib64_hall.
// Ports: none. Parameters: ROWS=1, CORE_TIER=0.
(* rt_spec="configured.ib64.datacenter.v1" *)
module rt_ib64_datacenter #(parameter ROWS=1, CORE_TIER=0)(); rt_ib64_hall #(.ROWS(ROWS),.CORE_TIER(CORE_TIER)) HALL(); endmodule

// Composition bound to spec `configured.ib64.hall.v1` instantiating
// rt_ib64_compute_row, rt_ib64_upper_plane, rt_ib_tier_links. Ports: none. Parameters:
// ROWS=1, CORE_TIER=0. Invalid parameters elaborate
// rt_error_invalid_ib_population_or_tier_count.
(* rt_spec="configured.ib64.hall.v1" *)
module rt_ib64_hall #(parameter ROWS=1, CORE_TIER=0)();
    localparam SPINES=ROWS*64/(CORE_TIER?32:64);
    localparam CORES=CORE_TIER?ROWS*64/64:0;
    if(ROWS<1 || ROWS>4 || (ROWS!=1 && ROWS!=2 && ROWS!=4) || (CORE_TIER!=0 && CORE_TIER!=1)
       || (CORE_TIER && ROWS!=4) || (64==32 && (ROWS!=1 || CORE_TIER))) begin:invalid
        rt_error_invalid_ib_population_or_tier_count fail();
    end
    wire [ROWS*2*64-1:0] up;
    wire [2*SPINES*64-1:0] spines;
    wire [2*(CORES>0?CORES:1)*64-1:0] cores;
    genvar r,p;
    generate
        for(r=0;r<ROWS;r=r+1) begin:rows
            rt_ib64_compute_row row(.up(up[r*2*64+:2*64]));
        end
        for(p=0;p<2;p=p+1) begin:planes
            rt_ib64_upper_plane #(.PLANE_ORDINAL(p),.SPINES(SPINES),.CORES(CORES)) plane(
                .spines(spines[p*SPINES*64+:SPINES*64]),
                .cores(cores[p*(CORES>0?CORES:1)*64+:(CORES>0?CORES:1)*64]));
        end
    endgenerate
    rt_ib_tier_links #(.ROWS(ROWS),.RAILS(2),.PORTS(64),.SPINES(SPINES),.CORES(CORES)) links(
        .leaf_up(up),.spines(spines),.cores(cores));
endmodule

// Black-box leaf cell bound to spec `configured.ib.fiber.v1`. Ports: inout a; inout b.
// Parameters: LENGTH_MM=0.
(* blackbox, rt_spec="configured.ib.fiber.v1" *) module rt_ib_fiber #(parameter LENGTH_MM=0)(inout wire a,b); endmodule
