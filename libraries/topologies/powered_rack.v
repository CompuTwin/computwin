// Rack with two ToR switches, two PDUs and SERVER_COUNT dual-homed, dual-fed servers (1 to 4).
// Data: server port 0 goes to tor_a and port 1 to tor_b. Power: every ToR's and every server's ac[0]
// is fed by pdu_a (from the rack's feed_a) and ac[1] by pdu_b (from feed_b), so every device keeps
// power when either feed fails.
// Ports: uplinks[1:0] are tor_a ports 8-9 and uplinks[3:2] are tor_b ports 8-9 (join racks with
// rt_leaf_spine_links); feed_a and feed_b are the rack's power inputs, one cord each from a
// rt_power_feed circuit. Needs specifications/configured/illustrative-power.json.
(* rt_spec="illustrative.power.rack.v1" *)
module rt_powered_rack #(parameter SERVER_COUNT=4)(inout wire [3:0] uplinks, input wire feed_a, feed_b);
    wire [15:0] tor_a_ports, tor_b_ports;
    wire [1:0] tor_a_ac, tor_b_ac;
    wire [5:0] pdu_a_out, pdu_b_out;
    assign uplinks = {tor_b_ports[9:8], tor_a_ports[9:8]};
    rt_powered_leaf16 tor_a(.p(tor_a_ports), .ac(tor_a_ac));
    rt_powered_leaf16 tor_b(.p(tor_b_ports), .ac(tor_b_ac));
    rt_pdu pdu_a(.feed(feed_a), .out(pdu_a_out));
    rt_pdu pdu_b(.feed(feed_b), .out(pdu_b_out));
    rt_power_cord #(.LENGTH_MM(1000)) tor_a_ac0_cord(.a(pdu_a_out[4]), .b(tor_a_ac[0]));
    rt_power_cord #(.LENGTH_MM(1000)) tor_a_ac1_cord(.a(pdu_b_out[4]), .b(tor_a_ac[1]));
    rt_power_cord #(.LENGTH_MM(1000)) tor_b_ac0_cord(.a(pdu_a_out[5]), .b(tor_b_ac[0]));
    rt_power_cord #(.LENGTH_MM(1000)) tor_b_ac1_cord(.a(pdu_b_out[5]), .b(tor_b_ac[1]));
    genvar i;
    generate
        if(SERVER_COUNT<1 || SERVER_COUNT>4) begin: invalid
            rt_error_powered_rack_server_count_out_of_range fail();
        end
        for(i=0;i<SERVER_COUNT;i=i+1) begin: servers
            wire [1:0] nic, ac;
            rt_powered_server server(.uplink(nic), .ac(ac));
            rt_fiber #(.LENGTH_MM(2000)) nic0_cable(.a(nic[0]), .b(tor_a_ports[i]));
            rt_fiber #(.LENGTH_MM(2000)) nic1_cable(.a(nic[1]), .b(tor_b_ports[i]));
            rt_power_cord #(.LENGTH_MM(1500)) ac0_cord(.a(pdu_a_out[i]), .b(ac[0]));
            rt_power_cord #(.LENGTH_MM(1500)) ac1_cord(.a(pdu_b_out[i]), .b(ac[1]));
        end
    endgenerate
endmodule
