// Two XIAO boards on a carrier, each with an independent host UART.
module design;
    cluster_carrier carrier();
endmodule

(* rt_spec="xiao-uart-cluster.carrier.v1" *)
module cluster_carrier;
    wire [1:0] host_tx, host_rx, node_tx, node_rx, node_gnd;
    wire host_gnd;
    wire [2:0] ground_branch;
    cluster_host host(.tx(host_tx), .rx(host_rx), .gnd(host_gnd));
    cluster_ground ground(.t(ground_branch));
    cluster_copper host_return(.a(host_gnd), .b(ground_branch[2]));

    genvar i;
    for (i = 0; i < 2; i = i + 1) begin : sockets
        cluster_xiao node(.D6(node_tx[i]), .D7(node_rx[i]), .GND(node_gnd[i]));
        cluster_uart_copper rx_trace(.a(host_tx[i]), .b(node_rx[i]));
        cluster_uart_copper tx_trace(.a(node_tx[i]), .b(host_rx[i]));
        cluster_copper ground_trace(.a(node_gnd[i]), .b(ground_branch[i]));
    end
endmodule

(* blackbox, rt_spec="xiao-uart-cluster.xiao-esp32s3-uart.v1" *)
module cluster_xiao(inout wire D6, D7, GND); endmodule

(* blackbox, rt_spec="xiao-uart-cluster.host.v1" *)
module cluster_host(inout wire [1:0] tx, rx, inout wire gnd); endmodule

(* blackbox, rt_spec="xiao-uart-cluster.ground.v1" *)
module cluster_ground(inout wire [2:0] t); endmodule

(* blackbox, rt_spec="xiao-uart-cluster.copper.v1" *)
module cluster_copper(inout wire a, b); endmodule

(* blackbox, rt_spec="xiao-uart-cluster.uart-copper.v1" *)
module cluster_uart_copper(inout wire a, b); endmodule
