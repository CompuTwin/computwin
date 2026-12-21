// Single compute host without modeled internal topology.
module design;
    wire uplink;
    rt_server host(.uplink(uplink));
endmodule
