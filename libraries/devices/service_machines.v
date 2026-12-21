// Explicit configured service relations and conventional module composition.

// Source: examples/c-layout/machine.structure.yaml
(* blackbox, rt_spec="configured.c-layout-machine.component.cpu.v1" *) module rt_service_c_component_cpu(inout wire memory, inout wire io); endmodule

// Black-box leaf cell bound to spec `configured.c-layout-machine.component.memory.v1`.
// Ports: inout dram.
(* blackbox, rt_spec="configured.c-layout-machine.component.memory.v1" *) module rt_service_c_component_memory(inout wire dram); endmodule

// Black-box leaf cell bound to spec `configured.c-layout-machine.component.nic.v1`.
// Ports: inout pcie; inout fabric.
(* blackbox, rt_spec="configured.c-layout-machine.component.nic.v1" *) module rt_service_c_component_nic(inout wire pcie, inout wire fabric); endmodule

// Black-box leaf cell bound to spec `configured.c-layout-machine.stage.cpu_memory.v1`.
// Ports: inout a; inout b.
(* blackbox, rt_spec="configured.c-layout-machine.stage.cpu_memory.v1" *) module rt_service_c_stage_cpu_memory(inout wire a, inout wire b); endmodule

// Black-box leaf cell bound to spec `configured.c-layout-machine.stage.cpu_nic.v1`.
// Ports: inout a; inout b.
(* blackbox, rt_spec="configured.c-layout-machine.stage.cpu_nic.v1" *) module rt_service_c_stage_cpu_nic(inout wire a, inout wire b); endmodule

// Black-box leaf cell bound to spec
// `configured.c-layout-machine.stage.nic_forwarding.v1`. Ports: inout a; inout b.
(* blackbox, rt_spec="configured.c-layout-machine.stage.nic_forwarding.v1" *) module rt_service_c_stage_nic_forwarding(inout wire a, inout wire b); endmodule

// Composition bound to spec `configured.c-layout-machine.host.v1` instantiating
// rt_service_c_component_cpu, rt_service_c_component_memory,
// rt_service_c_component_nic, rt_service_c_stage_cpu_memory,
// rt_service_c_stage_cpu_nic, rt_service_c_stage_nic_forwarding. Ports: inout nic0.
(* rt_spec="configured.c-layout-machine.host.v1" *) module rt_service_c_host(inout wire nic0);
  wire w_cpu_memory;
  wire w_cpu_io;
  rt_service_c_component_cpu cpu(.memory(w_cpu_memory), .io(w_cpu_io));
  wire w_memory_dram;
  rt_service_c_component_memory memory(.dram(w_memory_dram));
  wire w_nic_pcie;
  rt_service_c_component_nic nic(.pcie(w_nic_pcie), .fabric(nic0));
  rt_service_c_stage_cpu_memory stage_cpu_memory(.a(w_cpu_memory),.b(w_memory_dram));
  rt_service_c_stage_cpu_nic stage_cpu_nic(.a(w_cpu_io),.b(w_nic_pcie));
  rt_service_c_stage_nic_forwarding stage_nic_forwarding(.a(w_nic_pcie),.b(nic0));
endmodule

// Composition bound to spec `configured.c-layout-machine.tray.v1` instantiating
// rt_service_c_host. Ports: inout nic0.
(* rt_spec="configured.c-layout-machine.tray.v1" *) module rt_service_c_tray(inout wire nic0);
  rt_service_c_host host(.nic0(nic0));
endmodule

// Composition bound to spec `configured.c-layout-machine.compute_rack.v1` instantiating
// rt_service_c_tray. Ports: inout nic0.
(* rt_spec="configured.c-layout-machine.compute_rack.v1" *) module rt_service_c_compute_rack(inout wire nic0);
  rt_service_c_tray machine(.nic0(nic0));
endmodule

// Black-box leaf cell bound to spec `configured.c-layout-machine.leaf.v1`. Ports:
// inout p0; inout p1.
(* blackbox, rt_spec="configured.c-layout-machine.leaf.v1" *) module rt_service_c_leaf(inout wire p0, inout wire p1); endmodule

// Composition bound to spec `configured.c-layout-machine.network_rack.v1` instantiating
// rt_service_c_leaf. Ports: inout p0; inout p1.
(* rt_spec="configured.c-layout-machine.network_rack.v1" *) module rt_service_c_network_rack(inout wire p0, inout wire p1);
  rt_service_c_leaf leaf(.p0(p0),.p1(p1));
endmodule

// Black-box leaf cell bound to spec `configured.c-layout-machine.fiber.v1`. Ports:
// inout a; inout b.
(* blackbox, rt_spec="configured.c-layout-machine.fiber.v1" *) module rt_service_c_fiber(inout wire a, inout wire b); endmodule

