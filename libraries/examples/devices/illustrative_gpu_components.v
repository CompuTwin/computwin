// Family: devices/illustrative_gpu_components.v
// Supported dimensions: rt_illustrative_gpu_socket takes GPU_COUNT 0 or 1, otherwise
// rt_error_socket_gpu_count_must_be_zero_or_one. rt_illustrative_gpu_computer takes
// GPU_COUNT 0 or 2, otherwise rt_error_computer_gpu_count_must_be_zero_or_two.
// CAPACITY_BYTES and ORDINAL default to -1 (unknown) and change no port width.
module rt_example_devices_illustrative_gpu_components;
    rt_illustrative_gpu_computer #(.GPU_COUNT(2)) gpu_node();
    rt_illustrative_gpu_computer #(.GPU_COUNT(0)) cpu_node();
endmodule
