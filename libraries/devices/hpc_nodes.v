// Compute-node inventory. The LUMI-G node can also expose its four adapters
// in a wired group. No module assigns runtime ordinals.

// Frontier compute node with two burst-buffer SSDs.
(* rt_spec="hpc.frontier.node.v1" *)
module rt_frontier_node;
    hpc_frontier_cpu cpu();
    hpc_frontier_ddr4 dram();
    hpc_frontier_nvme ssd0(), ssd1();
    hpc_mi250x_inventory hardware();
endmodule

// LUMI-G with four separate DDR4 groups for NPS4. Each external port names
// the Slingshot endpoint paired with the same module in the inventory.
(* rt_spec="hpc.lumig.node.v1" *)
module rt_lumig_node(inout wire [3:0] p);
    hpc_lumig_cpu cpu();
    hpc_mi250x_inventory hardware(.p(p));
    genvar n;
    for (n=0; n<4; n=n+1) begin: memory_domains
        hpc_lumig_ddr4 dram();
    end
endmodule

// Four accelerator and network positions. Inventory-only uses leave p open.
module hpc_mi250x_inventory(inout wire [3:0] p);
    genvar i;
    for (i=0; i<4; i=i+1) begin: modules
        hpc_mi250x package_gpu();
        hpc_slingshot adapter(.p(p[i]));
    end
endmodule

// One installed package containing two graphics compute dies.
(* rt_spec="hpc.mi250x.v1" *)
module hpc_mi250x;
    hpc_gcd gcd0(), gcd1();
endmodule

// Aurora: CPU HBM and DDR are different resources. Do not add GPU HBM to either.
(* rt_spec="hpc.aurora.node.v1" *)
module rt_aurora_node;
    genvar i;
    for (i=0; i<2; i=i+1) begin: sockets
        hpc_9470c cpu();
        hpc_aurora_ddr5 dram();
        hpc_aurora_hbm hbm();
    end
    for (i=0; i<6; i=i+1) begin: accelerators
        hpc_max1550 gpu();
    end
    for (i=0; i<8; i=i+1) begin: interfaces
        hpc_aurora_nic adapter();
    end
endmodule

// One MI300A is a shared-memory APU. Keep a single package and one HBM pool
// per socket. An accelerator complex die is not an independently installed GPU.
(* rt_spec="hpc.elcapitan.node.v1" *)
module rt_el_capitan_node;
    genvar i;
    for (i=0; i<4; i=i+1) begin: sockets
        hpc_mi300a apu();
        hpc_elcapitan_hbm shared_memory();
        hpc_elcapitan_nic adapter();
    end
endmodule

// An MI300A contains three CPU, six accelerator and four I/O dies.
(* rt_spec="hpc.elcapitan.mi300a.v1" *)
module hpc_mi300a;
    genvar i;
    for (i=0; i<3; i=i+1) begin: cpu_complex
        hpc_ccd die();
    end
    for (i=0; i<6; i=i+1) begin: accelerator_complex
        hpc_xcd die();
    end
    for (i=0; i<4; i=i+1) begin: io
        hpc_iod die();
    end
endmodule

// One four-superchip Alps GH200 node.
(* rt_spec="hpc.alps.node.v1" *)
module rt_alps_node;
    genvar i;
    for (i=0; i<4; i=i+1) begin: gh200
        hpc_grace cpu();
        hpc_alps_lpddr5x host_memory();
        hpc_hopper gpu();
        hpc_alps_nic adapter();
    end
endmodule

// Standard Summit node with three V100s per POWER9.
(* rt_spec="hpc.summit.node.v1" *)
module rt_summit_node;
    hpc_summit_ddr4 dram();
    hpc_summit_nvme burst_buffer();
    genvar i;
    for (i=0; i<2; i=i+1) begin: sockets
        hpc_power9 cpu();
        hpc_v100 gpu0(), gpu1(), gpu2();
    end
endmodule

// The twelve-core Cray XT5 configuration of Jaguar.
(* rt_spec="hpc.jaguar.node.v1" *)
module rt_jaguar_node;
    hpc_istanbul cpu0(), cpu1();
    hpc_jaguar_dram dram();
endmodule

// Vector-equipped CM-5 processing node with four independent banks.
(* rt_spec="hpc.cm5.node.v1" *)
module rt_cm5_vector_node;
    hpc_sparc processor();
    hpc_cm5_interface data_and_control();
    genvar bank;
    for (bank=0; bank<4; bank=bank+1) begin: banks
        hpc_cm5_vector unit_v();
        hpc_cm5_memory dram();
    end
endmodule

// One of the two local burst buffer drives in a Frontier node.
(* blackbox, rt_spec="hpc.frontier.nvme.v1" *) module hpc_frontier_nvme; endmodule

