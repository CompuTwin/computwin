# CRAY-1 vector memory and stride

Would padding a two-dimensional array help a column load? This example
uses the CRAY-1's low-order memory interleave to answer that question.
It includes the computation section, interleaved banks and input/output
channels of a single machine. No frontend or peripheral network is wired.
The unassessed compute-reach warning is expected.

```sh
g=/tmp/cray1.graph
computwin build examples/designs/cray-1-vector/design.v -o "$g"
computwin target brief "$g" --json
# From the repository root with the Node workspace dependencies installed
npm run build:core
node examples/designs/cray-1-vector/stride.mjs "$g" 1 4 8 16 17
```

In a [development toolkit](../../showcase/README.md#ask-the-same-question-in-the-cli-and-sdk),
run the first two `computwin` commands above with `g=/tmp/cray1.graph`.
Use the extension's installed Node dependencies for the final step.

```sh
(cd extension && node --input-type=module - "$g" 1 4 8 16 17 \
  < ../examples/designs/cray-1-vector/stride.mjs)
```

The [Node client](stride.mjs) binds one target snapshot, follows the
inventory cursor and reads bank and V-register capacities. It assumes a
64-element load starting at word zero. Its `bank_cycle` is the repeating
prefix of the bank indices. To try the half-million-word configuration,
set `BANKS` in [design.json](design.json) to 8 and rebuild under a new path.
The default is 16. Only full banks with matching interleave are modeled.

## Why padding matters

The address of element `i` in a strided column is `base + i × stride` in
**64-bit words**. The bank number is the low four bits (three in the smaller
configuration). A cycle visits `B / gcd(B, stride)` banks before repeating.
Each bank accepts a reference every four clocks, while the vector transfer
can accept one word per clock. At 12.5 ns per clock the upper bound is
640 MB/s. Two distinct banks sustain half that, one bank a quarter.

| Word stride | Banks visited with 16 / 8 banks | Peak MB/s with 16 / 8 banks |
| ---: | ---: | ---: |
| 1 | 16 / 8 | 640 / 640 |
| 4 | 4 / 2 | 640 / 320 |
| 8 | 2 / 1 | 320 / 160 |
| 16 | 1 / 1 | 160 / 160 |
| 17 | 16 / 8 | 640 / 640 |

Padding a leading dimension of 16 to 17 lets a full column use every
bank. These are ideal steady-state rates for the vector load/store
instructions. Startup, I/O contention, dependencies and vector chaining
can change elapsed time. This is a design calculation without a live
machine or a cycle simulator.

## What an agent can inspect

- `machine/banks[0]/memory` contains 64 data and eight check-bit modules.
  Each bank contributes 65,536 words or 512 KiB of payload. All 16
  banks use 1,152 bit modules and store 8 MiB of user data. Error
  correction bits and registers add no addressable central memory.
- Each of eight primary register positions contains a 24-bit A, a 64-bit S
  and a 64-element V register. The 64 intermediate positions contain
  24-bit B and 64-bit T registers. The four instruction buffers each
  hold 64 16-bit parcels.
- There are two address, four scalar, three vector and three shared
  floating-point units. One multiplier serves scalar and vector floating
  point work. The names capture functions without assigning board slots.
  The twelve input and twelve output channels have no attached devices.

Source retrieved 2026-12-13 from Cray Research,
[CRAY-1 Computer Systems Hardware Reference Manual, HR-0004F, May 1982](https://bitsavers.trailing-edge.com/pdf/cray/CRAY-1/HR-0004F_CRAY-1_Computer_Systems_Hardware_Reference_Manual_May82.pdf).
Table 1-1 gives registers, clock and channels. Section 3 covers functional
units. Section 5 describes bit modules and addressing. Table 5-1 gives
independent reference rates for instructions 176 and 177. Compare with
the later [Cray T3E network](../cray-t3e-torus/README.md).
