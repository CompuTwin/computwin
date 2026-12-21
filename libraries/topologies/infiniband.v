// Reusable two/three-tier striped rail wiring. Each bit is one typed physical link.
module rt_ib_tier_links #(parameter ROWS=1, RAILS=2, PORTS=64, SPINES=1, CORES=0,
    parameter DOWN=PORTS/2, LEAVES=64/DOWN)(
    inout wire [ROWS*RAILS*64-1:0] leaf_up,
    inout wire [RAILS*SPINES*PORTS-1:0] spines,
    inout wire [RAILS*(CORES>0?CORES:1)*PORTS-1:0] cores
);
    if(PORTS<2 || PORTS%2 || DOWN!=PORTS/2 || 64%DOWN || LEAVES!=64/DOWN ||
       ROWS<1 || RAILS<1 || SPINES<1 || DOWN%SPINES || CORES<0 ||
       ROWS*LEAVES*DOWN/SPINES>(CORES>0?DOWN:PORTS) ||
       (CORES>0 && (DOWN%CORES || SPINES*DOWN/CORES>PORTS))) begin:invalid
        rt_error_invalid_ib_tier_capacity fail();
    end
    genvar r,p,l,k,s;
    generate
      for(r=0;r<ROWS;r=r+1) begin:rows
        for(p=0;p<RAILS;p=p+1) begin:rails
          for(l=0;l<LEAVES;l=l+1) begin:leaves
            for(k=0;k<DOWN;k=k+1) begin:ports
              rt_ib_fiber #(.LENGTH_MM(6000)) cable(
                .a(leaf_up[(r*RAILS+p)*64+l*DOWN+k]),
                // Rotate each source's striping, retaining independent destination port blocks.
                .b(spines[(p*SPINES+(k+r*LEAVES+l)%SPINES)*PORTS+(r*LEAVES+l)*(DOWN/SPINES)+k/SPINES]));
            end
          end
        end
      end
      if(CORES>0) begin:upper
        for(p=0;p<RAILS;p=p+1) begin:rails
          for(s=0;s<SPINES;s=s+1) begin:switches
            for(k=0;k<DOWN;k=k+1) begin:ports
              rt_ib_fiber #(.LENGTH_MM(10000)) cable(
                .a(spines[(p*SPINES+s)*PORTS+DOWN+k]),
                .b(cores[(p*CORES+(k+s)%CORES)*PORTS+s*(DOWN/CORES)+k/CORES]));
            end
          end
        end
      end
    endgenerate
endmodule
