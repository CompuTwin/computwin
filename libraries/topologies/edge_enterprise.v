// Pure constant permutation: ordering changes aliases, never physical endpoints.
module rt_small_dc_decimal_permutation #(parameter FIRST=0,STEP=1,COUNT=1)(
    inout wire [COUNT-1:0] logical_ports,physical_ports
);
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
    genvar i;
    for(i=0;i<COUNT;i=i+1) begin:positions
        assign logical_ports[i]=physical_ports[rt_decimal_rank(FIRST+i*STEP,FIRST,STEP,COUNT)];
    end
endmodule

// Row-local whole-connector composition. Each four-computer rack alternates
// terminals between two leaves; the destination slot is the row-global ordinal / 2.
module rt_small_dc_endpoint_trunks #(parameter RACKS=0,LENGTH_MM=0)(
    inout wire [RACKS*4-1:0] endpoints,leaves
);
    wire [RACKS*4-1:0] ordered_endpoints,ordered_leaves;
    genvar r,l;
    for(r=0;r<RACKS;r=r+1) begin:rack_order
        rt_small_dc_decimal_permutation #(.FIRST(r*4),.STEP(1),.COUNT(4)) order(
            .logical_ports(ordered_endpoints[r*4+:4]),.physical_ports(endpoints[r*4+:4]));
    end
    for(l=0;l<2;l=l+1) begin:leaf_order
        rt_small_dc_decimal_permutation #(.FIRST(l),.STEP(2),.COUNT(2*RACKS)) order(
            .logical_ports(ordered_leaves[l*2*RACKS+:2*RACKS]),.physical_ports(leaves[l*2*RACKS+:2*RACKS]));
    end
    genvar c;
    for(c=0;c<RACKS*4;c=c+1) begin:computers
        rt_small_dc_fiber #(.LENGTH_MM(LENGTH_MM)) cable(
            .a(ordered_endpoints[c]),
            .b(ordered_leaves[(c%2)*(2*RACKS)+c/2]));
    end
endmodule
// Balanced unequal-tier fanout. Rotation is explicit, and every source terminal
// gets a unique destination terminal; each leaf owns its contiguous spine slots.
module rt_small_dc_rotated_uplinks #(
    parameter LEAVES=0,SPINES=0,UPLINKS=0,SPINE_PORTS=0,LENGTH_MM=0
)(
    inout wire [LEAVES*UPLINKS-1:0] leaves,
    inout wire [SPINES*SPINE_PORTS-1:0] spines
);
    if(LEAVES<=0 || SPINES<=0 || UPLINKS<=0 || UPLINKS%SPINES!=0 ||
       LEAVES*(UPLINKS/SPINES)>SPINE_PORTS || LENGTH_MM<=0) begin:invalid
        rt_error_small_dc_uplink_dimensions_or_capacity fail();
    end
    genvar l,k;
    for(l=0;l<LEAVES;l=l+1) begin:leaves_i
        for(k=0;k<UPLINKS;k=k+1) begin:ports
            rt_small_dc_fiber #(.LENGTH_MM(LENGTH_MM)) cable(.a(leaves[l*UPLINKS+k]),
                .b(spines[((l+k)%SPINES)*SPINE_PORTS+l*(UPLINKS/SPINES)+k/SPINES]));
        end
    end
endmodule
