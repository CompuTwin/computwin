// Current native successors. Counts are independent configured population
// expectations, not inferred from a run or claims of observed hardware.
export const nativeScenarios = Object.freeze({
  "dual-epyc-9654-nps4": { id: "dual-epyc-9654-nps4", design: "numa", target: "host",
    expected: { sockets: 2, domains: 8, cpu_groups: 8, memory_groups: 8, unassigned_nics: 1 } },
  "gb200-nvl72-single-rack": { id: "gb200-nvl72-single-rack", design: "nvl72-one-rack",
    target: "DC/HALL/ROW_0/RACK_0/gb200_tray_s0_0",
    expected: { compute_racks: 1, compute_trays: 18, nvswitch_trays: 9, gpus: 72,
      gpus_per_compute_tray: 4, nics_per_compute_tray: 4, fabric_planes: 4 } },
  "datacenter-200mw": { id: "datacenter-200mw", design: "datacenter",
    target: "DC/HALL/compute_budget/rows[0]/row/computes[0]/unit/computers[0]/unit",
    expected: { compute_racks: 181, compute_nodes: 1448, modeled_gpus: 11584,
      configured_endpoint_power_kw: 199100, endpoint_power_budget_kw: 200000 } },
});
