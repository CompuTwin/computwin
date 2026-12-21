// Include inside a module defining RANKED. Constant functions for the source's panel ordering:
// positions follow decimal (string) ordering of row-plane ordinals, so 10 sorts
// before 2. Each function walks ordinals 0..999 once in decimal order and returns
// a table of 10-bit ranks indexed by ordinal; callers part-select entries.
// Rank (6 bits) of each ordinal x < RANKED among its 36-ordinal compute rack block.
function [RANKED*6-1:0] rt_gb200r_rack_ranks;
    input integer limit;
    integer a,b,c,x;
    reg [28*6-1:0] next;
    begin
        rt_gb200r_rack_ranks=0; next=0;
        for(a=0;a<10 && a<limit;a=a+1) begin
            x=a;
            rt_gb200r_rack_ranks[x*6+:6]=next[(x/36)*6+:6]; next[(x/36)*6+:6]=next[(x/36)*6+:6]+1;
            for(b=0;a>0 && b<10 && a*10+b<limit;b=b+1) begin
                x=a*10+b;
                rt_gb200r_rack_ranks[x*6+:6]=next[(x/36)*6+:6]; next[(x/36)*6+:6]=next[(x/36)*6+:6]+1;
                for(c=0;c<10 && a*100+b*10+c<limit;c=c+1) begin
                    x=a*100+b*10+c;
                    rt_gb200r_rack_ranks[x*6+:6]=next[(x/36)*6+:6]; next[(x/36)*6+:6]=next[(x/36)*6+:6]+1;
                end
            end
        end
    end
endfunction
