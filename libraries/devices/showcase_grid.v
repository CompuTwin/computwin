// Configured showcase-grid originals: integrated CPU/router torus blades in racks.
// Every blade tray holds one single-NIC computer whose NIC mates router port p0
// over a 1 m duplex-LC fiber; router p1 stays spare and p2..p7 are the torus
// attachments d0+, d0-, d1+, d1-, d2+, d2- exported by the rack in blade order.
// Node index = global blade order (row-major racks, then blade), matching the
// lattice convention of rt_torus_lattice_ports. Only authored facts are bound:
// SFP optical capacity, 1U blade devices, rack height and fiber length.

// ---------------------------------------------------------------------------
// Cray T3E: examples/showcase/cray-t3e/cray_t3e.intent.yaml
(* blackbox, rt_spec="configured.cray_t3e.computer.v1" *)
module rt_t3e_computer(inout wire p); endmodule
// Black-box leaf cell bound to spec `configured.cray_t3e.router.v1`. Ports:
// inout [7:0] p.
(* blackbox, rt_spec="configured.cray_t3e.router.v1" *)
module rt_t3e_router(inout wire [7:0] p); endmodule
// Black-box leaf cell bound to spec `configured.cray_t3e.fiber.v1`. Ports: inout a;
// inout b. Parameters: LENGTH_MM=0.
(* blackbox, rt_spec="configured.cray_t3e.fiber.v1" *)
module rt_t3e_fiber #(parameter LENGTH_MM=0)(inout wire a, b); endmodule

// Composition bound to spec `configured.cray_t3e.blade.v1` instantiating
// rt_t3e_computer, rt_t3e_fiber, rt_t3e_router. Ports: inout [5:0] torus.
(* rt_spec="configured.cray_t3e.blade.v1" *)
module rt_t3e_blade(inout wire [5:0] torus);
    wire [7:0] p;
    wire nic;
    rt_t3e_computer cpu(.p(nic));
    rt_t3e_router router(.p(p));
    rt_t3e_fiber #(.LENGTH_MM(1000)) endpoint_cable(.a(nic), .b(p[0]));
    assign torus = p[7:2];
endmodule

// Composition bound to spec `configured.cray_t3e.rack.v1` instantiating rt_t3e_blade.
// Ports: inout [32*6-1:0] torus.
(* rt_spec="configured.cray_t3e.rack.v1" *)
module rt_t3e_rack(inout wire [32*6-1:0] torus);
    genvar b;
    for (b=0; b<32; b=b+1) begin : blades
        rt_t3e_blade blade(.torus(torus[b*6+:6]));
    end
endmodule

// Composition bound to spec `configured.cray_t3e.row.v1` instantiating rt_t3e_rack.
// Ports: inout [RACKS*32*6-1:0] torus. Parameters: RACKS=0.
(* rt_spec="configured.cray_t3e.row.v1" *)
module rt_t3e_row #(parameter RACKS=0)(inout wire [RACKS*32*6-1:0] torus);
    genvar k;
    for (k=0; k<RACKS; k=k+1) begin : racks
        rt_t3e_rack rack(.torus(torus[k*32*6+:32*6]));
    end
endmodule

