// Reusable two-face host/leaf and leaf/spine physical wiring.
// Widths count configured optical attachments; they are not electrical lanes.
module rt_product_reference_wiring #(parameter INFINIBAND=0)(
  inout wire [1:0] host, inout wire [3:0] leaf, inout wire [1:0] spine
);
  genvar i;
  for(i=0;i<2;i=i+1) begin: faces
    if(INFINIBAND) begin: ib
      rt_hardware_fiber_infiniband #(.LENGTH_MM(2000)) host_link(.a(host[i]),.b(leaf[i]));
      rt_hardware_fiber_infiniband #(.LENGTH_MM(8000)) spine_link(.a(leaf[i+2]),.b(spine[i]));
    end else begin: eth
      rt_hardware_fiber_ethernet #(.LENGTH_MM(2000)) host_link(.a(host[i]),.b(leaf[i]));
      rt_hardware_fiber_ethernet #(.LENGTH_MM(8000)) spine_link(.a(leaf[i+2]),.b(spine[i]));
    end
  end
endmodule
