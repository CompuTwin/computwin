// Pure terminal transpose; caller owns all link instances and hardware facts.
module rt_full_bipartite_ports #(parameter LEFT=0,RIGHT=0)(
    inout wire [LEFT*RIGHT-1:0] left,right
);
    if(LEFT<=0 || RIGHT<=0) begin:invalid_dimensions
        rt_error_full_bipartite_dimensions_must_be_positive fail();
    end
    genvar g,s;
    for(g=0;g<LEFT;g=g+1) begin:left_owners
        for(s=0;s<RIGHT;s=s+1) begin:right_owners
            assign left[g*RIGHT+s]=right[s*LEFT+g];
        end
    end
endmodule
