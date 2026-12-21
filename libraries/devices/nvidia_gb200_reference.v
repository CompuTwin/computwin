// Configured GB200 NVL72 reference originals: ASIC-owned NVLink incidence and
// 800G OSFP-XD optics with two MPO8 faces. Not a vendor SKU or cartridge model.
// PRODUCT selects one original's specification file:
// 0 ai_pod_960kw, 1 nvl72_32plane_dual_row, 2 nvl72_4plane_breakout,
// 3 gb200_nvl72_16rack, 4 nvl72_16plane_merged_core, 5 gb200_nvl72_aria_800g.
// RT-ARCH-119: GPU packages and NVSwitch ASICs are the vendor-sourced
// rt_gb200_gpu / rt_gb200_nvswitch leaves of nvidia_nvl72.v
// (specifications/nvidia/nvl72.json, NVLink fifth generation).
// One NVLink switch tray: two typed GB200 NVSwitch ASICs (nine trays, each with
// two 72-port NVSwitches: DGX GB rack hardware guide). Configured terminal map,
// not vendor connector wiring: tray terminal 2j+a, which the original assigns to
// rack GPU ordinal j and incidence lane a, is ASIC a port j.
(* rt_spec=PRODUCT==0 ? "gb200.ai_pod_960kw.nvswitch_tray.v1" : PRODUCT==1 ? "gb200.dual_row.nvswitch_tray.v1" : PRODUCT==2 ? "gb200.4plane_breakout.nvswitch_tray.v1" : PRODUCT==3 ? "gb200.16rack.nvswitch_tray.v1" : PRODUCT==4 ? "gb200.merged_core.nvswitch_tray.v1" : "gb200.aria_800g.nvswitch_tray.v1" *)
module rt_gb200r_nvswitch_tray #(parameter PRODUCT=0)(inout wire [143:0] p);
    genvar a,j;
    for(a=0;a<2;a=a+1) begin:asics
        wire [71:0] nvlink;
        for(j=0;j<72;j=j+1) begin:ports assign nvlink[j]=p[j*2+a]; end
        rt_gb200_nvswitch chip(.nvlink(nvlink));
    end
