# Run a fresh RV32I program on one modeled chip

This path runs caller-written firmware on one complete 128-core chip in the
functional interpreter. It does not execute physical hardware, simulate timing,
or provide cross-chip transport. Use a sealed hall model whose named
`riscv-hall-life-v1` guide validates successfully, a matching CompuTwin CLI and
Python SDK, Python, and an LLVM RISC-V compiler, linker and objcopy. The runner
validates the hall and inspects the selected chip in one CLI target session.

Obtain the guide with `computwin target guide MODEL --runtime-contract
riscv-hall-life-v1 --json`. Choose the exact `owner_path` and `component_id` of
an internal component whose specification is `riscv.mesh128.chip.v1`, using
the guide's example or the target query interface. The guide gives the ISA,
registers, bank layout and completion values. The output of a program belongs
to that program, so the program and its reader must agree on output addresses.

For a position-independent assembly program with entry `_start` in `.text`,
these commands build a raw image. Every hart starts at its own bank base, so
the program must use position-independent control flow and calculate bank
addresses from its own core ID. A program using absolute code or data addresses
instead needs a separately linked image for each bank.

```sh
clang --target=riscv32-unknown-elf -march=rv32i -mabi=ilp32 -c program.S -o /tmp/program.o
ld.lld -m elf32lriscv --image-base=0 -Ttext=0 --entry=_start --no-relax /tmp/program.o -o /tmp/program.elf
llvm-objcopy -O binary /tmp/program.elf /tmp/program.bin
```

The interpreter initializes the stack pointer to the bank top. Every hart must
write the successful runtime marker to its status register and then park in a
loop: the chip stops only when all statuses are nonzero, so an earlier hart
continues executing until the others finish. A trap, exhausted instruction
budget, or a status other than the successful marker fails the run. The budget
counts total functional instructions across the chip, not cycles.

Package 128 immutable, nonempty images (each at most one 32768-byte bank) in a
fresh directory. `manifest.json` has this shape; `sha256` is the lowercase hex
digest of that image's bytes and each path is a distinct direct-child filename:

```json
{"format":"computwin.riscv-generic-firmware.v1","images":[
  {"hart":0,"path":"core-000.bin","sha256":"IMAGE_SHA256"}
]}
```

The example above illustrates one record; a valid manifest contains exactly
one record for each hart 0 through 127. For a position-independent image, a
script can copy the same binary to those 128 distinct paths and compute each
digest. For bank-specific images use the respective bytes. For example, with
the position-independent `/tmp/program.bin` above:

```sh
python3 - <<'PY'
import hashlib, json
from pathlib import Path
output = Path('/tmp/generic-firmware')
output.mkdir()  # Must be fresh.
image = Path('/tmp/program.bin').read_bytes()
digest = hashlib.sha256(image).hexdigest()
records = []
for hart in range(128):
    name = f'core-{hart:03d}.bin'
    (output / name).write_bytes(image)
    records.append({'hart': hart, 'path': name, 'sha256': digest})
(output / 'manifest.json').write_text(json.dumps({
    'format': 'computwin.riscv-generic-firmware.v1', 'images': records
}) + '\n')
PY
```

Create `reads.json` containing a JSON array of `[hart, byte_offset, byte_length]`
ranges to observe after the chip stops. Then run from a matching source checkout:

```sh
PYTHONPATH=python/computwin_topology/src python3 examples/workloads/riscv-life/run_generic.py \
  --model MODEL --computwin COMPUTWIN --owner OWNER --component COMPONENT \
  --firmware FIRMWARE_DIR --reads reads.json --instruction-budget 100000 \
  --output /tmp/generic-result.json
```

For a guide validated with a declared cut file, pass the same file as
`--declared-cuts`. The runner verifies image digests, guide and inspection
snapshot identity, selected chip identity, runtime profile and geometry. It
publishes a `computwin.riscv-generic-run.v1` result only after the native session
verifies and closes. The result
includes the selected identity, model and snapshot, image digests, execution
status, and requested bank bytes as hexadecimal. No program-specific answer is
assumed: compare those bytes with an independent expected result.
