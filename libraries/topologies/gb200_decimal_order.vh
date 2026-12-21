// Include inside a module defining DECIMAL (at most 1000). Rank (10 bits) of each
// x < DECIMAL in decimal (string) ordering of [0,DECIMAL): 10 sorts before 2.
function [DECIMAL*10-1:0] rt_gb200r_decimal_ranks;
    input integer limit;
    integer a,b,c,n;
    begin
        rt_gb200r_decimal_ranks=0; n=0;
        for(a=0;a<10 && a<limit;a=a+1) begin
            rt_gb200r_decimal_ranks[a*10+:10]=n; n=n+1;
            for(b=0;a>0 && b<10 && a*10+b<limit;b=b+1) begin
                rt_gb200r_decimal_ranks[(a*10+b)*10+:10]=n; n=n+1;
                for(c=0;c<10 && a*100+b*10+c<limit;c=c+1) begin
                    rt_gb200r_decimal_ranks[(a*100+b*10+c)*10+:10]=n; n=n+1;
                end
            end
        end
    end
endfunction
