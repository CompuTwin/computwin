// Configured GB200 single-hall 32 lane-plane original: ASIC-owned NVLink incidence
// and 800G OSFP-XD optics whose two MPO8 faces carry four 100G Tx/Rx lanes each.
// Each HDL uplink bit is one lane. Not a vendor SKU, cartridge or panel model.
// RT-ARCH-119: GPU packages and NVSwitch ASICs are the vendor-sourced
// rt_gb200_gpu / rt_gb200_nvswitch leaves of nvidia_nvl72.v
// (specifications/nvidia/nvl72.json, NVLink fifth generation).
// One NVLink switch tray: two typed GB200 NVSwitch ASICs (nine trays, each with
// two 72-port NVSwitches: DGX GB rack hardware guide). Configured terminal map,
// not vendor connector wiring: tray terminal 2j+a, which the original assigns to
// rack GPU ordinal j and incidence lane a, is ASIC a port j.
(* rt_spec="gb200.single_hall.nvswitch_tray.v1" *)
module rt_gb200sh_nvswitch_tray(inout wire [143:0] p);
    genvar a,j;
    for(a=0;a<2;a=a+1) begin:asics
        wire [71:0] nvlink;
        for(j=0;j<72;j=j+1) begin:ports assign nvlink[j]=p[j*2+a]; end
        rt_gb200_nvswitch chip(.nvlink(nvlink));
    end
endmodule
// Black-box leaf cell bound to spec `gb200.single_hall.nvlink_incidence.v1`. Ports:
// inout a; inout b.
(* blackbox, rt_spec="gb200.single_hall.nvlink_incidence.v1" *)
module rt_gb200sh_incidence(inout wire a,b); endmodule
// One LC-duplex trunk carries one lane.
(* blackbox, rt_spec="gb200.single_hall.fiber.v1" *)
module rt_gb200sh_fiber #(parameter LENGTH_MM=1000)(inout wire a,b); endmodule
// One MPO8 assembly: each end mates one whole four-lane face, lane i to lane i.
(* blackbox, rt_spec="gb200.single_hall.patch.v1" *)
module rt_gb200sh_patch #(parameter LENGTH_MM=1000)(inout wire [3:0] a,b); endmodule
// 144 MPO8 front faces (576 lanes) fan out 1:4 to 576 LC-duplex back positions.
(* blackbox, rt_spec="gb200.single_hall.compute_panel.v1" *)
module rt_gb200sh_compute_panel(inout wire [575:0] front,back); endmodule
// 90 MPO8 front faces (360 lanes) fan out 1:4 to 360 LC-duplex back positions.
(* blackbox, rt_spec="gb200.single_hall.leaf_panel.v1" *)
module rt_gb200sh_leaf_panel(inout wire [359:0] front,back); endmodule
// 64 OSFP-XD cages, 128 MPO8 faces, 512 lanes.
(* blackbox, rt_spec="gb200.single_hall.leaf.v1" *)
module rt_gb200sh_leaf(inout wire [511:0] p); endmodule
// Black-box leaf cell bound to spec `gb200.single_hall.spine.v1`. Ports:
// inout [511:0] p.
(* blackbox, rt_spec="gb200.single_hall.spine.v1" *)
module rt_gb200sh_spine(inout wire [511:0] p); endmodule

// One tray: four GPU packages owning 18 NVLink terminals each; four optics,
// eight MPO8 faces, 32 lanes. Face k carries lanes 4k..4k+3.
(* rt_spec="gb200.single_hall.computer.v1" *)
module rt_gb200sh_computer(inout wire [31:0] uplink,inout wire [71:0] nvlink);
    genvar g;
    for(g=0;g<4;g=g+1) begin:gpus rt_gb200_gpu chip(.nvlink(nvlink[g*18+:18])); end
endmodule
