// Two instances of one fixed manufactured MPO8 cycle part.
// Reverse the second complete attachment; never override its manufacturing map.
module design;
 wire [3:0] a0, a1, b0, b1;
 wire host_a, leaf_a, host_b, leaf_b;
 binary_shuffle_leaf left(.f0(a0),.f1(a1),.uplink(leaf_a));
 binary_shuffle_leaf right(.f0(b0),.f1(b1),.uplink(leaf_b));
 binary_shuffle_part z_forward(.zeta(a0),.alpha(b0));
 binary_shuffle_part a_reverse(.zeta(b1),.alpha(a1));
 binary_shuffle_server server_a(.uplink(host_a));
 binary_shuffle_server server_b(.uplink(host_b));
 binary_shuffle_patch access_a(.a(host_a),.b(leaf_a));
 binary_shuffle_patch access_b(.a(host_b),.b(leaf_b));
endmodule
