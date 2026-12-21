// Family: topologies/meta_dsf.v
// Supported dimensions: COMPUTE_RACKS is 1 to 8 (default 8), otherwise
// rt_error_meta_dsf_compute_population; rt_meta_dsf_hall takes ROWS 1 to 4
// (default 4), otherwise rt_error_meta_dsf_row_population. A nonzero PATCH_PANEL
// adds one 64-port rt_meta_dsf_panel to each compute rack. Row uplinks (512) and
// planes (256) are fixed.
module rt_example_topologies_meta_dsf;
    rt_meta_dsf_hall #(.ROWS(2), .COMPUTE_RACKS(3)) hall();
endmodule
