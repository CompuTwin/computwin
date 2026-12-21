// One or two complete configured rows; exact endpoint count = ROWS * 4.
module design #(parameter ROWS=2);
    rt_onboarding_one_datacenter #(.ROWS(ROWS)) DC();
endmodule