// Black-box leaf cell bound to spec `configured.c-layout-machine.fabric_transit.v1`.
// Ports: inout a; inout b.
(* blackbox, rt_spec="configured.c-layout-machine.fabric_transit.v1" *) module rt_service_c_transit(inout wire a, inout wire b); endmodule

// Composition bound to spec `configured.c-layout-machine.datacenter.v1` instantiating
// rt_service_c_compute_rack, rt_service_c_fiber, rt_service_c_network_rack,
// rt_service_c_transit. Ports: none.
(* rt_spec="configured.c-layout-machine.datacenter.v1" *) module rt_service_c_datacenter();
  wire n0,n1,p0,p1;
  rt_service_c_compute_rack A(.nic0(n0));
  rt_service_c_compute_rack B(.nic0(n1));
  rt_service_c_network_rack N(.p0(p0),.p1(p1));
  rt_service_c_fiber uplink_A(.a(n0),.b(p0));
  rt_service_c_fiber uplink_B(.a(n1),.b(p1));
  rt_service_c_transit leaf_forwarding(.a(p0),.b(p1));
endmodule

// Source: examples/simulation/hdd-stream.structure.yaml
(* blackbox, rt_spec="configured.hdd-stream.component.hdd.v1" *) module rt_service_hdd_component_hdd(inout wire media, inout wire sata); endmodule

// Black-box leaf cell bound to spec `configured.hdd-stream.component.controller.v1`.
// Ports: inout sata; inout pcie.
(* blackbox, rt_spec="configured.hdd-stream.component.controller.v1" *) module rt_service_hdd_component_controller(inout wire sata, inout wire pcie); endmodule

// Black-box leaf cell bound to spec `configured.hdd-stream.component.root.v1`. Ports:
// inout storage; inout bridge; inout memory.
(* blackbox, rt_spec="configured.hdd-stream.component.root.v1" *) module rt_service_hdd_component_root(inout wire storage, inout wire bridge, inout wire memory); endmodule

// Black-box leaf cell bound to spec `configured.hdd-stream.component.bridge.v1`. Ports:
// inout upstream; inout downstream.
(* blackbox, rt_spec="configured.hdd-stream.component.bridge.v1" *) module rt_service_hdd_component_bridge(inout wire upstream, inout wire downstream); endmodule

// Black-box leaf cell bound to spec
// `configured.hdd-stream.component.memory_controller.v1`. Ports: inout io; inout dram.
(* blackbox, rt_spec="configured.hdd-stream.component.memory_controller.v1" *) module rt_service_hdd_component_memory_controller(inout wire io, inout wire dram); endmodule

// Black-box leaf cell bound to spec `configured.hdd-stream.component.dram.v1`. Ports:
// inout bank.
(* blackbox, rt_spec="configured.hdd-stream.component.dram.v1" *) module rt_service_hdd_component_dram(inout wire bank); endmodule

// Black-box leaf cell bound to spec `configured.hdd-stream.component.nic.v1`. Ports:
// inout pcie; inout fabric.
(* blackbox, rt_spec="configured.hdd-stream.component.nic.v1" *) module rt_service_hdd_component_nic(inout wire pcie, inout wire fabric); endmodule

// Black-box leaf cell bound to spec `configured.hdd-stream.stage.disk_service.v1`.
// Ports: inout a; inout b.
(* blackbox, rt_spec="configured.hdd-stream.stage.disk_service.v1" *) module rt_service_hdd_stage_disk_service(inout wire a, inout wire b); endmodule

// Black-box leaf cell bound to spec `configured.hdd-stream.stage.sata.v1`. Ports:
// inout a; inout b.
(* blackbox, rt_spec="configured.hdd-stream.stage.sata.v1" *) module rt_service_hdd_stage_sata(inout wire a, inout wire b); endmodule

// Black-box leaf cell bound to spec `configured.hdd-stream.stage.controller.v1`. Ports:
// inout a; inout b.
(* blackbox, rt_spec="configured.hdd-stream.stage.controller.v1" *) module rt_service_hdd_stage_controller(inout wire a, inout wire b); endmodule

// Black-box leaf cell bound to spec `configured.hdd-stream.stage.storage_pcie.v1`.
// Ports: inout a; inout b.
(* blackbox, rt_spec="configured.hdd-stream.stage.storage_pcie.v1" *) module rt_service_hdd_stage_storage_pcie(inout wire a, inout wire b); endmodule