// Composition bound to spec `configured.cray_t3e.hall.v1` instantiating rt_t3e_fiber,
// rt_t3e_row, rt_torus_lattice_ports. Ports: none. Parameters: D0=8, D1=8, D2=32,
// RACKS_PER_ROW=8. Invalid parameters elaborate
// rt_error_t3e_population_must_fill_32_blade_racks.
(* rt_spec="configured.cray_t3e.hall.v1" *)
module rt_t3e_hall #(parameter D0=8, D1=8, D2=32, RACKS_PER_ROW=8);
    localparam NODES=D0*D1*D2;
    localparam RACKS=NODES/32;
    localparam ROWS=(RACKS+RACKS_PER_ROW-1)/RACKS_PER_ROW;
    localparam LINKS=3*NODES;
    wire [NODES*6-1:0] torus;
    wire [LINKS-1:0] a, b;
    genvar r, l;
    if (NODES%32!=0 || RACKS_PER_ROW<1) begin : invalid
        rt_error_t3e_population_must_fill_32_blade_racks fail();
    end
    for (r=0; r<ROWS; r=r+1) begin : rows
        localparam COUNT=(RACKS-r*RACKS_PER_ROW<RACKS_PER_ROW) ? RACKS-r*RACKS_PER_ROW : RACKS_PER_ROW;
        rt_t3e_row #(.RACKS(COUNT)) row(.torus(torus[r*RACKS_PER_ROW*32*6+:COUNT*32*6]));
    end
    rt_torus_lattice_ports #(.DIMS(3), .D0(D0), .D1(D1), .D2(D2), .WRAP(7))
        lattice(.ports(torus), .a(a), .b(b));
    for (l=0; l<LINKS; l=l+1) begin : links
        rt_t3e_fiber #(.LENGTH_MM(2000)) cable(.a(a[l]), .b(b[l]));
    end
endmodule

// Composition bound to spec `configured.cray_t3e.datacenter.v1` instantiating
// rt_t3e_hall. Ports: none. Parameters: D0=8, D1=8, D2=32, RACKS_PER_ROW=8.
(* rt_spec="configured.cray_t3e.datacenter.v1" *)
module rt_t3e_datacenter #(parameter D0=8, D1=8, D2=32, RACKS_PER_ROW=8);
    rt_t3e_hall #(.D0(D0), .D1(D1), .D2(D2), .RACKS_PER_ROW(RACKS_PER_ROW)) HALL();
endmodule

// ---------------------------------------------------------------------------
// IBM Blue Gene/L: examples/showcase/blue-gene-l/blue_gene_l.intent.yaml
(* blackbox, rt_spec="configured.blue_gene_l.computer.v1" *)
module rt_bgl_computer(inout wire p); endmodule
// Black-box leaf cell bound to spec `configured.blue_gene_l.router.v1`. Ports:
// inout [7:0] p.
(* blackbox, rt_spec="configured.blue_gene_l.router.v1" *)
module rt_bgl_router(inout wire [7:0] p); endmodule
// Black-box leaf cell bound to spec `configured.blue_gene_l.fiber.v1`. Ports: inout a;
// inout b. Parameters: LENGTH_MM=0.
(* blackbox, rt_spec="configured.blue_gene_l.fiber.v1" *)
module rt_bgl_fiber #(parameter LENGTH_MM=0)(inout wire a, b); endmodule

// Composition bound to spec `configured.blue_gene_l.blade.v1` instantiating
// rt_bgl_computer, rt_bgl_fiber, rt_bgl_router. Ports: inout [5:0] torus.
(* rt_spec="configured.blue_gene_l.blade.v1" *)
module rt_bgl_blade(inout wire [5:0] torus);
    wire [7:0] p;
    wire nic;
    rt_bgl_computer cpu(.p(nic));
    rt_bgl_router router(.p(p));
    rt_bgl_fiber #(.LENGTH_MM(1000)) endpoint_cable(.a(nic), .b(p[0]));
    assign torus = p[7:2];
endmodule

// Composition bound to spec `configured.blue_gene_l.rack.v1` instantiating
// rt_bgl_blade. Ports: inout [32*6-1:0] torus.
(* rt_spec="configured.blue_gene_l.rack.v1" *)
module rt_bgl_rack(inout wire [32*6-1:0] torus);
    genvar b;
    for (b=0; b<32; b=b+1) begin : blades
        rt_bgl_blade blade(.torus(torus[b*6+:6]));
    end
endmodule

// Composition bound to spec `configured.blue_gene_l.row.v1` instantiating rt_bgl_rack.
// Ports: inout [RACKS*32*6-1:0] torus. Parameters: RACKS=0.
(* rt_spec="configured.blue_gene_l.row.v1" *)
module rt_bgl_row #(parameter RACKS=0)(inout wire [RACKS*32*6-1:0] torus);
    genvar k;
    for (k=0; k<RACKS; k=k+1) begin : racks
        rt_bgl_rack rack(.torus(torus[k*32*6+:32*6]));
    end
