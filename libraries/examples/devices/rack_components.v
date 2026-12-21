// Family: devices/rack_components.v
// Supported dimensions: rt_socket takes GPU_COUNT 0 or 1, otherwise
// rt_error_socket_gpu_count_must_be_zero_or_one. rt_computer takes GPU_COUNT 0 or 2,
// otherwise rt_error_computer_gpu_count_must_be_zero_or_two. rt_tor32 binds
// illustrative.tor32.v1 when TOR_PROFILE is 0 and illustrative.tor32.roomy.v1
// otherwise. Every port width is a literal in its declaration.
module rt_example_devices_rack_components;
    rt_computer #(.GPU_COUNT(2)) node();
    rt_tor32 tor();
    rt_spine32 spine();
endmodule
