// Include inside a module defining ENDPOINTS, SLOTS, LEAVES and POSITIONS
// (at most 16 leaf racks per row).
`ifndef RT_GB200R_LEAF_VISIT
// Assign ordinal x the next position of its (leaf rack, plane) block, per plane.
`define RT_GB200R_LEAF_VISIT for(p=0;p<4;p=p+1) begin k=((x%SLOTS)*4+p)/LEAVES; if(k>=first && k<last) begin rt_gb200r_leaf_index[(p*ENDPOINTS+x)*12+:12]=next[(k*4+p)*12+:12]+1; next[(k*4+p)*12+:12]=next[(k*4+p)*12+:12]+1; end end
`endif
// First (or one-past-last for k+1) row-plane slot of plane p hosted by leaf rack k.
function integer rt_gb200r_slot_bound;
    input integer k,p;
    integer x;
    begin
        x=k*LEAVES-p;
        rt_gb200r_slot_bound=(x<=0)?0:(x+3)/4;
        if(rt_gb200r_slot_bound>SLOTS) rt_gb200r_slot_bound=SLOTS;
    end
endfunction
// Ordinals below ENDPOINTS whose slot lies in [lo,hi).
function integer rt_gb200r_served_count;
    input integer lo,hi;
    integer extra;
    begin
        extra=ENDPOINTS%SLOTS-lo;
        if(extra<0) extra=0;
        if(extra>hi-lo) extra=hi-lo;
        rt_gb200r_served_count=(ENDPOINTS/SLOTS)*(hi-lo)+extra;
    end
endfunction
// Panel block offset of plane p in leaf rack k: earlier planes come first.
function integer rt_gb200r_block_base;
    input integer k,p;
    integer q;
    begin
        rt_gb200r_block_base=0;
        for(q=0;q<p;q=q+1)
            rt_gb200r_block_base=rt_gb200r_block_base
                +rt_gb200r_served_count(rt_gb200r_slot_bound(k,q),rt_gb200r_slot_bound(k+1,q));
    end
endfunction
// One plus the leaf panel back index (rack*POSITIONS+position) of row-plane
// ordinal o in plane p, as entry p*ENDPOINTS+o (12 bits), for leaf racks [first,last);
// zero when no rack in that range serves o. One pass in decimal order of o.
function [4*ENDPOINTS*12-1:0] rt_gb200r_leaf_index;
    input integer first,last;
    integer p,k,a,b,c,x;
    reg [16*12*16-1:0] next;
    begin
        rt_gb200r_leaf_index=0; next=0;
        for(k=first;k<last;k=k+1)
            for(p=0;p<4;p=p+1)
                next[(k*4+p)*12+:12]=k*POSITIONS+rt_gb200r_block_base(k,p);
        for(a=0;a<10 && a<ENDPOINTS;a=a+1) begin
            x=a;
            `RT_GB200R_LEAF_VISIT
            for(b=0;a>0 && b<10 && a*10+b<ENDPOINTS;b=b+1) begin
                x=a*10+b;
                `RT_GB200R_LEAF_VISIT
                for(c=0;c<10 && a*100+b*10+c<ENDPOINTS;c=c+1) begin
                    x=a*100+b*10+c;
                    `RT_GB200R_LEAF_VISIT
                end
            end
        end
    end
endfunction
