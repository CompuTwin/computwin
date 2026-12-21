// Family: topologies/nvidia_gb200_nvl72_pod.v
// Supported dimensions: fixed eight-compute-rack, two-tier-0-rack pod with
// four CLOS planes. The datacenter wrappers select the original or Aria
// configured source in specifications/configured/gb200-nvl72-pod.json and
// gb200-nvl72-aria-pod.json. The Aria wrapper authors no NVLink domain.
module rt_example_topologies_nvidia_gb200_nvl72_pod;
    rt_gb200p_datacenter original_pod();
    rt_gb200p_aria_datacenter aria_pod();
endmodule
