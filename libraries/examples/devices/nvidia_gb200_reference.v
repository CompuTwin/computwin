// Family: devices/nvidia_gb200_reference.v
// Supported dimensions: PRODUCT selects one original's specification file:
// 0 ai_pod_960kw, 1 nvl72_32plane_dual_row, 2 nvl72_4plane_breakout,
// 3 gb200_nvl72_16rack, 4 nvl72_16plane_merged_core, 5 gb200_nvl72_aria_800g. These
// device modules declare no guard: any other value binds the aria_800g
// specifications. Leaf-panel and spine-panel widths follow POSITIONS; every other
// port width is fixed.
module rt_example_devices_nvidia_gb200_reference;
    rt_gb200r_computer #(.PRODUCT(3)) computer();
    rt_gb200r_nvswitch_tray #(.PRODUCT(3)) tray();
    rt_gb200r_leaf_panel #(.PRODUCT(3), .POSITIONS(8)) panel();
endmodule
