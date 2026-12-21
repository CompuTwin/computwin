// These two placeholders have unknown GPU inventory and physical realization.
module fill_in_node;
    wire fabric;
    rt_fill_in_compute_boundary accelerator(.uplink(fabric));
endmodule
module fill_in_location;
    fill_in_node node0(), node1();
endmodule
module fill_in_lab;
    fill_in_location FillIn();
endmodule
module design;
    fill_in_lab Lab();
endmodule
