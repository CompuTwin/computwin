// Configured translation of the NVIDIA NVL72 AI Factory GB300 reference-derived
// intents. Inventory, face geometry and lengths are source-configured facts, not
// an NVIDIA-certified deployment. OOB switches and power shelves named by the
// original elevation are not part of its expanded model and are not added here.
// RT-ARCH-119: GPU packages and NVSwitch ASICs are the vendor-sourced
// rt_gb300_gpu / rt_gb300_nvswitch leaves of nvidia_nvl72.v
// (specifications/nvidia/nvl72.json, NVLink fifth generation).
(* blackbox, rt_spec="nvidia_gb300_factory.nvlink_incidence.v1" *) module rt_gb300_factory_incidence(inout wire a,b); endmodule
(* blackbox, rt_spec="nvidia_gb300_factory.fiber.v1" *) module rt_gb300_factory_fiber #(parameter LENGTH_MM=1000)(inout wire a,b); endmodule
(* blackbox, rt_spec="nvidia_gb300_factory.leaf.v1" *) module rt_gb300_factory_leaf(inout wire [127:0] p); endmodule
(* blackbox, rt_spec=DOWN==96 ? "nvidia_gb300_factory.spine96.v1" : "nvidia_gb300_factory.spine72.v1" *)
module rt_gb300_factory_spine #(parameter DOWN=72)(inout wire [127:0] p); endmodule

// Four GPU owners with eighteen NVLink terminals each; eight MPO12 faces on four
// configured twin-face 800G cages.
(* rt_spec="nvidia_gb300_factory.computer.v1" *)
module rt_gb300_factory_computer(inout wire [7:0] uplink,inout wire [71:0] nvlink);
    genvar g;
    for(g=0;g<4;g=g+1) begin:gpus rt_gb300_gpu chip(.nvlink(nvlink[g*18+:18])); end
endmodule

// One NVLink switch tray: two typed GB300 NVSwitch ASICs (nine trays, two ASICs
// per tray, one link from every GPU to every ASIC: NVIDIA NVL72 AI Factory RA).
// Configured terminal map, not vendor connector wiring: tray terminal 2j+a, which
// the original assigns to rack GPU ordinal j and incidence lane a, is ASIC a port j.
(* rt_spec="nvidia_gb300_factory.nvswitch.v1" *)
module rt_gb300_factory_nvswitch(inout wire [143:0] p);
    genvar a,j;
    for(a=0;a<2;a=a+1) begin:asics
        wire [71:0] nvlink;
        for(j=0;j<72;j=j+1) begin:ports assign nvlink[j]=p[j*2+a]; end
        rt_gb300_nvswitch chip(.nvlink(nvlink));
    end
endmodule

// Eighteen compute trays (eight below and ten above the switch trays) and nine
// NVLink switch trays. Each GPU link ordinal s*2+lane joins tray s at GPU-pair
// terminal G*2+lane, preserving the original two incidences per GPU/tray pair.
(* rt_spec="nvidia_gb300_factory.compute_rack.v1" *)
module rt_gb300_factory_compute_rack(inout wire [143:0] fabric);
    wire [5183:0] gpu_links;
    wire [1295:0] tray_ports;
    genvar c,s,g,k;
    for(c=0;c<18;c=c+1) begin:computers
        rt_gb300_factory_computer unit(.uplink(fabric[c*8+:8]),.nvlink(gpu_links[c*72+:72]));
    end
    for(s=0;s<9;s=s+1) begin:trays rt_gb300_factory_nvswitch unit(.p(tray_ports[s*144+:144])); end
    for(g=0;g<72;g=g+1) begin:gpu_owners
        for(k=0;k<18;k=k+1) begin:links
            rt_gb300_factory_incidence link(.a(gpu_links[g*18+k]),.b(tray_ports[(k/2)*144+g*2+k%2]));
        end
    end
endmodule

// Composition instantiating rt_gb300_factory_leaf. Ports: inout [LEAVES*72-1:0] p.
// Parameters: LEAVES=4. Invalid parameters elaborate
// rt_error_gb300_factory_leaf_rack_population.
(* rt_spec=LEAVES==4 ? "nvidia_gb300_factory.leaf_rack4.v1" : LEAVES==8 ? "nvidia_gb300_factory.leaf_rack8.v1" : "nvidia_gb300_factory.leaf_rack16.v1" *)
module rt_gb300_factory_leaf_rack #(parameter LEAVES=4)(inout wire [LEAVES*72-1:0] p);
    if(LEAVES!=4 && LEAVES!=8 && LEAVES!=16) begin:invalid_leaf_rack
        rt_error_gb300_factory_leaf_rack_population fail();
    end
    genvar l;
    for(l=0;l<LEAVES;l=l+1) begin:leaves
        wire [55:0] vacant;
        rt_gb300_factory_leaf unit(.p({vacant,p[l*72+:72]}));
    end
endmodule

// Composition instantiating rt_gb300_factory_spine. Ports: inout [SPINES*DOWN-1:0] p.
// Parameters: SPINES=2, DOWN=72. Invalid parameters elaborate
// rt_error_gb300_factory_spine_rack_population.
(* rt_spec=SPINES==2 ? "nvidia_gb300_factory.spine_rack2.v1" : SPINES==4 ? "nvidia_gb300_factory.spine_rack4.v1" : "nvidia_gb300_factory.spine_rack6.v1" *)
module rt_gb300_factory_spine_rack #(parameter SPINES=2, DOWN=72)(inout wire [SPINES*DOWN-1:0] p);
    if(!((SPINES==2 && DOWN==72) || (SPINES==4 && DOWN==72) || (SPINES==6 && DOWN==96))) begin:invalid_spine_rack
        rt_error_gb300_factory_spine_rack_population fail();
    end
    genvar s;
    for(s=0;s<SPINES;s=s+1) begin:spines
        wire [127-DOWN:0] vacant;
        rt_gb300_factory_spine #(.DOWN(DOWN)) unit(.p({vacant,p[s*DOWN+:DOWN]}));
    end
endmodule
