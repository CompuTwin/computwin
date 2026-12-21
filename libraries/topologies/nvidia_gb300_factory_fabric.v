// Dual-plane GB300 AI-factory composition over the authored scalable-unit count.
// Every count and length is an explicit design parameter from the original; the
// plane/leaf/port formulas below are the authored wiring, not engine inference.
(* rt_spec="nvidia_gb300_factory.scope.datacenter.v1" *)
module rt_gb300_factory_datacenter #(parameter ROWS=1, RACKS_PER_ROW=2, LEAVES_PER_RACK=4, SPINES=2, TRUNK_MM=15000);
    rt_gb300_factory_hall #(.ROWS(ROWS),.RACKS_PER_ROW(RACKS_PER_ROW),.LEAVES_PER_RACK(LEAVES_PER_RACK),
        .SPINES(SPINES),.TRUNK_MM(TRUNK_MM)) HALL();
endmodule

// Composition bound to spec `nvidia_gb300_factory.scope.row.v1` instantiating
// rt_gb300_factory_compute_rack. Ports: inout [RACKS*144-1:0] faces. Parameters:
// RACKS=2.
(* rt_spec="nvidia_gb300_factory.scope.row.v1" *)
module rt_gb300_factory_compute_row #(parameter RACKS=2)(inout wire [RACKS*144-1:0] faces);
    genvar k;
    for(k=0;k<RACKS;k=k+1) begin:racks rt_gb300_factory_compute_rack unit(.fabric(faces[k*144+:144])); end
endmodule

// Composition bound to spec `nvidia_gb300_factory.scope.row.v1` instantiating
// rt_gb300_factory_leaf_rack. Ports: inout [RACKS*LEAVES*72-1:0] p. Parameters:
// RACKS=2, LEAVES=4.
(* rt_spec="nvidia_gb300_factory.scope.row.v1" *)
module rt_gb300_factory_leaf_row #(parameter RACKS=2, LEAVES=4)(inout wire [RACKS*LEAVES*72-1:0] p);
    genvar k;
    for(k=0;k<RACKS;k=k+1) begin:racks rt_gb300_factory_leaf_rack #(.LEAVES(LEAVES)) unit(.p(p[k*LEAVES*72+:LEAVES*72])); end
endmodule

// Composition bound to spec `nvidia_gb300_factory.scope.row.v1` instantiating
// rt_gb300_factory_spine_rack. Ports: inout [SPINES*DOWN-1:0] p. Parameters: SPINES=2,
// DOWN=72.
(* rt_spec="nvidia_gb300_factory.scope.row.v1" *)
module rt_gb300_factory_spine_row #(parameter SPINES=2, DOWN=72)(inout wire [SPINES*DOWN-1:0] p);
    rt_gb300_factory_spine_rack #(.SPINES(SPINES),.DOWN(DOWN)) rack(.p(p));
endmodule

// Composition bound to spec `nvidia_gb300_factory.scope.plane.v1` instantiating
// rt_gb300_factory_spine_row. Ports: inout [SPINES*DOWN-1:0] p. Parameters:
// PLANE_ORDINAL=-1, SPINES=2, DOWN=72.
(* rt_spec="nvidia_gb300_factory.scope.plane.v1" *)
module rt_gb300_factory_spine_plane #(parameter PLANE_ORDINAL=-1,SPINES=2, DOWN=72)(inout wire [SPINES*DOWN-1:0] p);
    rt_gb300_factory_spine_row #(.SPINES(SPINES),.DOWN(DOWN)) spine_row(.p(p));
endmodule

// Composition bound to spec `nvidia_gb300_factory.scope.hall.v1` instantiating
// rt_gb300_factory_compute_row, rt_gb300_factory_fiber, rt_gb300_factory_leaf_row,
// rt_gb300_factory_spine_plane, rt_rotating_tier_ports. Ports: none. Parameters:
// ROWS=1, RACKS_PER_ROW=2, LEAVES_PER_RACK=4, SPINES=2, TRUNK_MM=15000. Invalid
// parameters elaborate rt_error_gb300_factory_population_must_divide_authored_tiers.
(* rt_spec="nvidia_gb300_factory.scope.hall.v1" *)
module rt_gb300_factory_hall #(parameter ROWS=1, RACKS_PER_ROW=2, LEAVES_PER_RACK=4, SPINES=2, TRUNK_MM=15000);
    localparam SU=ROWS*RACKS_PER_ROW;
    localparam TRAYS=SU*18;
    localparam LEAVES=SU*4;                 // 36 faces down and 36 up per leaf
    localparam PLANE_LEAVES=LEAVES/2;
    localparam LEAF_RACKS=LEAVES/LEAVES_PER_RACK;
    localparam DOWN=(SU*72)/SPINES;
    if(ROWS<1 || RACKS_PER_ROW<1 || LEAVES%LEAVES_PER_RACK!=0 || (SU*72)%SPINES!=0 || DOWN>128) begin:invalid_population
        rt_error_gb300_factory_population_must_divide_authored_tiers fail();
    end
    wire [TRAYS*8-1:0] faces;
    wire [LEAVES*72-1:0] leaf_ports;
    genvar r,p,t,k,l,u;
    for(r=0;r<ROWS;r=r+1) begin:rows
        rt_gb300_factory_compute_row #(.RACKS(RACKS_PER_ROW)) row(.faces(faces[r*RACKS_PER_ROW*144+:RACKS_PER_ROW*144]));
    end
    rt_gb300_factory_leaf_row #(.RACKS(LEAF_RACKS),.LEAVES(LEAVES_PER_RACK)) leaf_row(.p(leaf_ports));
    for(p=0;p<2;p=p+1) begin:planes
        wire [SPINES*DOWN-1:0] spine_ports;
        wire [PLANE_LEAVES*36-1:0] targets;
        rt_gb300_factory_spine_plane #(.PLANE_ORDINAL(p),.SPINES(SPINES),.DOWN(DOWN)) plane(.p(spine_ports));
        // Tray face k of this plane is NIC face (k/2)*4+p*2+k%2. Pair ordinal t*4+k
        // stripes across this plane's leaves, whose hall ordinals are p, p+2, ...
        for(t=0;t<TRAYS;t=t+1) begin:trays
            for(k=0;k<4;k=k+1) begin:faces_in_plane
                rt_gb300_factory_fiber #(.LENGTH_MM(1000)) cable(
                    .a(faces[t*8+(k/2)*4+p*2+k%2]),
                    .b(leaf_ports[(((t*4+k)%PLANE_LEAVES)*2+p)*72+(t*4+k)/PLANE_LEAVES]));
            end
        end
        rt_rotating_tier_ports #(.SOURCES(PLANE_LEAVES),.DESTINATIONS(SPINES),.LINKS_PER_SOURCE(36),.PORTS_PER_DESTINATION(DOWN)) distribution(
            .source_side(targets),.destination_side(spine_ports));
        for(l=0;l<PLANE_LEAVES;l=l+1) begin:leaves
            for(u=0;u<36;u=u+1) begin:uplinks
                rt_gb300_factory_fiber #(.LENGTH_MM(TRUNK_MM)) cable(.a(leaf_ports[(l*2+p)*72+36+u]),.b(targets[l*36+u]));
            end
        end
    end
endmodule
