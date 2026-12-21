// Independent instance shapes. Network card inventory describes the provider's
// interface to the tenant. There is no implied physical switch or rack layout.
module design;
    ec2_p5 p5();
    ec2_p5e p5e();
    ec2_p5en p5en();
    ec2_p6_b200 p6_b200();
    ec2_p6_b300 p6_b300();
    ec2_p6e p6e_gb200();
    azure_nd_h100_v5 nd_h100_v5();
endmodule

(* rt_spec="ec2.p5.48xlarge.v1" *)
module ec2_p5;
    ec2_7r13 cores();
    ec2_host_io #(.CARDS(32)) io();
    genvar i;
    for (i=0; i<8; i=i+1) begin: devices
        ec2_h100 gpu();
    end
endmodule

(* rt_spec="ec2.p5e.48xlarge.v1" *)
module ec2_p5e;
    ec2_7r13 cores();
    ec2_host_io #(.CARDS(32)) io();
    genvar i;
    for (i=0; i<8; i=i+1) begin: devices
        ec2_h200 gpu();
    end
endmodule

(* rt_spec="ec2.p5en.48xlarge.v1" *)
module ec2_p5en;
    ec2_sapphire cores();
    ec2_host_io #(.CARDS(16)) io();
    genvar i;
    for (i=0; i<8; i=i+1) begin: devices
        ec2_h200 gpu();
    end
endmodule

(* rt_spec="ec2.p6-b200.48xlarge.v1" *)
module ec2_p6_b200;
    ec2_emerald cores();
    ec2_host_io #(.CARDS(8)) io();
    genvar i;
    for (i=0; i<8; i=i+1) begin: devices
        ec2_b200 gpu();
    end
endmodule

(* rt_spec="ec2.p6-b300.48xlarge.v1" *)
module ec2_p6_b300;
    ec2_emerald cores();
    ec2_host_io #(.CARDS(17), .LARGE(1)) io();
    genvar i;
    for (i=0; i<8; i=i+1) begin: devices
        ec2_b300 gpu();
    end
endmodule

module ec2_host_io #(parameter CARDS=8, LARGE=0);
    if (LARGE) begin: expanded
        ec2_memory_4096 dram();
    end else begin: standard
        ec2_memory_2048 dram();
    end
    genvar i;
    for (i=0; i<8; i=i+1) begin: volumes
        ec2_nvme_3800 cache();
    end
    for (i=0; i<CARDS; i=i+1) begin: cards
        ec2_card adapter();
    end
endmodule

(* rt_spec="ec2.p6e-gb200.36xlarge.v1" *)
module ec2_p6e;
    ec2_grace cores();
    ec2_memory_960 dram();
    genvar i;
    for (i=0; i<4; i=i+1) begin: devices
        ec2_gb200_gpu gpu();
    end
    for (i=0; i<3; i=i+1) begin: volumes
        ec2_nvme_7500 cache();
    end
    for (i=0; i<17; i=i+1) begin: cards
        ec2_card adapter();
    end
endmodule

(* rt_spec="azure.nd96isr_h100_v5.v1" *)
module azure_nd_h100_v5;
    azure_sapphire cores();
    azure_memory dram();
    azure_local temp_disk();
    genvar i;
    for (i=0; i<8; i=i+1) begin: devices
        azure_h100 gpu();
        azure_cx7 adapter();
    end
endmodule

// Logical CPU groups describe the presented cores. Socket count remains unknown.
(* blackbox, rt_spec="ec2.7r13.v1" *) module ec2_7r13; endmodule
(* blackbox, rt_spec="ec2.sapphire.v1" *) module ec2_sapphire; endmodule
(* blackbox, rt_spec="ec2.emerald.v1" *) module ec2_emerald; endmodule
(* blackbox, rt_spec="ec2.grace.v1" *) module ec2_grace; endmodule
(* blackbox, rt_spec="azure.sapphire.v1" *) module azure_sapphire; endmodule
(* blackbox, rt_spec="ec2.h100.v1" *) module ec2_h100; endmodule
(* blackbox, rt_spec="ec2.h200.v1" *) module ec2_h200; endmodule
(* blackbox, rt_spec="ec2.b200.v1" *) module ec2_b200; endmodule
(* blackbox, rt_spec="ec2.b300.v1" *) module ec2_b300; endmodule
(* blackbox, rt_spec="ec2.gb200_gpu.v1" *) module ec2_gb200_gpu; endmodule
(* blackbox, rt_spec="azure.h100.v1" *) module azure_h100; endmodule
(* blackbox, rt_spec="ec2.memory_2048.v1" *) module ec2_memory_2048; endmodule
(* blackbox, rt_spec="ec2.memory_4096.v1" *) module ec2_memory_4096; endmodule
(* blackbox, rt_spec="ec2.memory_960.v1" *) module ec2_memory_960; endmodule
(* blackbox, rt_spec="azure.memory.v1" *) module azure_memory; endmodule
(* blackbox, rt_spec="ec2.card.v1" *) module ec2_card; endmodule
(* blackbox, rt_spec="azure.cx7.v1" *) module azure_cx7; endmodule
(* blackbox, rt_spec="ec2.nvme_3800.v1" *) module ec2_nvme_3800; endmodule
(* blackbox, rt_spec="ec2.nvme_7500.v1" *) module ec2_nvme_7500; endmodule
(* blackbox, rt_spec="azure.local.v1" *) module azure_local; endmodule
