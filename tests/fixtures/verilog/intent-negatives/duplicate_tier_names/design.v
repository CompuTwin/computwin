// Exact invalid configuration from examples/customer-evals/validation_failures/duplicate_tier_names.intent.yaml.
module design #(parameter signed [63:0] LEAVES=4, parameter signed [63:0] SPINES=2, parameter signed [63:0] LEAF_PORTS=32, parameter signed [63:0] SPINE_PORTS=64, parameter signed [63:0] ENDPOINTS=16, parameter LEAF_ID="leaf", parameter SPINE_ID="leaf", parameter signed [63:0] OVERSUB_NUM=1, parameter signed [63:0] OVERSUB_DEN=1);
    negative_two_tier #(.LEAVES(LEAVES), .SPINES(SPINES), .LEAF_PORTS(LEAF_PORTS), .SPINE_PORTS(SPINE_PORTS), .ENDPOINTS(ENDPOINTS), .LEAF_ID(LEAF_ID), .SPINE_ID(SPINE_ID), .OVERSUB_NUM(OVERSUB_NUM), .OVERSUB_DEN(OVERSUB_DEN)) topology();
endmodule
