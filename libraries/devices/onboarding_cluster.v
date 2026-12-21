// Configured AI-cluster source: generic eight-GPU computers, not a vendor NVL72 claim.
(* blackbox, rt_spec="configured.onboarding.cluster.gpu.v1" *)
module rt_onboarding_cluster_gpu(inout wire nvlink); endmodule
// Black-box leaf cell bound to spec `configured.onboarding.cluster.nvswitch.v1`. Ports:
// inout [63:0] nvlink.
(* blackbox, rt_spec="configured.onboarding.cluster.nvswitch.v1" *)
module rt_onboarding_cluster_nvswitch(inout wire [63:0] nvlink); endmodule
// Black-box leaf cell bound to spec
// `configured.onboarding.cluster.nvlink_incidence.v1`. Ports: inout a; inout b.
(* blackbox, rt_spec="configured.onboarding.cluster.nvlink_incidence.v1" *)
module rt_onboarding_cluster_incidence(inout wire a,b); endmodule
// Black-box leaf cell bound to spec `configured.onboarding.cluster.leaf.v1`. Ports:
// inout [31:0] p.
(* blackbox, rt_spec="configured.onboarding.cluster.leaf.v1" *)
module rt_onboarding_cluster_leaf(inout wire [31:0] p); endmodule
// Black-box leaf cell bound to spec `configured.onboarding.cluster.spine.v1`. Ports:
// inout [31:0] p.
(* blackbox, rt_spec="configured.onboarding.cluster.spine.v1" *)
module rt_onboarding_cluster_spine(inout wire [31:0] p); endmodule
// Black-box leaf cell. Ports: inout [PORTS-1:0] front; inout back. Parameters:
// PORTS=16.
(* blackbox, rt_spec=PORTS==32 ? "configured.onboarding.cluster.panel32.v1" : "configured.onboarding.cluster.panel16.v1" *)
module rt_onboarding_cluster_panel #(parameter PORTS=16)(inout wire [PORTS-1:0] front,back); endmodule
// Composition bound to spec `configured.onboarding.cluster.computer.v1` instantiating
// rt_onboarding_cluster_gpu. Ports: inout [3:0] p; inout [7:0] nvlink.
(* rt_spec="configured.onboarding.cluster.computer.v1" *)
module rt_onboarding_cluster_computer(inout wire [3:0] p,inout wire [7:0] nvlink);
    genvar g;
    generate for(g=0;g<8;g=g+1) begin:gpus
        rt_onboarding_cluster_gpu chip(.nvlink(nvlink[g]));
    end endgenerate
endmodule
// Composition bound to spec `configured.onboarding.cluster.compute_rack.v1`
// instantiating rt_onboarding_cluster_computer, rt_onboarding_cluster_incidence,
// rt_onboarding_cluster_nvswitch, rt_onboarding_cluster_panel,
// rt_onboarding_four_fiber. Ports: inout [31:0] p. Parameters: RACK_INDEX=0.
(* rt_spec="configured.onboarding.cluster.compute_rack.v1" *)
module rt_onboarding_cluster_compute_rack #(parameter RACK_INDEX=0)(inout wire [31:0] p);
    // Constant functions for an authored decimal identity ordering. Numeric ordinal
    // 10 sorts before 2; no runtime string parsing or engine naming inference.
    function integer rt_decimal_before;
        input integer a,b;
        integer pa,pb,da,db,done;
        begin
            pa=1; pb=1; done=0; rt_decimal_before=0;
            while(a/pa>=10) pa=pa*10;
            while(b/pb>=10) pb=pb*10;
            while(!done) begin
                da=(a/pa)%10; db=(b/pb)%10;
                if(da!=db) begin rt_decimal_before=(da<db); done=1; end
                else if(pa==1 || pb==1) begin rt_decimal_before=(pa==1 && pb!=1); done=1; end
                else begin pa=pa/10; pb=pb/10; end
            end
        end
    endfunction
    function integer rt_decimal_rank;
        input integer value,first,step,count;
        integer i;
        begin
            rt_decimal_rank=0;
            for(i=0;i<count;i=i+1)
                if(rt_decimal_before(first+i*step,value)) rt_decimal_rank=rt_decimal_rank+1;
        end
    endfunction
    wire [31:0] nics,front;
    wire [63:0] gpu_ports,switch_ports;
    rt_onboarding_cluster_panel #(.PORTS(32)) panel(.front(front),.back(p));
    rt_onboarding_cluster_nvswitch switching(.nvlink(switch_ports));
    genvar n,k,g;
    generate
        for(n=0;n<8;n=n+1) begin:nodes
            rt_onboarding_cluster_computer node(.p(nics[n*4+:4]),.nvlink(gpu_ports[n*8+:8]));
            for(k=0;k<4;k=k+1) begin:patches
                rt_onboarding_four_fiber #(.LENGTH_MM(2000)) cable(
                    .a(nics[n*4+k]),.b(front[k*8+rt_decimal_rank(RACK_INDEX*8+n,RACK_INDEX*8,1,8)]));
            end
        end
        for(g=0;g<64;g=g+1) begin:incidences
            rt_onboarding_cluster_incidence link(.a(gpu_ports[g]),.b(switch_ports[g]));
        end
    endgenerate
