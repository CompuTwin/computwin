// Parts of the 2 GW striped-row fixture (RT-ARCH-814 step 4b.3i). Every network face is a 4-lane
// MPO12 face of 100G lanes; a bit f*4+y of a port is lane y of face f. A computer's 800G NIC is one
// OSFP cage of two faces (two 400G breakouts), a switch port is one cage of two faces.
// Source-configured 72-GPU racks: NVLink mechanics unknown.
(* blackbox, rt_spec="hyperscale.gpu.v1" *) module hs_gpu(inout wire [17:0] nvlink); endmodule
(* blackbox, rt_spec="hyperscale.asic.v1" *) module hs_asic(inout wire [71:0] nvlink); endmodule
(* blackbox, rt_spec="hyperscale.incidence.v1" *) module hs_incidence(inout wire a,b); endmodule
// A leaf switch (the library's 64-port 800G entry): DOWN_FACES down faces then UP_FACES up faces, two
// to a cage in that order (so the last down face and the first up face share a cage when DOWN_FACES
// is odd). Single plane, exactly 1:1 when DOWN_FACES = UP_FACES.
(* blackbox, rt_spec="hyperscale.leaf.v1" *)
module hs_leaf #(parameter DOWN_FACES=45, UP_FACES=45)(inout wire [DOWN_FACES*4-1:0] down, inout wire [UP_FACES*4-1:0] up); endmodule
// A spine switch (the same 64-port 800G entry): PORTS cages of two faces each, at most 64.
(* blackbox, rt_spec="hyperscale.spine.v1" *)
module hs_spine #(parameter PORTS=64)(inout wire [PORTS*8-1:0] p); endmodule
// One 4-lane MPO12 type A single-mode cable: a trunk connector, a patch cord, a row-end trunk.
(* blackbox, rt_spec="hyperscale.lane_cable.v1" *)
module hs_lane_cable #(parameter LENGTH_MM=1500)(inout wire [3:0] a,b); endmodule
// The 4 x 4 lane shuffle module of a leaf panel: lane y of front face i leaves on back face
// (i+y) mod 4, position i.
(* blackbox, rt_spec="hyperscale.shuffle4.v1" *)
module hs_shuffle(inout wire [15:0] front,back); endmodule
// The row-end shuffle part: 2 front and 2 back faces; lane y of front face i leaves on back face
// (i+y) mod 2 at position 2i + y div 2 (mapping [0,4,1,5,6,2,7,3]).
(* blackbox, rt_spec="hyperscale.shuffle2.v1" *)
module hs_shuffle2(inout wire [7:0] front,back); endmodule
// A spine patch frame, F four-lane positions, one mated pair, position f to position f. A frame is
// a manufactured size: the enumerated sizes are 2, 4, 8, 16, 32, 64 and 128 (a position count
// cannot follow a parameter in a specification); the design picks the smallest that holds the faces
// in use and the unused positions stay open.
(* rt_spec=F==2 ? "hyperscale.frame2.v1" : F==4 ? "hyperscale.frame4.v1" : F==8 ? "hyperscale.frame8.v1" : F==16 ? "hyperscale.frame16.v1" : F==32 ? "hyperscale.frame32.v1" : F==64 ? "hyperscale.frame64.v1" : "hyperscale.frame128.v1" *)
module hs_frame #(parameter F=2)(inout wire [F*4-1:0] front,back); endmodule

// A GB200-style node: 4 GPUs, NVLink to the rack's switch trays, and four 800G NICs. NIC k is faces
// 2k (breakout 0) and 2k+1 (breakout 1): nic[f*4+y] is lane y of face f.
// PHASE = (2 (rack mod 2) + node) mod 4 is the node's rear position mod 4 on its panel module, the
// shuffle in face of its connectors: lane y of face f is in plane 4 f + (PHASE + y) mod 4. The
// module does not use it; it makes a node's plane membership a property of its term (four terms),
// which the composition of a hall from its blocks requires.
(* rt_spec="hyperscale.computer.v1" *)
module hs_computer #(parameter PHASE=0)(inout wire [31:0] nic, inout wire [71:0] nvlink);
    genvar g;
    generate for(g=0;g<4;g=g+1) begin:gpus
        hs_gpu chip(.nvlink(nvlink[g*18+:18]));
    end endgenerate
endmodule
(* rt_spec="hyperscale.switch_tray.v1" *)
module hs_switch_tray(inout wire [143:0] nvlink);
    genvar a,g;
    generate for(a=0;a<2;a=a+1) begin:asics
        wire [71:0] ports;
        for(g=0;g<72;g=g+1) begin:terminals assign ports[g]=nvlink[2*g+a]; end
        hs_asic chip(.nvlink(ports));
    end endgenerate
endmodule