endmodule
// Black-box leaf cell. Ports: inout a; inout b. Parameters: PRODUCT=0.
(* blackbox, rt_spec=PRODUCT==0 ? "gb200.ai_pod_960kw.nvlink_incidence.v1" : PRODUCT==1 ? "gb200.dual_row.nvlink_incidence.v1" : PRODUCT==2 ? "gb200.4plane_breakout.nvlink_incidence.v1" : PRODUCT==3 ? "gb200.16rack.nvlink_incidence.v1" : PRODUCT==4 ? "gb200.merged_core.nvlink_incidence.v1" : "gb200.aria_800g.nvlink_incidence.v1" *)
module rt_gb200r_incidence #(parameter PRODUCT=0)(inout wire a,b); endmodule
// Black-box leaf cell. Ports: inout a; inout b. Parameters: PRODUCT=0, LENGTH_MM=1000.
(* blackbox, rt_spec=PRODUCT==0 ? "gb200.ai_pod_960kw.fiber.v1" : PRODUCT==1 ? "gb200.dual_row.fiber.v1" : PRODUCT==2 ? "gb200.4plane_breakout.fiber.v1" : PRODUCT==3 ? "gb200.16rack.fiber.v1" : PRODUCT==4 ? "gb200.merged_core.fiber.v1" : "gb200.aria_800g.fiber.v1" *)
module rt_gb200r_fiber #(parameter PRODUCT=0,LENGTH_MM=1000)(inout wire a,b); endmodule
// Black-box leaf cell. Ports: inout [143:0] front; inout back. Parameters: PRODUCT=0.
(* blackbox, rt_spec=PRODUCT==0 ? "gb200.ai_pod_960kw.compute_panel.v1" : PRODUCT==1 ? "gb200.dual_row.compute_panel.v1" : PRODUCT==2 ? "gb200.4plane_breakout.compute_panel.v1" : PRODUCT==3 ? "gb200.16rack.compute_panel.v1" : PRODUCT==4 ? "gb200.merged_core.compute_panel.v1" : "gb200.aria_800g.compute_panel.v1" *)
module rt_gb200r_compute_panel #(parameter PRODUCT=0)(inout wire [143:0] front,back); endmodule
// Black-box leaf cell. Ports: inout [POSITIONS-1:0] front; inout back. Parameters:
// PRODUCT=0, POSITIONS=1.
(* blackbox, rt_spec=PRODUCT==0 ? "gb200.ai_pod_960kw.leaf_panel.v1" : PRODUCT==1 ? "gb200.dual_row.leaf_panel.v1" : PRODUCT==2 ? "gb200.4plane_breakout.leaf_panel.v1" : PRODUCT==3 ? "gb200.16rack.leaf_panel.v1" : PRODUCT==4 ? "gb200.merged_core.leaf_panel.v1" : "gb200.aria_800g.leaf_panel.v1" *)
module rt_gb200r_leaf_panel #(parameter PRODUCT=0,POSITIONS=1)(inout wire [POSITIONS-1:0] front,back); endmodule
// Black-box leaf cell bound to spec `gb200.aria_800g.spine_panel.v1`. Ports:
// inout [POSITIONS-1:0] front; inout back. Parameters: POSITIONS=288.
(* blackbox, rt_spec="gb200.aria_800g.spine_panel.v1" *)
module rt_gb200r_spine_panel #(parameter POSITIONS=288)(inout wire [POSITIONS-1:0] front,back); endmodule
// Black-box leaf cell. Ports: inout [127:0] p. Parameters: PRODUCT=0.
(* blackbox, rt_spec=PRODUCT==0 ? "gb200.ai_pod_960kw.leaf.v1" : PRODUCT==1 ? "gb200.dual_row.leaf.v1" : PRODUCT==2 ? "gb200.4plane_breakout.leaf.v1" : PRODUCT==3 ? "gb200.16rack.leaf.v1" : PRODUCT==4 ? "gb200.merged_core.leaf.v1" : "gb200.aria_800g.leaf.v1" *)
module rt_gb200r_leaf #(parameter PRODUCT=0)(inout wire [127:0] p); endmodule
// Black-box leaf cell. Ports: inout [127:0] p. Parameters: PRODUCT=0.
(* blackbox, rt_spec=PRODUCT==0 ? "gb200.ai_pod_960kw.spine.v1" : PRODUCT==1 ? "gb200.dual_row.spine.v1" : PRODUCT==2 ? "gb200.4plane_breakout.spine.v1" : PRODUCT==3 ? "gb200.16rack.spine.v1" : PRODUCT==4 ? "gb200.merged_core.spine.v1" : "gb200.aria_800g.spine.v1" *)
module rt_gb200r_spine #(parameter PRODUCT=0)(inout wire [127:0] p); endmodule

// One tray: four GPU packages, each owning 18 NVLink terminals; eight optic faces.
(* rt_spec=PRODUCT==0 ? "gb200.ai_pod_960kw.computer.v1" : PRODUCT==1 ? "gb200.dual_row.computer.v1" : PRODUCT==2 ? "gb200.4plane_breakout.computer.v1" : PRODUCT==3 ? "gb200.16rack.computer.v1" : PRODUCT==4 ? "gb200.merged_core.computer.v1" : "gb200.aria_800g.computer.v1" *)
module rt_gb200r_computer #(parameter PRODUCT=0)(inout wire [7:0] uplink,inout wire [71:0] nvlink);
    genvar g;
    for(g=0;g<4;g=g+1) begin:gpus rt_gb200_gpu chip(.nvlink(nvlink[g*18+:18])); end
endmodule

