// Family: topologies/azure_ai.v
// Supported dimensions: RACKS is 1 to 72 (default 72) on rt_azure_hall and
// rt_azure_datacenter. Rows are packed by rt_exact_row_width(RACKS, 8, 9) from
// exact_packing.vh. A population outside 1..72, or one that it cannot pack,
// elaborates rt_error_rt_azure_population_must_fit_authored_hall. Each compute row
// exposes 256 uplinks, and the spine row and plane are fixed at 640 ports.
module rt_example_topologies_azure_ai;
    rt_azure_datacenter #(.RACKS(16)) datacenter();
endmodule
