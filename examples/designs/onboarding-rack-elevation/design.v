// Four explicitly configured GPU computers per named rack; sixteen per row.
module design #(parameter ROWS=2);
    rt_onboarding_elevation_datacenter #(.ROWS(ROWS)) DC();
endmodule