endmodule

// Composition bound to spec `configured.blue_gene_l.hall.v1` instantiating
// rt_bgl_fiber, rt_bgl_row, rt_torus_lattice_ports. Ports: none. Parameters: D0=32,
// D1=32, D2=64, RACKS_PER_ROW=32. Invalid parameters elaborate
// rt_error_bgl_population_must_fill_32_blade_racks.
(* rt_spec="configured.blue_gene_l.hall.v1" *)
module rt_bgl_hall #(parameter D0=32, D1=32, D2=64, RACKS_PER_ROW=32);
    localparam NODES=D0*D1*D2;
    localparam RACKS=NODES/32;
    localparam ROWS=(RACKS+RACKS_PER_ROW-1)/RACKS_PER_ROW;
    localparam LINKS=3*NODES;
    wire [NODES*6-1:0] torus;
    wire [LINKS-1:0] a, b;
    genvar r, l;
    if (NODES%32!=0 || RACKS_PER_ROW<1) begin : invalid
        rt_error_bgl_population_must_fill_32_blade_racks fail();
    end
    for (r=0; r<ROWS; r=r+1) begin : rows
        localparam COUNT=(RACKS-r*RACKS_PER_ROW<RACKS_PER_ROW) ? RACKS-r*RACKS_PER_ROW : RACKS_PER_ROW;
        rt_bgl_row #(.RACKS(COUNT)) row(.torus(torus[r*RACKS_PER_ROW*32*6+:COUNT*32*6]));
    end
    rt_torus_lattice_ports #(.DIMS(3), .D0(D0), .D1(D1), .D2(D2), .WRAP(7))
        lattice(.ports(torus), .a(a), .b(b));
    for (l=0; l<LINKS; l=l+1) begin : links
        rt_bgl_fiber #(.LENGTH_MM(2000)) cable(.a(a[l]), .b(b[l]));
    end
endmodule

// Composition bound to spec `configured.blue_gene_l.datacenter.v1` instantiating
// rt_bgl_hall. Ports: none. Parameters: D0=32, D1=32, D2=64, RACKS_PER_ROW=32.
(* rt_spec="configured.blue_gene_l.datacenter.v1" *)
module rt_bgl_datacenter #(parameter D0=32, D1=32, D2=64, RACKS_PER_ROW=32);
    rt_bgl_hall #(.D0(D0), .D1(D1), .D2(D2), .RACKS_PER_ROW(RACKS_PER_ROW)) HALL();
endmodule

// ---------------------------------------------------------------------------
// Cray XT5 Jaguar: examples/showcase/jaguar/jaguar.intent.yaml
// Torus dimensions fix the router population; the endpoint count fills the
// prefix of router slots, so the tail blades are explicit router-only trays.
(* blackbox, rt_spec="configured.jaguar.computer.v1" *)
module rt_jaguar_computer(inout wire p); endmodule
// Black-box leaf cell bound to spec `configured.jaguar.router.v1`. Ports:
// inout [7:0] p.
(* blackbox, rt_spec="configured.jaguar.router.v1" *)
module rt_jaguar_router(inout wire [7:0] p); endmodule
// Black-box leaf cell bound to spec `configured.jaguar.fiber.v1`. Ports: inout a;
// inout b. Parameters: LENGTH_MM=0.
(* blackbox, rt_spec="configured.jaguar.fiber.v1" *)
module rt_jaguar_fiber #(parameter LENGTH_MM=0)(inout wire a, b); endmodule

// Composition bound to spec `configured.jaguar.blade.v1` instantiating
// rt_jaguar_computer, rt_jaguar_fiber, rt_jaguar_router. Ports: inout [5:0] torus.
(* rt_spec="configured.jaguar.blade.v1" *)
module rt_jaguar_blade(inout wire [5:0] torus);
    wire [7:0] p;
    wire nic;
    rt_jaguar_computer cpu(.p(nic));
    rt_jaguar_router router(.p(p));
    rt_jaguar_fiber #(.LENGTH_MM(1000)) endpoint_cable(.a(nic), .b(p[0]));
    assign torus = p[7:2];
