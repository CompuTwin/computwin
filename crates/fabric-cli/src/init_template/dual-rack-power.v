// Two racks, dual-homed servers, two independent power feeds. Data and power are both connections.
//
// rt_powered_rack (libraries/topologies/powered_rack.v, `computwin library show rt_powered_rack`)
// holds two ToR switches (tor_a, tor_b), two PDUs (pdu_a, pdu_b) and four servers.
//   Data:  every server has two ports; port 0 goes to tor_a and port 1 to tor_b of its rack. The
//          four ToRs reach two spines, which join the racks (rt_leaf_spine_links is the link module
//          that joins racks: it cables leaf ports to spine ports).
//   Power: feed_a powers pdu_a of both racks, feed_b powers pdu_b of both racks, through rt_power_cord.
//          Every server and every ToR has two power inputs, ac[0] from pdu_a and ac[1] from pdu_b,
//          so each keeps power when either feed fails (nothing is a single-fed load).
//
// Bundled parts, from `computwin library list power`: rt_power_feed (source), rt_pdu (current
// limit), rt_powered_server and rt_powered_leaf16 (power in), rt_power_cord (connection). The
// spines and fibers are rt_spine16 and rt_fiber. constraints.tcl puts every power terminal in one
// domain, so `computwin simulate design.graph --fail-vertex feed_a` lists what loses power.
module design;
    wire [3:0] feed_a_out, feed_b_out;
    rt_power_feed feed_a(.out(feed_a_out));
    rt_power_feed feed_b(.out(feed_b_out));

    wire [15:0] spine0, spine1;
    wire [7:0] rack_uplinks, spine_downlinks;
    rt_spine16 spine_a(.p(spine0));
    rt_spine16 spine_b(.p(spine1));

    // Feed circuit r goes to rack r: one cord to its feed_a input, one to its feed_b input.
    genvar r;
    generate for (r = 0; r < 2; r = r + 1) begin : racks
        wire rack_feed_a, rack_feed_b;
        rt_powered_rack #(.SERVER_COUNT(4)) rack(
            .uplinks(rack_uplinks[4*r +: 4]), .feed_a(rack_feed_a), .feed_b(rack_feed_b));
        rt_power_cord #(.LENGTH_MM(6000)) feed_a_cord(.a(feed_a_out[r]), .b(rack_feed_a));
        rt_power_cord #(.LENGTH_MM(6000)) feed_b_cord(.a(feed_b_out[r]), .b(rack_feed_b));
    end endgenerate

    // The four ToRs (rack 0 tor_a, tor_b, then rack 1 tor_a, tor_b) are the leaves, each with two
    // uplinks, one to each spine. Spine ports 0-3 face the four ToRs.
    assign spine_downlinks = {spine1[3:0], spine0[3:0]};
    rt_leaf_spine_links #(.LEAVES(4), .SPINES(2), .LINKS_PER_PAIR(1), .LENGTH_MM(8000)) fabric(
        .leaf_ports(rack_uplinks), .spine_ports(spine_downlinks));
endmodule
