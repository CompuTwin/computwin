// Translation of examples/templates/gpu-node.yaml.
// "accelerator" is the authored name of a Compute, not evidence of GPU count.
module gpu_node;
    gpu_lab Lab();
endmodule

(* rt_kind = "datacenter" *) module gpu_lab;
    gpu_rack FillIn();
endmodule

(* rt_kind = "rack" *) module gpu_rack;
    gpu_tray node0();
    gpu_tray node1();
endmodule

(* rt_kind = "tray" *) module gpu_tray;
    wire nic;
    rt_compute accelerator(.nic(nic));
endmodule
