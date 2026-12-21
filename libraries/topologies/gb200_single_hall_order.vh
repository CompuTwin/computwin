// Include inside a module defining ORDER_N and ORDER_FACES, the table sizes.
// Constant functions for the original's decimal (string) ordering: 10 sorts
// before 2. Each walks ordinals 0..count-1 (count <= ORDER_N, at most 999) once
// in decimal order and returns a table of 8-bit entries; callers part-select.
// Rank of each ordinal x among the ordinals of its block x/block.
function [ORDER_N*8-1:0] rt_gb200sh_block_ranks;
    input integer count,block;
    integer a,b,c,x;
    reg [ORDER_N*8-1:0] next;
    begin
        rt_gb200sh_block_ranks=0; next=0;
        for(a=0;a<10 && a<count;a=a+1) begin
            x=a;
            rt_gb200sh_block_ranks[x*8+:8]=next[(x/block)*8+:8]; next[(x/block)*8+:8]=next[(x/block)*8+:8]+1;
            for(b=0;a>0 && b<10 && a*10+b<count;b=b+1) begin
                x=a*10+b;
                rt_gb200sh_block_ranks[x*8+:8]=next[(x/block)*8+:8]; next[(x/block)*8+:8]=next[(x/block)*8+:8]+1;
                for(c=0;c<10 && a*100+b*10+c<count;c=c+1) begin
                    x=a*100+b*10+c;
                    rt_gb200sh_block_ranks[x*8+:8]=next[(x/block)*8+:8]; next[(x/block)*8+:8]=next[(x/block)*8+:8]+1;
                end
            end
        end
    end
endfunction
`ifndef RT_GB200SH_FACE_VISIT
// Give face x/width the next rank the first time decimal order reaches one of its lanes.
`define RT_GB200SH_FACE_VISIT if(!seen[x/width]) begin seen[x/width]=1'b1; rt_gb200sh_face_ranks[(x/width)*8+:8]=n; n=n+1; end
`endif
// Rank of each whole face (width consecutive ordinals) by its first lane in decimal order.
function [ORDER_FACES*8-1:0] rt_gb200sh_face_ranks;
    input integer count,width;
    integer a,b,c,x,n;
    reg [ORDER_FACES-1:0] seen;
    begin
        rt_gb200sh_face_ranks=0; seen=0; n=0;
        for(a=0;a<10 && a<count;a=a+1) begin
            x=a;
            `RT_GB200SH_FACE_VISIT
            for(b=0;a>0 && b<10 && a*10+b<count;b=b+1) begin
                x=a*10+b;
                `RT_GB200SH_FACE_VISIT
                for(c=0;c<10 && a*100+b*10+c<count;c=c+1) begin
                    x=a*100+b*10+c;
                    `RT_GB200SH_FACE_VISIT
                end
            end
        end
    end
endfunction
