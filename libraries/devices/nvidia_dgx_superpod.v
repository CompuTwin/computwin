// Configured translation of the reference-derived DGX H100 SuperPOD intent.
// Eight GPU owners and eight single-face 400G NICs per node are source facts;
// panel density/placement and cable lengths are RackTwin draft assumptions.
(* blackbox, rt_spec="nvidia_dgx_superpod.gpu.v1" *) module rt_dgx_superpod_gpu(inout wire [15:0] nvlink); endmodule
(* blackbox, rt_spec="nvidia_dgx_superpod.nvswitch.v1" *) module rt_dgx_superpod_nvswitch(inout wire [31:0] p); endmodule
(* blackbox, rt_spec="nvidia_dgx_superpod.nvlink_incidence.v1" *) module rt_dgx_superpod_incidence(inout wire a,b); endmodule
(* blackbox, rt_spec="nvidia_dgx_superpod.fiber.v1" *) module rt_dgx_superpod_fiber #(parameter LENGTH_MM=1000)(inout wire a,b); endmodule
(* blackbox, rt_spec="nvidia_dgx_superpod.leaf.v1" *) module rt_dgx_superpod_leaf(inout wire [63:0] p); endmodule
(* blackbox, rt_spec="nvidia_dgx_superpod.spine.v1" *) module rt_dgx_superpod_spine(inout wire [63:0] p); endmodule
(* blackbox, rt_spec=POSITIONS==32 ? "nvidia_dgx_superpod.panel32.v1" : "nvidia_dgx_superpod.panel128.v1" *)
module rt_dgx_superpod_panel #(parameter POSITIONS=32)(inout wire [POSITIONS-1:0] front,back); endmodule

// Composition bound to spec `nvidia_dgx_superpod.computer.v1` instantiating
// rt_dgx_superpod_gpu. Ports: inout [7:0] uplink; inout [127:0] nvlink.
(* rt_spec="nvidia_dgx_superpod.computer.v1" *)
module rt_dgx_superpod_computer(inout wire [7:0] uplink,inout wire [127:0] nvlink);
    genvar g;
    for(g=0;g<8;g=g+1) begin:gpus rt_dgx_superpod_gpu chip(.nvlink(nvlink[g*16+:16])); end
endmodule

// Four nodes, sixteen NVLink switch trays and the 32-position endpoint panel.
// Tray s takes GPU link ordinal (decimal rank of s) at each GPU's rack ordinal;
// NIC n of node m patches to panel position n*4 + the node's in-rack decimal rank.
(* rt_spec="nvidia_dgx_superpod.compute_rack.v1" *)
module rt_dgx_superpod_compute_rack #(parameter FIRST_NODE=0)(inout wire [31:0] fabric);
    // Authored decimal identity ordering: ordinal 10 sorts before 2. These constant
    // functions order named source identities; they parse no strings at run time.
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
        input integer value,first,count;
        integer i;
        begin
            rt_decimal_rank=0;
            for(i=0;i<count;i=i+1)
                if(rt_decimal_before(first+i,value)) rt_decimal_rank=rt_decimal_rank+1;
        end
    endfunction
    wire [31:0] nics,front;
    wire [511:0] gpu_links,tray_ports;
    rt_dgx_superpod_panel #(.POSITIONS(32)) panel(.front(front),.back(fabric));
    genvar c,s,g,n;
    for(c=0;c<4;c=c+1) begin:computers
        rt_dgx_superpod_computer unit(.uplink(nics[c*8+:8]),.nvlink(gpu_links[c*128+:128]));
        localparam POSITION=rt_decimal_rank(FIRST_NODE+c,FIRST_NODE,4);
        for(n=0;n<8;n=n+1) begin:patches
            rt_dgx_superpod_fiber #(.LENGTH_MM(1000)) cable(.a(nics[c*8+n]),.b(front[n*4+POSITION]));
        end
    end
    for(s=0;s<16;s=s+1) begin:trays rt_dgx_superpod_nvswitch unit(.p(tray_ports[s*32+:32])); end
    for(s=0;s<16;s=s+1) begin:tray_links
        localparam RANK=rt_decimal_rank(s,0,16);
        for(g=0;g<32;g=g+1) begin:gpu_owners
            rt_dgx_superpod_incidence link(.a(gpu_links[g*16+RANK]),.b(tray_ports[s*32+g]));
        end
    end
endmodule

// Eight leaves (one per plane) behind a 128-position panel. Downlink j of leaf l
// patches to front position l*16 + decimal rank of j among the row's 16 nodes.
(* rt_spec="nvidia_dgx_superpod.leaf_rack.v1" *)
module rt_dgx_superpod_leaf_rack(inout wire [127:0] down,up);
    // Authored decimal identity ordering: ordinal 10 sorts before 2. These constant
    // functions order named source identities; they parse no strings at run time.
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
        input integer value,first,count;
        integer i;
        begin
            rt_decimal_rank=0;
            for(i=0;i<count;i=i+1)
                if(rt_decimal_before(first+i,value)) rt_decimal_rank=rt_decimal_rank+1;
        end
    endfunction
    wire [127:0] front;
    wire [511:0] ports;
    rt_dgx_superpod_panel #(.POSITIONS(128)) panel(.front(front),.back(down));
    genvar l,j;
    for(l=0;l<8;l=l+1) begin:leaves
        rt_dgx_superpod_leaf unit(.p(ports[l*64+:64]));
        assign up[l*16+:16]=ports[l*64+32+:16];
    end
    for(j=0;j<16;j=j+1) begin:downlinks
        localparam POSITION=rt_decimal_rank(j,0,16);
        for(l=0;l<8;l=l+1) begin:patches
            rt_dgx_superpod_fiber #(.LENGTH_MM(1000)) cable(.a(front[l*16+POSITION]),.b(ports[l*64+j]));
        end
    end
endmodule

// Composition bound to spec `nvidia_dgx_superpod.spine_rack.v1` instantiating
// rt_dgx_superpod_spine. Ports: inout [31:0] p.
(* rt_spec="nvidia_dgx_superpod.spine_rack.v1" *)
module rt_dgx_superpod_spine_rack(inout wire [31:0] p);
    wire [31:0] vacant;
    rt_dgx_superpod_spine spine(.p({vacant,p}));
endmodule
