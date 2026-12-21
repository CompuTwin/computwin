// Complete source-configured rows: eight computers per row, four independent planes.
module design #(parameter ROWS=2);
    rt_onboarding_panels_datacenter #(.ROWS(ROWS)) DC();
endmodule
