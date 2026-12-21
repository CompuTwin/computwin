// Family: devices/onboarding_cluster.v
// Supported dimensions: ROWS is 1 or 2 (default 2) on rt_onboarding_cluster_hall
// and rt_onboarding_cluster_datacenter, otherwise
// rt_error_onboarding_cluster_supported_rows_are_one_or_two. The spine row takes
// SPINES (default 4) with SPINES*32 ports, and the panel takes PORTS (default 16).
module rt_example_devices_onboarding_cluster;
    rt_onboarding_cluster_datacenter #(.ROWS(1)) datacenter();
endmodule
