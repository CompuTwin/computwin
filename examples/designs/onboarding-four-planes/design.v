// One or two complete configured rows; exact endpoint count = ROWS * 8.
module design #(parameter ROWS=2);
    rt_onboarding_four_datacenter #(.ROWS(ROWS)) DC();
endmodule
