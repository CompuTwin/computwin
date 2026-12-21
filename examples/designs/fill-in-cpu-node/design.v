// Logical path scopes retain source identities without inventing rack geometry.
module fill_in_machine;
    wire fabric;
    rt_fill_in_cpu_node host(.uplink(fabric));
endmodule
module fill_in_location;
    fill_in_machine machine();
endmodule
module fill_in_lab;
    fill_in_location FillIn();
endmodule
module design;
    fill_in_lab Lab();
endmodule
