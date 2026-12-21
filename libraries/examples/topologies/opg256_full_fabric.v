// Family: topologies/opg256_full_fabric.v
// Supported dimensions: RACKS is 1 to 8 (default 8) on rt_opg_full_hall and
// rt_opg_full_datacenter, otherwise rt_error_opg256_racks_must_be_one_to_eight.
// The spine, plane and front-end rows have fixed port widths (128 and 64 bits).
module rt_example_topologies_opg256_full_fabric;
    rt_opg_full_datacenter #(.RACKS(3)) datacenter();
endmodule