endmodule

// Composition bound to spec `configured.jaguar.router_blade.v1` instantiating
// rt_jaguar_router. Ports: inout [5:0] torus.
(* rt_spec="configured.jaguar.router_blade.v1" *)
module rt_jaguar_router_blade(inout wire [5:0] torus);
    wire [7:0] p;
    rt_jaguar_router router(.p(p));
    assign torus = p[7:2];
endmodule

// Composition bound to spec `configured.jaguar.rack.v1` instantiating rt_jaguar_blade,
// rt_jaguar_router_blade. Ports: inout [48*6-1:0] torus. Parameters: ENDPOINTS=48.
// Invalid parameters elaborate rt_error_jaguar_rack_endpoints_exceed_blades.
(* rt_spec="configured.jaguar.rack.v1" *)
module rt_jaguar_rack #(parameter ENDPOINTS=48)(inout wire [48*6-1:0] torus);
    genvar b;
    if (ENDPOINTS<0 || ENDPOINTS>48) begin : invalid
        rt_error_jaguar_rack_endpoints_exceed_blades fail();
    end
    for (b=0; b<48; b=b+1) begin : blades
        // One label for both alternatives keeps every router path uniform.
        if (b<ENDPOINTS) begin : slot
            rt_jaguar_blade blade(.torus(torus[b*6+:6]));
        end else begin : slot
            rt_jaguar_router_blade blade(.torus(torus[b*6+:6]));
        end
    end
endmodule

// Composition bound to spec `configured.jaguar.row.v1` instantiating rt_jaguar_rack.
// Ports: inout [RACKS*48*6-1:0] torus. Parameters: RACKS=0, ENDPOINTS=0.
(* rt_spec="configured.jaguar.row.v1" *)
module rt_jaguar_row #(parameter RACKS=0, ENDPOINTS=0)(inout wire [RACKS*48*6-1:0] torus);
    genvar k;
    for (k=0; k<RACKS; k=k+1) begin : racks
        localparam LEFT=ENDPOINTS-k*48;
        rt_jaguar_rack #(.ENDPOINTS(LEFT>48 ? 48 : (LEFT<0 ? 0 : LEFT))) rack(.torus(torus[k*48*6+:48*6]));
    end
endmodule

// Composition bound to spec `configured.jaguar.hall.v1` instantiating rt_jaguar_fiber,
// rt_jaguar_row, rt_torus_lattice_ports. Ports: none. Parameters: D0=26, D1=24, D2=30,
// ENDPOINTS=18688, RACKS_PER_ROW=20. Invalid parameters elaborate
// rt_error_jaguar_population_must_fill_48_blade_racks.
(* rt_spec="configured.jaguar.hall.v1" *)
module rt_jaguar_hall #(parameter D0=26, D1=24, D2=30, ENDPOINTS=18688, RACKS_PER_ROW=20);
    localparam NODES=D0*D1*D2;
    localparam RACKS=NODES/48;
    localparam ROWS=(RACKS+RACKS_PER_ROW-1)/RACKS_PER_ROW;
    localparam LINKS=3*NODES;
    wire [NODES*6-1:0] torus;
    wire [LINKS-1:0] a, b;
    genvar r, l;
    if (NODES%48!=0 || RACKS_PER_ROW<1 || ENDPOINTS<1 || ENDPOINTS>NODES) begin : invalid
        rt_error_jaguar_population_must_fill_48_blade_racks fail();
    end
    for (r=0; r<ROWS; r=r+1) begin : rows
        localparam COUNT=(RACKS-r*RACKS_PER_ROW<RACKS_PER_ROW) ? RACKS-r*RACKS_PER_ROW : RACKS_PER_ROW;
        rt_jaguar_row #(.RACKS(COUNT), .ENDPOINTS(ENDPOINTS-r*RACKS_PER_ROW*48))
            row(.torus(torus[r*RACKS_PER_ROW*48*6+:COUNT*48*6]));
    end
    rt_torus_lattice_ports #(.DIMS(3), .D0(D0), .D1(D1), .D2(D2), .WRAP(7))
        lattice(.ports(torus), .a(a), .b(b));
    for (l=0; l<LINKS; l=l+1) begin : links
        rt_jaguar_fiber #(.LENGTH_MM(2000)) cable(.a(a[l]), .b(b[l]));
    end