// Black-box leaf cell bound to spec `configured.hdd-stream.stage.root_storage.v1`.
// Ports: inout a; inout b.
(* blackbox, rt_spec="configured.hdd-stream.stage.root_storage.v1" *) module rt_service_hdd_stage_root_storage(inout wire a, inout wire b); endmodule

// Black-box leaf cell bound to spec `configured.hdd-stream.stage.host_memory.v1`.
// Ports: inout a; inout b.
(* blackbox, rt_spec="configured.hdd-stream.stage.host_memory.v1" *) module rt_service_hdd_stage_host_memory(inout wire a, inout wire b); endmodule

// Black-box leaf cell bound to spec `configured.hdd-stream.stage.memory_controller.v1`.
// Ports: inout a; inout b.
(* blackbox, rt_spec="configured.hdd-stream.stage.memory_controller.v1" *) module rt_service_hdd_stage_memory_controller(inout wire a, inout wire b); endmodule

// Black-box leaf cell bound to spec `configured.hdd-stream.stage.memory.v1`. Ports:
// inout a; inout b.
(* blackbox, rt_spec="configured.hdd-stream.stage.memory.v1" *) module rt_service_hdd_stage_memory(inout wire a, inout wire b); endmodule

// Black-box leaf cell bound to spec `configured.hdd-stream.stage.root_nic.v1`. Ports:
// inout a; inout b.
(* blackbox, rt_spec="configured.hdd-stream.stage.root_nic.v1" *) module rt_service_hdd_stage_root_nic(inout wire a, inout wire b); endmodule

// Black-box leaf cell bound to spec `configured.hdd-stream.stage.bridge_up.v1`. Ports:
// inout a; inout b.
(* blackbox, rt_spec="configured.hdd-stream.stage.bridge_up.v1" *) module rt_service_hdd_stage_bridge_up(inout wire a, inout wire b); endmodule

// Black-box leaf cell bound to spec `configured.hdd-stream.stage.bridge.v1`. Ports:
// inout a; inout b.
(* blackbox, rt_spec="configured.hdd-stream.stage.bridge.v1" *) module rt_service_hdd_stage_bridge(inout wire a, inout wire b); endmodule

// Black-box leaf cell bound to spec `configured.hdd-stream.stage.bridge_down.v1`.
// Ports: inout a; inout b.
(* blackbox, rt_spec="configured.hdd-stream.stage.bridge_down.v1" *) module rt_service_hdd_stage_bridge_down(inout wire a, inout wire b); endmodule

// Black-box leaf cell bound to spec `configured.hdd-stream.stage.nic.v1`. Ports:
// inout a; inout b.
(* blackbox, rt_spec="configured.hdd-stream.stage.nic.v1" *) module rt_service_hdd_stage_nic(inout wire a, inout wire b); endmodule

// Composition bound to spec `configured.hdd-stream.host.v1` instantiating
// rt_service_hdd_component_bridge, rt_service_hdd_component_controller,
// rt_service_hdd_component_dram, rt_service_hdd_component_hdd,
// rt_service_hdd_component_memory_controller, rt_service_hdd_component_nic,
// rt_service_hdd_component_root, rt_service_hdd_stage_bridge,
// rt_service_hdd_stage_bridge_down, rt_service_hdd_stage_bridge_up,
// rt_service_hdd_stage_controller, rt_service_hdd_stage_disk_service,
// rt_service_hdd_stage_host_memory, rt_service_hdd_stage_memory,
// rt_service_hdd_stage_memory_controller, rt_service_hdd_stage_nic,
// rt_service_hdd_stage_root_nic, rt_service_hdd_stage_root_storage,
// rt_service_hdd_stage_sata, rt_service_hdd_stage_storage_pcie. Ports: inout nic0.
(* rt_spec="configured.hdd-stream.host.v1" *) module rt_service_hdd_host(inout wire nic0);
  wire w_hdd_media;
  wire w_hdd_sata;
  rt_service_hdd_component_hdd hdd(.media(w_hdd_media), .sata(w_hdd_sata));
  wire w_controller_sata;
  wire w_controller_pcie;
  rt_service_hdd_component_controller controller(.sata(w_controller_sata), .pcie(w_controller_pcie));
  wire w_root_storage;
  wire w_root_bridge;
  wire w_root_memory;
  rt_service_hdd_component_root root(.storage(w_root_storage), .bridge(w_root_bridge), .memory(w_root_memory));
  wire w_bridge_upstream;
  wire w_bridge_downstream;
  rt_service_hdd_component_bridge bridge(.upstream(w_bridge_upstream), .downstream(w_bridge_downstream));
  wire w_memory_controller_io;
  wire w_memory_controller_dram;
  rt_service_hdd_component_memory_controller memory_controller(.io(w_memory_controller_io), .dram(w_memory_controller_dram));
  wire w_dram_bank;
  rt_service_hdd_component_dram dram(.bank(w_dram_bank));
  wire w_nic_pcie;
  rt_service_hdd_component_nic nic(.pcie(w_nic_pcie), .fabric(nic0));
  rt_service_hdd_stage_disk_service stage_disk_service(.a(w_hdd_media),.b(w_hdd_sata));
  rt_service_hdd_stage_sata stage_sata(.a(w_hdd_sata),.b(w_controller_sata));
  rt_service_hdd_stage_controller stage_controller(.a(w_controller_sata),.b(w_controller_pcie));
  rt_service_hdd_stage_storage_pcie stage_storage_pcie(.a(w_controller_pcie),.b(w_root_storage));
  rt_service_hdd_stage_root_storage stage_root_storage(.a(w_root_storage),.b(w_root_memory));
  rt_service_hdd_stage_host_memory stage_host_memory(.a(w_root_memory),.b(w_memory_controller_io));
  rt_service_hdd_stage_memory_controller stage_memory_controller(.a(w_memory_controller_io),.b(w_memory_controller_dram));
  rt_service_hdd_stage_memory stage_memory(.a(w_memory_controller_dram),.b(w_dram_bank));
  rt_service_hdd_stage_root_nic stage_root_nic(.a(w_root_memory),.b(w_root_bridge));
  rt_service_hdd_stage_bridge_up stage_bridge_up(.a(w_root_bridge),.b(w_bridge_upstream));
  rt_service_hdd_stage_bridge stage_bridge(.a(w_bridge_upstream),.b(w_bridge_downstream));
  rt_service_hdd_stage_bridge_down stage_bridge_down(.a(w_bridge_downstream),.b(w_nic_pcie));
  rt_service_hdd_stage_nic stage_nic(.a(w_nic_pcie),.b(nic0));
