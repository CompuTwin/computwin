# AWS Trainium3 UltraServer generations

Select `GEN=2` (default) or `GEN=1` in [design.json](design.json).
When [building a temporary variant](../../showcase/README.md#compare-variants-without-editing-the-design),
preserve the paths to the shared adapter and cable specifications.
Both generations contain Trainium3 devices. The scale-up topology changes
along with the number of devices per host. Each package is a network
endpoint with eight physical NeuronCore-v4 compute cores, 16 collective
communication cores and 144 GiB of device memory. Logical NeuronCore
configuration can group physical cores.

| Property | Gen1 | Gen2 |
| --- | ---: | ---: |
| Racks × servers × chips | 2 × 2 × 16 | 2 × 18 × 4 |
| Chips / physical compute cores | 64 / 512 | 144 / 1,152 |
| Total device memory | 9,216 GiB | 20,736 GiB |
| Host vCPUs / memory | 768 / 8,192 GiB | 3,456 / 27,648 GiB |
| Server fabric | 32 direct pairs | 36 radix-4 switches |
| Rack fabric | 2 radix-32 switches | 4 radix-36 switches |
| Cross-rack pairs | 32 | 72 |
| EFA bandwidth across the system | 12,800 Gb/s | 57,600 Gb/s |

```sh
g=/tmp/trn3.graph
computwin build examples/designs/trainium3-ultraserver/design.v -o "$g"
computwin target brief "$g" --json
computwin reach "$g" 'left/servers[0]/host/chips[0]/node/local' \
    'right/servers[0]/host/chips[0]/node/local'
computwin reach "$g" 'left/servers[0]/host/chips[0]/node/local' \
    'right/servers[17]/host/chips[3]/node/local'
```

Within either rack the server index starts at zero. In Gen2 the right
rack's local server 0 corresponds to AWS server 18. In both versions
the first query takes the direct peer link. In Gen2 the second query
crosses both server and rack switch groups as well as the peer link.
Expect 7 and 19 [graph edges](../../showcase/README.md#reading-a-logical-path).
For Gen1 change the second target to `right/servers[1]/host/chips[15]/node/local`
for a 13-edge witness.

## What a path means

- Gen1 pairs chip 0 with 1, 2 with 3 and so on. All 32 chips in the rack
  also have a connection to its NeuronSwitch. Per chip, the local pair,
  rack switch and peer links provide 1,024, 1,024 and 512 GB/s respectively.
- Gen2 uses a local four-port switch in every server. Chip positions 0
  and 1 of every server feed rack switch 0. Positions 2 and 3 feed switch
  1. The corresponding bandwidths are 1,024, 1,280 and 256 GB/s.
- AWS specifies **the sum of both directions**. Both totals are
  2,560 GB/s per chip. The interconnect is NeuronLink-v4, the switch
  generation NeuronSwitch-v1. Host resources and external EFA are context
  for scheduling and excluded from the interconnect graph.
- Each extra `parallel.router.v1` stands for logical traversal among
  interfaces at a chip. The witness describes graph adjacency. It cannot
  identify a sequence of DMA requests, the path chosen by the fabric,
  forwarding bandwidth, addressing policy or contention. Count
  `trn3.switch.v1` for the actual modeled switch population.
- The Gen2 cable reach warning covers 504 logical connections. These
  represent 144 injections, 144 server switch links, 144 rack switch
  links and 72 cross-rack pairs. Physical routing and connector
  locations remain unknown.

Sources retrieved 2026-12-13 from AWS Neuron 2.34.0,
[Amazon EC2 Trn3 Architecture](https://awsdocs-neuron.readthedocs-hosted.com/en/v2.34.0/about-neuron/arch/neuron-hardware/trn3-arch.html)
and [Trainium3 Architecture](https://awsdocs-neuron.readthedocs-hosted.com/en/v2.34.0/about-neuron/arch/neuron-hardware/trainium3.html).