endmodule
// Composition bound to spec `configured.onboarding.cluster.leaf_rack.v1` instantiating
// rt_onboarding_cluster_leaf, rt_onboarding_cluster_panel, rt_onboarding_four_fiber.
// Ports: inout [15:0] back; inout up. Parameters: LEAF_INDEX=0.
(* rt_spec="configured.onboarding.cluster.leaf_rack.v1" *)
module rt_onboarding_cluster_leaf_rack #(parameter LEAF_INDEX=0)(inout wire [15:0] back,up);
    // Constant functions for an authored decimal identity ordering. Numeric ordinal
    // 10 sorts before 2; no runtime string parsing or engine naming inference.
    function integer rt_decimal_before;
        input integer a,b;
        integer pa,pb,da,db,done;
        begin
            pa=1; pb=1; done=0; rt_decimal_before=0;
            while(a/pa>=10) pa=pa*10;
            while(b/pb>=10) pb=pb*10;
            while(!done) begin
                da=(a/pa)%10; db=(b/pb)%10;
                if(da!=db) begin rt_decimal_before=(da<db); done=1; end
                else if(pa==1 || pb==1) begin rt_decimal_before=(pa==1 && pb!=1); done=1; end
                else begin pa=pa/10; pb=pb/10; end
            end
        end
    endfunction
    function integer rt_decimal_rank;
        input integer value,first,step,count;
        integer i;
        begin
            rt_decimal_rank=0;
            for(i=0;i<count;i=i+1)
                if(rt_decimal_before(first+i*step,value)) rt_decimal_rank=rt_decimal_rank+1;
        end
    endfunction
    wire [15:0] front;
    wire [31:0] leaf_p;
    rt_onboarding_cluster_panel #(.PORTS(16)) panel(.front(front),.back(back));
    rt_onboarding_cluster_leaf leaf(.p(leaf_p));
    assign up=leaf_p[16+:16];
    genvar k;
    generate for(k=0;k<16;k=k+1) begin:patches
        rt_onboarding_four_fiber #(.LENGTH_MM(2000)) cable(
            .a(front[rt_decimal_rank(k*4+LEAF_INDEX,LEAF_INDEX,4,16)]),.b(leaf_p[k]));
    end endgenerate
endmodule
// Composition bound to spec `configured.onboarding.cluster.plane.v1` instantiating
// rt_onboarding_cluster_leaf_rack. Ports: inout [63:0] back; inout up. Parameters:
// PLANE_ORDINAL=-1.
(* rt_spec="configured.onboarding.cluster.plane.v1" *)
module rt_onboarding_cluster_leaf_plane #(parameter PLANE_ORDINAL=-1)(inout wire [63:0] back,up);
    genvar l;
    generate for(l=0;l<4;l=l+1) begin:racks
        rt_onboarding_cluster_leaf_rack #(.LEAF_INDEX(l)) rack(.back(back[l*16+:16]),.up(up[l*16+:16]));
    end endgenerate
endmodule
// Composition bound to spec `configured.onboarding.cluster.row.v1` instantiating
// rt_onboarding_cluster_compute_rack, rt_onboarding_cluster_leaf_plane,
// rt_onboarding_four_fiber. Ports: inout [255:0] up.
(* rt_spec="configured.onboarding.cluster.row.v1" *)
module rt_onboarding_cluster_row(inout wire [255:0] up);
    // Constant functions for an authored decimal identity ordering. Numeric ordinal
    // 10 sorts before 2; no runtime string parsing or engine naming inference.
    function integer rt_decimal_before;
        input integer a,b;
        integer pa,pb,da,db,done;
        begin
            pa=1; pb=1; done=0; rt_decimal_before=0;
            while(a/pa>=10) pa=pa*10;
            while(b/pb>=10) pb=pb*10;
            while(!done) begin
                da=(a/pa)%10; db=(b/pb)%10;
                if(da!=db) begin rt_decimal_before=(da<db); done=1; end
                else if(pa==1 || pb==1) begin rt_decimal_before=(pa==1 && pb!=1); done=1; end
                else begin pa=pa/10; pb=pb/10; end
            end
        end
    endfunction
    function integer rt_decimal_rank;
        input integer value,first,step,count;
        integer i;
        begin
            rt_decimal_rank=0;
            for(i=0;i<count;i=i+1)
                if(rt_decimal_before(first+i*step,value)) rt_decimal_rank=rt_decimal_rank+1;
        end
    endfunction
    wire [255:0] endpoints,leaves;
    genvar r,p,c;
    generate
        for(r=0;r<8;r=r+1) begin:racks
            rt_onboarding_cluster_compute_rack #(.RACK_INDEX(r)) rack(.p(endpoints[r*32+:32]));
        end
        for(p=0;p<4;p=p+1) begin:planes
            rt_onboarding_cluster_leaf_plane #(.PLANE_ORDINAL(p)) plane(.back(leaves[p*64+:64]),.up(up[p*64+:64]));
            for(c=0;c<64;c=c+1) begin:computers
                rt_onboarding_four_fiber #(.LENGTH_MM(15000)) cable(
                    .a(endpoints[(c/8)*32+p*8+rt_decimal_rank(c,(c/8)*8,1,8)]),
                    .b(leaves[p*64+(c%4)*16+rt_decimal_rank(c,c%4,4,16)]));
            end
        end
    endgenerate