// Each pair of L3 groups shares one of the four configured NUMA domains.
(* rt_spec="hpc.frontier.epyc.v1" *)
module hpc_frontier_cpu;
    genvar i;
    for (i=0; i<8; i=i+1) begin: l3
        hpc_epyc_region cpus();
    end
endmodule

// Frontier records the 512 GB host capacity once for the entire node.
(* blackbox, rt_spec="hpc.frontier.ddr4.v1" *) module hpc_frontier_ddr4; endmodule

// LUMI-G Trento processor with eight groups sharing one L3 each.
(* rt_spec="hpc.lumig.trento.v1" *)
module hpc_lumig_cpu;
    genvar i;
    for (i=0; i<8; i=i+1) begin: l3
        hpc_epyc_region cpus();
    end
endmodule

// One 128 GiB share of LUMI-G host DDR4 memory per NUMA domain.
(* blackbox, rt_spec="hpc.lumig.ddr4.v1" *) module hpc_lumig_ddr4; endmodule

// One logical CPU group per L3. Core count belongs to the package.
(* blackbox, rt_spec="hpc.epyc.l3group.v1" *) module hpc_epyc_region; endmodule

// Shared MI250X and Slingshot inventory.
(* blackbox, rt_spec="hpc.mi250x.gcd.v1" *) module hpc_gcd; endmodule
// Logical 200 Gb/s endpoint. The owning node supplies any external connector.
(* blackbox, rt_spec="hpc.slingshot200.v1" *) module hpc_slingshot(inout wire p); endmodule

// Aurora processor, CPU memory tiers, GPU and interface.
(* blackbox, rt_spec="hpc.aurora.xeon9470c.v1" *) module hpc_9470c; endmodule
(* blackbox, rt_spec="hpc.aurora.ddr5.v1" *) module hpc_aurora_ddr5; endmodule
(* blackbox, rt_spec="hpc.aurora.hbm2e.v1" *) module hpc_aurora_hbm; endmodule

// One Intel Max 1550 package. Count its HBM once across both tiles.
(* rt_spec="hpc.aurora.max1550.v1" *)
module hpc_max1550;
    hpc_aurora_tile tile0(), tile1();
endmodule

// Stack visible as a subdevice or as a flat Level Zero device.
(* blackbox, rt_spec="hpc.aurora.tile.v1" *) module hpc_aurora_tile; endmodule

// One of the eight Slingshot endpoints on an Aurora compute blade.
(* blackbox, rt_spec="hpc.aurora.slingshot11.v1" *) module hpc_aurora_nic; endmodule

// El Capitan die types, shared HBM and interface.
(* blackbox, rt_spec="hpc.elcapitan.ccd.v1" *) module hpc_ccd; endmodule
(* blackbox, rt_spec="hpc.elcapitan.xcd.v1" *) module hpc_xcd; endmodule
(* blackbox, rt_spec="hpc.elcapitan.iod.v1" *) module hpc_iod; endmodule
(* blackbox, rt_spec="hpc.elcapitan.hbm3.v1" *) module hpc_elcapitan_hbm; endmodule
(* blackbox, rt_spec="hpc.elcapitan.slingshot.v1" *) module hpc_elcapitan_nic; endmodule

// Alps GH200 compute, networking and per-superchip host memory.
(* blackbox, rt_spec="hpc.alps.grace.v1" *) module hpc_grace; endmodule
(* blackbox, rt_spec="hpc.alps.hopper.v1" *) module hpc_hopper; endmodule
(* blackbox, rt_spec="hpc.alps.nic.v1" *) module hpc_alps_nic; endmodule
(* blackbox, rt_spec="hpc.alps.lpddr5x.v1" *) module hpc_alps_lpddr5x; endmodule

// Standard Summit compute, storage and memory.
(* blackbox, rt_spec="hpc.summit.nvme.v1" *) module hpc_summit_nvme; endmodule
(* blackbox, rt_spec="hpc.summit.power9.v1" *) module hpc_power9; endmodule
(* blackbox, rt_spec="hpc.summit.v100.v1" *) module hpc_v100; endmodule
(* blackbox, rt_spec="hpc.summit.ddr4.v1" *) module hpc_summit_ddr4; endmodule

// Jaguar XT5 CPU and memory.
(* blackbox, rt_spec="hpc.jaguar.opteron2435.v1" *) module hpc_istanbul; endmodule
(* blackbox, rt_spec="hpc.jaguar.dram.v1" *) module hpc_jaguar_dram; endmodule

// CM-5 processor, network interface, memory bank and vector unit.
(* blackbox, rt_spec="hpc.cm5.sparc.v1" *) module hpc_sparc; endmodule
(* blackbox, rt_spec="hpc.cm5.interface.v1" *) module hpc_cm5_interface; endmodule
(* blackbox, rt_spec="hpc.cm5.bank.v1" *) module hpc_cm5_memory; endmodule
(* blackbox, rt_spec="hpc.cm5.vector.v1" *) module hpc_cm5_vector; endmodule
