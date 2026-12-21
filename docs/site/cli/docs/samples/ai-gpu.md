# GPU inventory and internal connections

Use `examples/designs/rack-to-chip` to inspect accelerator inventory without
assuming a vendor architecture. Its default eight computers include four
GPU-equipped computers with two GPU packages each. The socket hierarchy places
a GPU behind the modeled PCIe switch when that socket's GPU parameter is enabled.

The shared illustrative specification leaves GPU capacity and internal
population unknown. It also leaves DRAM-package capacity unknown. Do not derive
these from a device name or substitute a current vendor product's values.

For a real deployment, bind wrappers to specifications backed by exact vendor
sources, recording revision, URL and retrieval date. Model only documented
interfaces and facts. Distinguish external fabric connections from internal
accelerator and memory connections when analyzing failures or exporting cables.

Follow the [rack walkthrough](../learning/getting-started.md#follow-the-rack-down-to-its-chips)
and inspect the complete system model before drawing hardware conclusions.
