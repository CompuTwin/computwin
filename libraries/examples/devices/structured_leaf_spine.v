// Family: devices/structured_leaf_spine.v
// Supported dimensions: fixed interfaces from
// specifications/configured/structured-leaf-spine.json. Edge/pod/enterprise
// MMR frames have 6/36/12 positions and row frames have 6/18/6 positions;
// HDA frames contain one MMR panel and two row panels. No free parameters.
module rt_example_devices_structured_leaf_spine;
    rt_sls_edge_mmr_frame edge_mmr();
    rt_sls_edge_hda_frame edge_hda();
    rt_sls_edge_eda_frame edge_eda();
    rt_sls_pod_mmr_frame pod_mmr();
    rt_sls_pod_hda_frame pod_hda();
    rt_sls_pod_eda_frame pod_eda();
    rt_sls_ent_mmr_frame enterprise_mmr();
    rt_sls_ent_hda_frame enterprise_hda();
    rt_sls_ent_eda_frame enterprise_eda();
endmodule