endmodule

// Composition bound to spec `configured.jaguar.datacenter.v1` instantiating
// rt_jaguar_hall. Ports: none. Parameters: D0=26, D1=24, D2=30, ENDPOINTS=18688,
// RACKS_PER_ROW=20.
(* rt_spec="configured.jaguar.datacenter.v1" *)
module rt_jaguar_datacenter #(parameter D0=26, D1=24, D2=30, ENDPOINTS=18688, RACKS_PER_ROW=20);
    rt_jaguar_hall #(.D0(D0), .D1(D1), .D2(D2), .ENDPOINTS(ENDPOINTS), .RACKS_PER_ROW(RACKS_PER_ROW)) HALL();
endmodule

// ---------------------------------------------------------------------------
// Fugaku: examples/showcase/fugaku/fugaku.intent.yaml
// Authored catalog shelf hpc:fugaku_shelf: one 5U tray holds 48 computers and
// 48 compute-tier routers; computer i's NIC mates router i's p0. Racks hold
// eight shelves (384 nodes); the final rack holds the remaining four.
(* blackbox, rt_spec="configured.fugaku.computer.v1" *)
module rt_fugaku_computer(inout wire p); endmodule
// Black-box leaf cell bound to spec `configured.fugaku.router.v1`. Ports:
// inout [7:0] p.
(* blackbox, rt_spec="configured.fugaku.router.v1" *)
module rt_fugaku_router(inout wire [7:0] p); endmodule
// Black-box leaf cell bound to spec `configured.fugaku.fiber.v1`. Ports: inout a;
// inout b. Parameters: LENGTH_MM=0.
(* blackbox, rt_spec="configured.fugaku.fiber.v1" *)
module rt_fugaku_fiber #(parameter LENGTH_MM=0)(inout wire a, b); endmodule

// Composition bound to spec `configured.fugaku.shelf.v1` instantiating
// rt_fugaku_computer, rt_fugaku_fiber, rt_fugaku_router. Ports: inout [48*6-1:0] torus.
(* rt_spec="configured.fugaku.shelf.v1" *)
module rt_fugaku_shelf(inout wire [48*6-1:0] torus);
    genvar n;
    for (n=0; n<48; n=n+1) begin : nodes
        wire [7:0] p;
        wire nic;
        rt_fugaku_computer a64fx(.p(nic));
        rt_fugaku_router tofu(.p(p));
        rt_fugaku_fiber #(.LENGTH_MM(1000)) endpoint_cable(.a(nic), .b(p[0]));
        assign torus[n*6+:6] = p[7:2];
    end
endmodule

// Shared shelf bank behind both rack specifications; not a hierarchy node.
module rt_fugaku_shelf_bank #(parameter SHELVES=0)(inout wire [SHELVES*48*6-1:0] torus);
    genvar s;
    for (s=0; s<SHELVES; s=s+1) begin : blades
        rt_fugaku_shelf blade(.torus(torus[s*48*6+:48*6]));
    end
endmodule

// Composition bound to spec `configured.fugaku.rack.v1` instantiating
// rt_fugaku_shelf_bank. Ports: inout [8*48*6-1:0] torus.
(* rt_spec="configured.fugaku.rack.v1" *)
module rt_fugaku_rack(inout wire [8*48*6-1:0] torus);
    rt_fugaku_shelf_bank #(.SHELVES(8)) bank(.torus(torus));
endmodule

