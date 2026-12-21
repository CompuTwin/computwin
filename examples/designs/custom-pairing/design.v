// Reusable structural composition of the original configured wiring example.
module design;
    // Explicit correction of the original callback/full-isolation conflict.
    rt_wp_custom_datacenter #(.PAIRING_PER_NIC(1)) DC();
endmodule