endmodule

// Composition bound to spec `configured.hdd-stream.tray.v1` instantiating
// rt_service_hdd_host. Ports: inout nic0.
(* rt_spec="configured.hdd-stream.tray.v1" *) module rt_service_hdd_tray(inout wire nic0);
  rt_service_hdd_host host(.nic0(nic0));
endmodule

// Composition bound to spec `configured.hdd-stream.compute_rack.v1` instantiating
// rt_service_hdd_tray. Ports: inout nic0.
(* rt_spec="configured.hdd-stream.compute_rack.v1" *) module rt_service_hdd_compute_rack(inout wire nic0);
  rt_service_hdd_tray machine(.nic0(nic0));
endmodule

// Black-box leaf cell bound to spec `configured.hdd-stream.leaf.v1`. Ports: inout p0;
// inout p1.
(* blackbox, rt_spec="configured.hdd-stream.leaf.v1" *) module rt_service_hdd_leaf(inout wire p0, inout wire p1); endmodule

// Composition bound to spec `configured.hdd-stream.network_rack.v1` instantiating
// rt_service_hdd_leaf. Ports: inout p0; inout p1.
(* rt_spec="configured.hdd-stream.network_rack.v1" *) module rt_service_hdd_network_rack(inout wire p0, inout wire p1);
  rt_service_hdd_leaf leaf(.p0(p0),.p1(p1));
endmodule

// Black-box leaf cell bound to spec `configured.hdd-stream.fiber.v1`. Ports: inout a;
// inout b.
(* blackbox, rt_spec="configured.hdd-stream.fiber.v1" *) module rt_service_hdd_fiber(inout wire a, inout wire b); endmodule

// Black-box leaf cell bound to spec `configured.hdd-stream.fabric_transit.v1`. Ports:
// inout a; inout b.
(* blackbox, rt_spec="configured.hdd-stream.fabric_transit.v1" *) module rt_service_hdd_transit(inout wire a, inout wire b); endmodule

// Composition bound to spec `configured.hdd-stream.datacenter.v1` instantiating
// rt_service_hdd_compute_rack, rt_service_hdd_fiber, rt_service_hdd_network_rack,
// rt_service_hdd_transit. Ports: none.
(* rt_spec="configured.hdd-stream.datacenter.v1" *) module rt_service_hdd_datacenter();
  wire n0,n1,p0,p1;
  rt_service_hdd_compute_rack A(.nic0(n0));
  rt_service_hdd_compute_rack B(.nic0(n1));
  rt_service_hdd_network_rack N(.p0(p0),.p1(p1));
  rt_service_hdd_fiber uplink_A(.a(n0),.b(p0));
  rt_service_hdd_fiber uplink_B(.a(n1),.b(p1));
  rt_service_hdd_transit leaf_forwarding(.a(p0),.b(p1));
endmodule
