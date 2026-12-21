# Know your computer

Eight threads count requests. Each thread owns one 64-bit counter. An array
of eight counters occupies only 64 bytes, so the counters can all land on
one cache line. When different cores repeatedly write to that line, they
compete for ownership even though they update different values. This is
[false sharing](https://docs.kernel.org/kernel-hacking/false-sharing.html).

Build a machine once, give the sealed target to each coding agent and ask
it to size the counters for that machine. Measure the change on the target
before adopting it. Padded counters consume more memory and can slow down
a reader that visits them all.

## Reproduce the example

Run at the repository root with the pinned Verilog toolchain, Python 3.10+
and a C++20 compiler. The first invocation replays a small hardware observation
on any build host. Omit `--capture "$demo/m2-ultra.json"` to describe your
own Apple silicon Mac with the reported performance classes and complete L2 groups.

```sh
cargo build -p fabric-cli
demo=examples/workloads/know-your-computer
out=$(mktemp -d /tmp/know-my-computer.XXXXXX)
python3 "$demo/model.py" "$out/design" --capture "$demo/m2-ultra.json"
target/debug/computwin build "$out/design/design.v" -o "$out/mac.graph"
python3 "$demo/run.py" "$out/mac.graph" --cli target/debug/computwin --output "$out/selection"
```

The sample selects 128 bytes for each of 24 modeled cores. The generated
design contains ordinary structural Verilog, a manifest and component
specifications. It describes one local computer, so the build reports
that network reachability is unassessed. The evidence in
`selection/components.jsonl` comes through `computwin target export`.
The layout client never reads the input capture or scans a machine.

To compare timings, run the following on the represented machine. Use the
same model and another output directory for a second run.

```sh
python3 "$demo/run.py" "$out/mac.graph" --cli target/debug/computwin --measure --output "$out/test"
```

The compiler takes the selected byte width as a constant. Both arrays start
on that boundary. Only the second array aligns each element individually
with `alignas(line)`. Thread creation and joins lie outside the timing
interval. Each of eight workers performs a million relaxed atomic increments.
Every counter value is checked. After a warm-up pair, the order alternates
over 12 pairs. Inspect `runs.csv` for all trials and `result.json` for
median times, total bytes and target digest. The scheduler selects the
cores. This deliberately contentious loop isolates one effect. It cannot
predict an application's speedup.

## Compare a Linux target

On a Linux host, build a second target with the repository's collector.
The observation includes the machine name and process limits. Review it
before sharing. Keep the sealed target and its trust directory together.

```sh
python3 deploy/diag/model-linux-host.py --output "$out/linux"
target/debug/computwin build "$out/linux/design/design.v" -o "$out/linux/host.graph"
python3 "$demo/run.py" "$out/linux/host.graph" --cli target/debug/computwin --output "$out/other"
```

A Linux CPU component here represents a logical CPU. The collector joins
reports only when every member names the same complete sharing set. The
cache size, line width, set count and associativity each require agreement.
The kernel defines those fields in its
[CPU sysfs ABI](https://www.kernel.org/doc/Documentation/ABI/testing/sysfs-devices-system-cpu)
under `cpuX/cache/indexY`. Locality and the CPUs a process may run on
are separate questions. Refresh the hardware model when the configuration
changes and check the job's allocation at execution time.

## What the agent can rely on

For a CPU component with declared cache membership, read
`configured_cache_count`, then `configured_cache_0_id`,
`configured_cache_0_level`, `configured_cache_0_kind`,
`configured_cache_0_cpu_count` and the corresponding `capacity_bytes`,
`line_bytes`, `sets` and `ways` fields. Slots are local to that component
in declaration order. Join by the pair of owner path and cache ID to
identify sharing. The count is for member components, which may represent
groups or logical CPUs. An absent count gives no basis for assuming zero
caches. Geometry is a decimal string with a unit when known. The example
requires a known, consistent L1 data width and stops on missing or mixed
values and on stand-ins. It never derives that width from instruction cache
size, the build host or a product name.

The capture in `m2-ultra.json` was observed on 2026-12-21 UTC on a Mac
Studio running macOS 26.6.2 (25G83). The source is the local OS readback.
The values include 16 performance cores, 8 efficiency cores, 192 GiB of
unified memory, an integrated 76-core graphics block, a 16 KiB page size
and a 128-byte data line. The page size stays in the observation.
The GPU is a component with a core count and uses the same memory budget.
There is no separately allocated GPU memory or CUDA ordinal in this design.

The configuration uses a logical unified-memory group and class-local
core slots. It records the reported L1 data and instruction capacities
and four-member L2 group sizes. The slots give counts and sharing within
each class. They do not identify macOS scheduler indices, die boundaries,
cache associativity, system-level caches or a physical floorplan. Only L1
data caches receive the OS-reported line width. No instruction or L2 line
width is inferred. The observation records neither hostname nor serial number.

### Sources checked on 2026-12-21

- Apple [Mac Studio (2023) technical specifications](https://support.apple.com/en-us/111835),
  2023 model revision, document the M2 Ultra configuration options.
- Apple [architectural differences in macOS](https://developer.apple.com/documentation/apple-silicon/addressing-architectural-differences-in-your-macos-code)
  describes querying `hw.cachelinesize`.
- Apple's [XNU kernel interface](https://github.com/apple-oss-distributions/xnu/blob/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea/bsd/kern/kern_mib.c#L959-L1026),
  revision `f6217f891ac0bb64f3d375211650a4c1ff8ca1ea`, documents
  `hw.perflevel*` and cache fields. The GPU count comes from
  `system_profiler SPDisplaysDataType` on the captured OS.

Run the policy and replay tests with
`python3 -B -m unittest discover -s tests/workloads/know_your_computer`.
