// Family: topologies/powered_rack.v
// Supported dimensions: SERVER_COUNT is 1 to 4 (default 4), one PDU outlet each; a count
// outside that elaborates rt_error_powered_rack_server_count_out_of_range. The rack has two ToRs,
// four uplinks and two power inputs (feed_a, feed_b), each fed by one rt_power_cord.
module rt_example_topologies_powered_rack;
    wire [3:0] uplinks, feed_out;
    wire feed_a, feed_b;
    rt_power_feed supply(.out(feed_out));
    rt_powered_rack #(.SERVER_COUNT(2)) rack(.uplinks(uplinks), .feed_a(feed_a), .feed_b(feed_b));
    rt_power_cord #(.LENGTH_MM(6000)) feed_a_cord(.a(feed_out[0]), .b(feed_a));
    rt_power_cord #(.LENGTH_MM(6000)) feed_b_cord(.a(feed_out[1]), .b(feed_b));
endmodule
