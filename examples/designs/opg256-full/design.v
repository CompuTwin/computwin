// Full OCP OPG256 dual-plane backend and frontend; RACKS selects 1..8 compute racks.
module design #(parameter RACKS=8);
    rt_opg_full_datacenter #(.RACKS(RACKS)) DC();
endmodule
