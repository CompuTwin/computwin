// Per-node attachments: 0 east, 1 west, 2 north, 3 south.
// Node index = row*X+column. Extent-two torus dimensions use two
// separate physical cables on distinct ports between each neighboring pair.
module rt_grid_links #(
    parameter X = 0, Y = 0, WRAP = 0, LENGTH_MM = 0
)(inout wire [X*Y*4-1:0] ports);
    genvar row, col;
    generate
        if (X <= 0 || Y <= 0 || LENGTH_MM <= 0 ||
            (WRAP != 0 && WRAP != 1) || (WRAP && (X < 2 || Y < 2))) begin : invalid
            rt_error_invalid_grid_dimensions_or_length fail();
        end else begin : valid
            for (row=0; row<Y; row=row+1) begin : rows
                for (col=0; col<X; col=col+1) begin : columns
                    if (col+1<X || WRAP) begin : east
                        rt_fiber #(.LENGTH_MM(LENGTH_MM)) cable(
                            .a(ports[(row*X+col)*4]),
                            .b(ports[(row*X+(col+1)%X)*4+1]));
                    end
                    if (row+1<Y || WRAP) begin : north
                        rt_fiber #(.LENGTH_MM(LENGTH_MM)) cable(
                            .a(ports[(row*X+col)*4+2]),
                            .b(ports[(((row+1)%Y)*X+col)*4+3]));
                    end
                end
            end
        end
    endgenerate
endmodule

// Open X-by-Y mesh: rt_grid_links with WRAP=0; boundary ports stay unconnected.
module rt_mesh_links #(parameter X=0, Y=0, LENGTH_MM=0)
(inout wire [X*Y*4-1:0] ports);
    rt_grid_links #(.X(X),.Y(Y),.WRAP(0),.LENGTH_MM(LENGTH_MM)) grid(.ports(ports));
endmodule

// X-by-Y torus: rt_grid_links with WRAP=1; both extents must be at least 2.
module rt_torus_links #(parameter X=0, Y=0, LENGTH_MM=0)
(inout wire [X*Y*4-1:0] ports);
    rt_grid_links #(.X(X),.Y(Y),.WRAP(1),.LENGTH_MM(LENGTH_MM)) grid(.ports(ports));
endmodule
