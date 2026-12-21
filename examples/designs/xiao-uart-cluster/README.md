# XIAO UART cluster

Two Seeed Studio XIAO ESP32-S3 boards plug into an illustrative carrier. Each
board has a separate UART channel to the host. Host TX goes to the matching
board's D7, and the board's D6 goes to the matching host RX. The two channels
share signal ground. Each connection is an authored copper conductor under the
carrier hierarchy.

The board model exposes only D6, D7, and GND. Seeed's pin map gives D6 as
GPIO43 (UART TX) and D7 as GPIO44 (UART RX). The vendor page was revised on
2026-11-04 and retrieved on 2026-11-23. [Seeed Studio hardware overview and pin map](https://wiki.seeedstudio.com/xiao_esp32s3_getting_started/#xiao-esp32-s3-back)

Carrier geometry, conductor lengths, firmware, and power delivery are outside
this example's electrical connectivity model.

From the repository root:

```sh
computwin validate examples/designs/xiao-uart-cluster/design.v
computwin build examples/designs/xiao-uart-cluster/design.v \
  --require-checked -o /tmp/xiao-uart-cluster.graph
computwin ports /tmp/xiao-uart-cluster.graph 'carrier/sockets[0]/node'
computwin trace /tmp/xiao-uart-cluster.graph \
  --from carrier/host/tx0 --to 'carrier/sockets[0]/node/D7' --verbose
```

The port listing shows UART on D6 and D7 and electrical continuity on GND.
The trace names the socket's `rx_trace` conductor and reports its length as
unknown. Changing the destination to socket 1 reports that there is no path
from host TX 0 to that socket. The source-free CLI regression repeats the
port and trace queries after removing the staged Verilog, specifications, manifest, and constraints.
