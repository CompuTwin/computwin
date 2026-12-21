// Exact DCS-7060X6-64PE-F identity with explicitly configured 2x400G optical faces.
(* rt_spec="configured.hardware.rack.ethernet.node0.2.v1" *) module host_rack(inout wire [1:0] p);
  rt_hardware_host_ethernet node0(.p(p));
endmodule
(* rt_spec="configured.hardware.rack.ethernet.leaf.128.v1" *) module leaf_rack(inout wire [127:0] p);
  rt_arista_7060x6_64pe_leaf leaf(.p(p));
endmodule
(* rt_spec="configured.hardware.rack.ethernet.spine.128.v1" *) module spine_rack(inout wire [127:0] p);
  rt_arista_7060x6_64pe_spine spine(.p(p));
endmodule
(* rt_spec="configured.hardware.row.v1" *) module compute_row(inout wire [1:0] host, inout wire [127:0] leaf);
  host_rack RACK_0(.p(host));
  leaf_rack LEAF_RACK_0(.p(leaf));
endmodule
(* rt_spec="configured.hardware.row.v1" *) module spine_row(inout wire [127:0] p);
  spine_rack SPINE_RACK_0(.p(p));
endmodule
(* rt_spec="configured.hardware.hall.v1" *) module hall(inout wire [1:0] host, inout wire [127:0] leaf,spine);
  compute_row ROW_0(.host(host),.leaf(leaf));
  spine_row SPINE_ROW(.p(spine));
endmodule
(* rt_spec="configured.hardware.datacenter.v1" *) module datacenter(inout wire [1:0] host, inout wire [127:0] leaf,spine);
  hall HALL(.host(host),.leaf(leaf),.spine(spine));
endmodule
module design;
  wire [1:0] host;
  wire [127:0] leaf,spine;
  datacenter DC(.host(host),.leaf(leaf),.spine(spine));
  rt_product_reference_wiring #(.INFINIBAND(0)) wiring(.host(host),.leaf(leaf[3:0]),.spine(spine[1:0]));
endmodule
