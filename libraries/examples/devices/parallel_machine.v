// Family: devices/parallel_machine.v
// Supported dimensions: DEGREE is a positive count of adjacent ports per site.
// The additional local port joins the site's injection point to its router.
module rt_example_devices_parallel_machine(inout wire host0, host1);
    wire a, b;
    rt_parallel_site #(.DEGREE(1)) left(.endpoint(host0), .neighbor(a));
    rt_parallel_site #(.DEGREE(1)) right(.endpoint(host1), .neighbor(b));
    rt_parallel_adjacency link(.a(a), .b(b));
endmodule
