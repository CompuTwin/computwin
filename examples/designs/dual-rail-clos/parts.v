// Parts shared by both switch variants (devices.v: Cmod A7, devices-pico.v:
// dual Pico 2), bound to specifications.json.

// Compute tray: one Seeed XIAO ESP32S3 with one UART into each plane.
(* blackbox, rt_spec="parallac.xiao-esp32s3.v1" *)
module px_xiao(inout wire uart_a, uart_b); endmodule

// Management host: one USB-UART adapter per plane.
(* blackbox, rt_spec="parallac.management-host.v1" *)
module px_management_host(inout wire uart_a, uart_b); endmodule

// Compute tray to switch tray, inside a leaf rack.
(* blackbox, rt_spec="parallac.tray-lead.v1" *)
module px_tray_lead #(parameter LENGTH_MM=200)(inout wire a, b); endmodule

// Management USB-UART lead.
(* blackbox, rt_spec="parallac.usb-uart-cable.v1" *)
module px_usb_uart_cable #(parameter LENGTH_MM=1000)(inout wire a, b); endmodule
