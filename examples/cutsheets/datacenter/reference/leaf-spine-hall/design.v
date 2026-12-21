// Reference model of the leaf-spine hall sample cut sheet (RT-ARCH-813): eight dual-homed hosts, four
// NVIDIA SN5600 leaves and two SN5600 spines. It is the truth the sample sheets are cut from
// (examples/cutsheets/datacenter/generate.py); it is not a design to extend.
//
// Host h has two links, nic0 to leaf h/2 and nic1 to leaf (h/2+2)%4, so a leaf serves four hosts on
// its terminals 0-3 (swp1s0, swp1s1, swp2s0, swp2s1). Leaf l reaches spine s over two links on its
// terminals 64+2s and 65+2s (cage 33 for spine 0, cage 34 for spine 1); spine s terminal 2l+j (cage
// l+1) takes leaf l's link j.
(* rt_spec="configured.hardware.rack.ethernet.node0.2.v1" *) module host_rack(inout wire [1:0] p);
  rt_hardware_host_sn5600 node0(.p(p));
endmodule
(* rt_spec="configured.hardware.rack.ethernet.leaf.128.v1" *) module leaf_rack(inout wire [127:0] p);
  rt_nvidia_sn5600_leaf leaf(.p(p));
endmodule
(* rt_spec="configured.hardware.rack.ethernet.spine.128.v1" *) module spine_rack(inout wire [127:0] p);
  rt_nvidia_sn5600_spine spine(.p(p));
endmodule
(* rt_spec="configured.hardware.row.v1" *) module compute_row(inout wire [15:0] host, inout wire [511:0] leaf);
  genvar i;
  generate
    for (i = 0; i < 8; i = i + 1) begin : host_racks
      host_rack RACK(.p(host[2*i +: 2]));
    end
    for (i = 0; i < 4; i = i + 1) begin : leaf_racks
      leaf_rack RACK(.p(leaf[128*i +: 128]));
    end
  endgenerate
endmodule
(* rt_spec="configured.hardware.row.v1" *) module spine_row(inout wire [255:0] p);
  genvar i;
  generate
    for (i = 0; i < 2; i = i + 1) begin : spine_racks
      spine_rack RACK(.p(p[128*i +: 128]));
    end
  endgenerate
endmodule
(* rt_spec="configured.hardware.hall.v1" *) module hall(inout wire [15:0] host, inout wire [511:0] leaf, inout wire [255:0] spine);
  compute_row ROW_0(.host(host), .leaf(leaf));
  spine_row SPINE_ROW(.p(spine));
endmodule
(* rt_spec="configured.hardware.datacenter.v1" *) module datacenter(inout wire [15:0] host, inout wire [511:0] leaf, inout wire [255:0] spine);
  hall HALL(.host(host), .leaf(leaf), .spine(spine));
endmodule

module design;
  wire [15:0] host;
  wire [511:0] leaf;
  wire [255:0] spine;
  datacenter DC(.host(host), .leaf(leaf), .spine(spine));
  genvar h, k, l, s, j;
  generate
    for (h = 0; h < 8; h = h + 1) begin : host_links
      for (k = 0; k < 2; k = k + 1) begin : nic
        rt_hardware_fiber_ethernet #(.LENGTH_MM(7000 + 500 * (h % 2))) cable(
          .a(host[2*h + k]),
          .b(leaf[128*((h/2 + 2*k) % 4) + 2*k + (h % 2)]));
      end
    end
    for (l = 0; l < 4; l = l + 1) begin : leaf_uplinks
      for (s = 0; s < 2; s = s + 1) begin : to_spine
        for (j = 0; j < 2; j = j + 1) begin : lane
          rt_hardware_fiber_ethernet #(.LENGTH_MM(12000 + 1000 * s)) cable(
            .a(leaf[128*l + 64 + 2*s + j]),
            .b(spine[128*s + 2*l + j]));
        end
      end
    end
  endgenerate
endmodule
