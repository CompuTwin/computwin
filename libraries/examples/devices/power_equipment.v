// Family: devices/power_equipment.v
// Supported dimensions: a feed has four circuits, a PDU six outlets (0-3 for servers in the
// rack module), a powered server and a powered leaf two power inputs each. Cords join one power
// output to one power input; LENGTH_MM is required and positive. The parts need
// specifications/configured/illustrative-power.json.
module rt_example_devices_power_equipment;
    wire [3:0] feed_out;
    wire pdu_feed;
    wire [1:0] tor_ac;
    wire [5:0] pdu_out;
    wire [1:0] nic, ac;
    wire [15:0] tor_ports;
    rt_power_feed feed(.out(feed_out));
    rt_power_cord #(.LENGTH_MM(6000)) feed_cord(.a(feed_out[0]), .b(pdu_feed));
    rt_pdu pdu(.feed(pdu_feed), .out(pdu_out));
    rt_powered_server server(.uplink(nic), .ac(ac));
    rt_power_cord #(.LENGTH_MM(1500)) server_cord(.a(pdu_out[0]), .b(ac[0]));
    rt_powered_leaf16 tor(.p(tor_ports), .ac(tor_ac));
    rt_power_cord #(.LENGTH_MM(1000)) tor_cord(.a(pdu_out[4]), .b(tor_ac[0]));
    rt_fiber #(.LENGTH_MM(2000)) nic0_cable(.a(nic[0]), .b(tor_ports[0]));
endmodule