// Composition bound to spec `configured.fugaku.half_rack.v1` instantiating
// rt_fugaku_shelf_bank. Ports: inout [4*48*6-1:0] torus.
(* rt_spec="configured.fugaku.half_rack.v1" *)
module rt_fugaku_half_rack(inout wire [4*48*6-1:0] torus);
    rt_fugaku_shelf_bank #(.SHELVES(4)) bank(.torus(torus));
endmodule

// Composition bound to spec `configured.fugaku.row.v1` instantiating
// rt_fugaku_half_rack, rt_fugaku_rack. Ports: inout [NODES*6-1:0] torus. Parameters:
// RACKS=0, NODES=0.
(* rt_spec="configured.fugaku.row.v1" *)
module rt_fugaku_row #(parameter RACKS=0, NODES=0)(inout wire [NODES*6-1:0] torus);
    genvar k;
    for (k=0; k<RACKS; k=k+1) begin : racks
        // Same label for both alternatives keeps every rack path uniform.
        if (NODES-k*384>=384) begin : slot
            rt_fugaku_rack rack(.torus(torus[k*384*6+:384*6]));
        end else begin : slot
            rt_fugaku_half_rack rack(.torus(torus[k*384*6+:192*6]));
        end
    end
endmodule

// Composition bound to spec `configured.fugaku.hall.v1` instantiating rt_fugaku_fiber,
// rt_fugaku_row, rt_torus_lattice_ports. Ports: none. Parameters: D0=24, D1=23, D2=24,
// RACKS_PER_ROW=7. Invalid parameters elaborate
// rt_error_fugaku_population_must_fill_whole_racks_or_one_half_rack.
(* rt_spec="configured.fugaku.hall.v1" *)
module rt_fugaku_hall #(parameter D0=24, D1=23, D2=24, RACKS_PER_ROW=7);
    localparam NODES=D0*D1*D2;
    localparam RACKS=(NODES+383)/384;
    localparam ROWS=(RACKS+RACKS_PER_ROW-1)/RACKS_PER_ROW;
    localparam LINKS=3*NODES;
    wire [NODES*6-1:0] torus;
    wire [LINKS-1:0] a, b;
    genvar r, l;
    // Whole shelves only; a final rack may hold exactly four of its eight.
    if (NODES%48!=0 || (NODES%384!=0 && NODES%384!=192) || RACKS_PER_ROW<1) begin : invalid
        rt_error_fugaku_population_must_fill_whole_racks_or_one_half_rack fail();
    end
    for (r=0; r<ROWS; r=r+1) begin : rows
        localparam FIRST=r*RACKS_PER_ROW*384;
        localparam COUNT=(RACKS-r*RACKS_PER_ROW<RACKS_PER_ROW) ? RACKS-r*RACKS_PER_ROW : RACKS_PER_ROW;
        localparam SPAN=(NODES-FIRST<COUNT*384) ? NODES-FIRST : COUNT*384;
        rt_fugaku_row #(.RACKS(COUNT), .NODES(SPAN)) row(.torus(torus[FIRST*6+:SPAN*6]));
    end
    rt_torus_lattice_ports #(.DIMS(3), .D0(D0), .D1(D1), .D2(D2), .WRAP(7))
        lattice(.ports(torus), .a(a), .b(b));
    for (l=0; l<LINKS; l=l+1) begin : links
        rt_fugaku_fiber #(.LENGTH_MM(2000)) cable(.a(a[l]), .b(b[l]));
    end
endmodule

// Composition bound to spec `configured.fugaku.datacenter.v1` instantiating
// rt_fugaku_hall. Ports: none. Parameters: D0=24, D1=23, D2=24, RACKS_PER_ROW=7.
(* rt_spec="configured.fugaku.datacenter.v1" *)
module rt_fugaku_datacenter #(parameter D0=24, D1=23, D2=24, RACKS_PER_ROW=7);
    rt_fugaku_hall #(.D0(D0), .D1(D1), .D2(D2), .RACKS_PER_ROW(RACKS_PER_ROW)) HALL();
endmodule
