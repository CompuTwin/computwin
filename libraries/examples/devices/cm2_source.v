// Family: devices/cm2_source.v
// Supported dimensions: DIMENSIONS is 1 to 12 (default 12) on rt_cm2_hall and
// rt_cm2_datacenter, otherwise rt_error_cm2_dimensions_outside_authored_router.
// The 14-port router reserves two endpoint ports. The hall builds a
// 2^(D/2) x 2^((D+1)/2) node grid with D*(nodes/2) hypercube links.
module rt_example_devices_cm2_source;
    rt_cm2_datacenter #(.DIMENSIONS(4)) datacenter();
endmodule