endmodule
// Composition bound to spec `configured.onboarding.cluster.spine_rack.v1` instantiating
// rt_onboarding_cluster_spine. Ports: inout [31:0] p.
(* rt_spec="configured.onboarding.cluster.spine_rack.v1" *)
module rt_onboarding_cluster_spine_rack(inout wire [31:0] p);
    rt_onboarding_cluster_spine spine(.p(p));
endmodule
// Composition bound to spec `configured.onboarding.cluster.row.v1` instantiating
// rt_onboarding_cluster_spine_rack. Ports: inout [SPINES*32-1:0] p. Parameters:
// SPINES=4.
(* rt_spec="configured.onboarding.cluster.row.v1" *)
module rt_onboarding_cluster_spine_row #(parameter SPINES=4)(inout wire [SPINES*32-1:0] p);
    genvar s;
    generate for(s=0;s<SPINES;s=s+1) begin:racks
        rt_onboarding_cluster_spine_rack rack(.p(p[s*32+:32]));
    end endgenerate
endmodule
// Composition bound to spec `configured.onboarding.cluster.plane.v1` instantiating
// rt_onboarding_cluster_spine_row. Ports: inout [SPINES*32-1:0] p. Parameters:
// PLANE_ORDINAL=-1, SPINES=4.
(* rt_spec="configured.onboarding.cluster.plane.v1" *)
module rt_onboarding_cluster_spine_plane #(parameter PLANE_ORDINAL=-1,SPINES=4)(inout wire [SPINES*32-1:0] p);
    rt_onboarding_cluster_spine_row #(.SPINES(SPINES)) spine_row(.p(p));
endmodule
// Composition bound to spec `configured.onboarding.cluster.datacenter.v1` instantiating
// rt_onboarding_cluster_hall. Ports: none. Parameters: ROWS=2.
(* rt_spec="configured.onboarding.cluster.datacenter.v1" *)
module rt_onboarding_cluster_datacenter #(parameter ROWS=2);
    rt_onboarding_cluster_hall #(.ROWS(ROWS)) HALL();
endmodule
// Composition bound to spec `configured.onboarding.cluster.hall.v1` instantiating
// rt_onboarding_cluster_row, rt_onboarding_cluster_spine_plane,
// rt_onboarding_four_fiber. Ports: none. Parameters: ROWS=2. Invalid parameters
// elaborate rt_error_onboarding_cluster_supported_rows_are_one_or_two.
(* rt_spec="configured.onboarding.cluster.hall.v1" *)
module rt_onboarding_cluster_hall #(parameter ROWS=2);
    if(ROWS<1 || ROWS>2) begin:invalid_population
        rt_error_onboarding_cluster_supported_rows_are_one_or_two fail();
    end
    localparam SPINES=ROWS*2;
    wire [ROWS*256-1:0] up;
    wire [4*SPINES*32-1:0] spines;
    genvar r,p,l,k;
    generate
        for(r=0;r<ROWS;r=r+1) begin:rows
            rt_onboarding_cluster_row row(.up(up[r*256+:256]));
        end
        for(p=0;p<4;p=p+1) begin:planes
            rt_onboarding_cluster_spine_plane #(.PLANE_ORDINAL(p),.SPINES(SPINES)) plane(.p(spines[p*SPINES*32+:SPINES*32]));
            for(r=0;r<ROWS;r=r+1) begin:rows
                for(l=0;l<4;l=l+1) begin:leaves
                    for(k=0;k<16;k=k+1) begin:ports
                        // Original source-owner rotation; each spine receives exactly32 ports.
                        rt_onboarding_four_fiber #(.LENGTH_MM(27000)) cable(
                            .a(up[r*256+p*64+l*16+k]),
                            .b(spines[p*SPINES*32+((r*4+l+k)%SPINES)*32+(r*4+l)*(16/SPINES)+k/SPINES]));
                    end
                end
            end
        end
    endgenerate
endmodule
