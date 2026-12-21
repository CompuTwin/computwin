// An illustrative bench cluster: two independent UART data switches and one USB
// management star. A compute tray has one UART on each data rail.
(* blackbox, rt_spec = "nanodc-mixed-media.compute-tray.v1" *)
module nm_node(inout wire uart_a, uart_b); endmodule

(* blackbox, rt_spec = "nanodc-mixed-media.serial-switch.v1" *)
module nm_data_switch(inout wire [2:0] down); endmodule

(* blackbox, rt_spec = "nanodc-mixed-media.uart-lead.v1" *)
module nm_uart_lead #(parameter LENGTH_MM = 300)(inout wire a, b); endmodule

(* blackbox, rt_spec = "site-to-die.usb-hub.v1" *)
module nm_usb_hub(inout wire [3:0] usb); endmodule

(* rt_spec = "site-to-die.mgmt.v1" *)
module nm_management_station(inout wire [3:0] usb);
    nm_usb_hub hub(.usb(usb));
endmodule

(* blackbox, rt_spec = "nanodc-mixed-media.recovery-station.v1" *)
module nm_recovery_station(inout wire usb); endmodule

(* blackbox, rt_spec = "site-to-die.usb-cable.v1" *)
module nm_usb_lead #(parameter LENGTH_MM = 600)(inout wire a, b); endmodule

(* rt_spec = "nanodc-mixed-media.bench-rack.v1" *)
module nm_data_rack;
    wire [2:0] down_a, down_b;
    nm_data_switch rail_a(.down(down_a));
    nm_data_switch rail_b(.down(down_b));
    genvar i;
    generate for (i = 0; i < 3; i = i + 1) begin : trays
        wire a, b;
        nm_node node(.uart_a(a), .uart_b(b));
        nm_uart_lead #(.LENGTH_MM(300)) data_a(.a(a), .b(down_a[i]));
        nm_uart_lead #(.LENGTH_MM(300)) data_b(.a(b), .b(down_b[i]));
    end endgenerate
endmodule

(* rt_spec = "nanodc-mixed-media.row.v1" *)
module nm_row;
    nm_data_rack rack();
endmodule

(* rt_spec = "nanodc-mixed-media.hall.v1" *)
module nm_hall #(parameter OPEN_USB = 0);
    wire [3:0] operator_usb;
    wire west_usb, east_usb;
    nm_row data();
    nm_management_station operator_station(.usb(operator_usb));
    nm_recovery_station west_station(.usb(west_usb));
    nm_recovery_station east_station(.usb(east_usb));
    nm_usb_lead #(.LENGTH_MM(600)) west_link(.a(operator_usb[0]), .b(west_usb));
    generate if (!OPEN_USB) begin : east_route
        nm_usb_lead #(.LENGTH_MM(900)) east_link(.a(operator_usb[1]), .b(east_usb));
    end endgenerate
endmodule

(* rt_spec = "nanodc-mixed-media.site.v1" *)
module nm_site #(parameter OPEN_USB = 0);
    nm_hall #(.OPEN_USB(OPEN_USB)) bench();
endmodule

module design #(parameter OPEN_USB = 0);
    nm_site #(.OPEN_USB(OPEN_USB)) lab();
endmodule
