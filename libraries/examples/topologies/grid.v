// Family: topologies/grid.v
// Supported dimensions: X and Y are positive, LENGTH_MM is positive and WRAP is
// exactly 0 or 1. A wrapped grid (rt_torus_links) needs X >= 2 and Y >= 2.
// Anything else elaborates rt_error_invalid_grid_dimensions_or_length. The port
// vector has X*Y*4 bits, ordered east, west, north, south per node; 1 x N and
// 1 x 1 meshes are valid.
module rt_example_topologies_grid;
    wire [23:0] mesh_ports;
    wire [15:0] torus_ports;
    rt_mesh_links #(.X(3), .Y(2), .LENGTH_MM(1000)) mesh(.ports(mesh_ports));
    rt_torus_links #(.X(2), .Y(2), .LENGTH_MM(1000)) torus(.ports(torus_ports));
endmodule
