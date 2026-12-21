# NanoDC mixed-media bench cluster

Three compute trays share two independent UART data rails. Each tray has a
separate three-contact copper lead to each serial switch. An operator station
reaches the east and west recovery stations over USB through its own hub. The
USB management star has a separate reachability domain from both UART rails.

The topology uses illustrative bench devices and the UART protocol directly.
The copper serial connectors model TX, RX and ground. The example reuses the
illustrative USB hub and lead from [site-to-die](../site-to-die/recovery.json).
All inputs are kept beside the Verilog. Cable lengths are authored examples,
with no physical positions assigned.

Run from the repository root with the pinned Verilog toolchain available.

```sh
computwin build examples/designs/nanodc-mixed-media/design.v -o /tmp/mixed-media.graph
computwin validate /tmp/mixed-media.graph --checks graph.full_mesh_reachability,graph.fabric_only_reachability,graph.no_partitions
```

The full mesh report covers all three domains. Each data rail has three NICs,
and management has three USB endpoints. The fabric-only check evaluates the
two NIC domains and directs the USB check to full mesh. The partition report
should find three physical components aligned with the declared domains.

To exercise a management fault, copy the example directory under `/tmp` and
set `OPEN_USB` to `1` in that copy's `design.json`. Building the copy should
reject the design and name the east and operator USB terminals as unreachable.
