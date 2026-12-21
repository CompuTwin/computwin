// Family: topologies/nvidia_nvl72_logical.v
// Supported dimensions: PRODUCT is exactly 200 (GB200 trays) or 300 (GB300
// trays), otherwise rt_error_nvl72_product_must_be_200_or_300. The rack is fixed
// at 18 compute trays, 9 switch trays and 72 x 18 GPU/ASIC incidences.
module rt_example_topologies_nvidia_nvl72_logical;
    rt_nvl72_logical_rack #(.PRODUCT(300)) rack();
endmodule
