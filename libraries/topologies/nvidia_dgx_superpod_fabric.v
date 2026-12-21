// Eight-plane DGX H100 SuperPOD composition: two rows of four compute racks and
// one in-row leaf rack, plus one single-spine rack per plane. The authored source
// population is fixed; other counts would need new panel and rack specifications.
(* rt_spec="nvidia_dgx_superpod.scope.datacenter.v1" *)
module rt_dgx_superpod_datacenter #(parameter ROWS=2, RACKS_PER_ROW=4, TRUNK_MM=8000, UPLINK_MM=30000);
    rt_dgx_superpod_hall #(.ROWS(ROWS),.RACKS_PER_ROW(RACKS_PER_ROW),.TRUNK_MM(TRUNK_MM),.UPLINK_MM(UPLINK_MM)) HALL();
endmodule

// Composition bound to spec `nvidia_dgx_superpod.scope.row.v1` instantiating
// rt_dgx_superpod_compute_rack, rt_dgx_superpod_fiber, rt_dgx_superpod_leaf_rack.
// Ports: inout [127:0] up. Parameters: RACKS=4, TRUNK_MM=8000.
(* rt_spec="nvidia_dgx_superpod.scope.row.v1" *)
module rt_dgx_superpod_row #(parameter RACKS=4, TRUNK_MM=8000)(inout wire [127:0] up);
    // Authored decimal identity ordering of the row's sixteen node ordinals.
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
    wire [RACKS*32-1:0] compute_back;
    wire [127:0] leaf_back;
    rt_dgx_superpod_leaf_rack leaf(.down(leaf_back),.up(up));
    genvar k,m,n;
    for(k=0;k<RACKS;k=k+1) begin:racks
        rt_dgx_superpod_compute_rack #(.FIRST_NODE(k*4)) unit(.fabric(compute_back[k*32+:32]));
        // Trunk from the compute panel position that carries node k*4+m, NIC n, to
        // the leaf panel position of that node's decimal rank in plane n.
        for(m=0;m<4;m=m+1) begin:nodes
            localparam LOCAL=rt_decimal_rank(k*4+m,k*4,4);
            localparam ROW=rt_decimal_rank(k*4+m,0,RACKS*4);
            for(n=0;n<8;n=n+1) begin:trunks
                rt_dgx_superpod_fiber #(.LENGTH_MM(TRUNK_MM)) cable(.a(compute_back[k*32+n*4+LOCAL]),.b(leaf_back[n*16+ROW]));
            end
        end
    end
endmodule

// Composition bound to spec `nvidia_dgx_superpod.scope.row.v1` instantiating
// rt_dgx_superpod_spine_rack. Ports: inout [31:0] p.
(* rt_spec="nvidia_dgx_superpod.scope.row.v1" *)
module rt_dgx_superpod_spine_row(inout wire [31:0] p); rt_dgx_superpod_spine_rack rack(.p(p)); endmodule
// Composition bound to spec `nvidia_dgx_superpod.scope.plane.v1` instantiating
// rt_dgx_superpod_spine_row. Ports: inout [31:0] p. Parameters: PLANE_ORDINAL=-1.
(* rt_spec="nvidia_dgx_superpod.scope.plane.v1" *)
module rt_dgx_superpod_spine_plane #(parameter PLANE_ORDINAL=-1)(inout wire [31:0] p); rt_dgx_superpod_spine_row spine_row(.p(p)); endmodule

// Composition bound to spec `nvidia_dgx_superpod.scope.hall.v1` instantiating
// rt_dgx_superpod_fiber, rt_dgx_superpod_row, rt_dgx_superpod_spine_plane. Ports: none.
// Parameters: ROWS=2, RACKS_PER_ROW=4, TRUNK_MM=8000, UPLINK_MM=30000. Invalid
// parameters elaborate rt_error_dgx_superpod_population_is_the_authored_two_by_four.
(* rt_spec="nvidia_dgx_superpod.scope.hall.v1" *)
module rt_dgx_superpod_hall #(parameter ROWS=2, RACKS_PER_ROW=4, TRUNK_MM=8000, UPLINK_MM=30000);
    if(ROWS!=2 || RACKS_PER_ROW!=4) begin:invalid_population
        rt_error_dgx_superpod_population_is_the_authored_two_by_four fail();
    end
    wire [ROWS*128-1:0] up;
    genvar r,p,u;
    for(r=0;r<ROWS;r=r+1) begin:rows
        rt_dgx_superpod_row #(.RACKS(RACKS_PER_ROW),.TRUNK_MM(TRUNK_MM)) row(.up(up[r*128+:128]));
    end
    // Leaf l of every row serves plane l; uplink u of row r lands on spine port r*16+u.
    for(p=0;p<8;p=p+1) begin:planes
        wire [31:0] spine_ports;
        rt_dgx_superpod_spine_plane #(.PLANE_ORDINAL(p)) plane(.p(spine_ports));
        for(r=0;r<ROWS;r=r+1) begin:rows
            for(u=0;u<16;u=u+1) begin:uplinks
                rt_dgx_superpod_fiber #(.LENGTH_MM(UPLINK_MM)) cable(.a(up[r*128+p*16+u]),.b(spine_ports[r*16+u]));
            end
        end
    end
endmodule
