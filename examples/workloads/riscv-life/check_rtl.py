#!/usr/bin/env python3
"""Independent 128-PicoRV32 RTL qualification; no hardware timing claims.

Preload SRAM through testbench backdoors, exercise the mesh_soc host control
interface, and check actual instruction execution against scalar expectations.
The companion interpreter receives exactly the same bank bytes. This is not
qualification of AXI/XDMA or physical FPGA implementation.
"""
import argparse
import hashlib
import json
from pathlib import Path
import random
import re
import shutil
import struct
import subprocess
import time

from build_firmware import build_firmware
from chip_contract import load_contract, verify_rtl_sources, verify_sources
from rv32 import Chip

ROOT = Path(__file__).resolve().parents[3]
CORES = 128
BANK = 32768


def digest(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def life_cases(images):
    """Independent scalar eight-neighbor oracle, all 64 dimension pairs twice."""
    rng = random.Random(500504)
    banks, expected = [], []
    for core, image in enumerate(images):
        width, height = 1 + core % 8, 1 + (core // 8) % 8
        stride = width + 2
        halo = bytes(rng.randrange(2) for _ in range(stride * (height + 2)))
        tile = []
        for y in range(1, height + 1):
            for x in range(1, width + 1):
                neighbors = sum(halo[(y + dy) * stride + x + dx]
                                for dy in (-1, 0, 1) for dx in (-1, 0, 1)
                                if (dx, dy) != (0, 0))
                tile.append(int(neighbors == 3 or
                                (neighbors == 2 and halo[y * stride + x])))
        bank = bytearray(image)
        bank[0x5100:0x5100 + len(halo)] = halo
        bank[0x5200:0x5210] = struct.pack('<4I', 0x52544c31, width, height, 1)
        banks.append(bytes(bank))
        expected.append({0x5000: bytes(tile), 0x5400: bytes(tile),
                         0x7000: struct.pack('<4I', 0x52544c31, 1, sum(tile), len(tile))})
    return banks, expected


def remote_cases():
    """Each CPU performs signed shifts/compare and remote SW/LW across the mesh.

    Addresses form a permutation, so there is one writer per destination bank.
    Readback is stored locally; expectations do not come from the interpreter.
    """
    banks, expected = [], []
    for core in range(CORES):
        destination = (core + 65) % CORES
        remote = destination * BANK + 0x6000
        local = core * BANK + 0x6004
        words = [remote | (1 << 7) | 0x37,  # lui x1, remote
                 0xff900113,                # addi x2,x0,-7
                 0x40115193,                # srai x3,x2,1 = -4
                 0x00012213,                # slti x4,x2,0 = 1
                 0x004181b3,                # add x3,x3,x4 = -3
                 0x0030a023,                # sw x3,0(x1)
                 0x0000a283,                # lw x5,0(x1)
                 (local & ~0xfff) | (6 << 7) | 0x37,
                 0x00532223,                # sw x5,4(x6)
                 0x100003b7,                # lui x7,0x10000
                 0x80000437,                # lui x8,0x80000
                 0x0483a023,                # sw x8,64(x7)
                 0x0000006f]                # jal x0,0
        banks.append(struct.pack('<' + 'I' * len(words), *words).ljust(BANK, b'\0'))
        expected.append({0x6000: struct.pack('<I', 0xfffffffd),
                         0x6004: struct.pack('<I', 0xfffffffd)})
    return banks, expected


def testbench():
    loads, checks = [], []
    for core in range(CORES):
        node = f'dut.nodes[{core}].node'
        loads.append(f'$readmemh($sformatf("%s/core-{core:03d}.hex", directory), {node}.ram);')
        checks.append(f'''
        if ({node}.ID != {core} || {node}.N != 128 ||
            {node}.cpu.PROGADDR_RESET != {core * BANK} ||
            {node}.cpu.STACKADDR != {(core + 1) * BANK} || $size({node}.ram) != 8192)
            $fatal(1,"BANK_MAPPING core={core}");
        if (dut.status[{core}] !== 32'h80000000) $fatal(1,"STATUS core={core}");
        if ({node}.local_count == 0) $fatal(1,"NO_EXECUTION core={core}");
        if (remote && ({node}.remote_count !== 2 || {node}.served_count !== 2))
            $fatal(1,"REMOTE_COUNTS core={core}");
        $readmemh($sformatf("%s/expect-{core:03d}.hex", directory), expected);
        if (mutate && {core} == 0) expected[5120] = expected[5120] ^ 1;
        for (i=0;i<8192;i=i+1) begin
            if (expected[i] !== 32'hxxxxxxxx && {node}.ram[i] !== expected[i])
                $fatal(1,"ORACLE core={core} word=%0d actual=%h expected=%h",i,{node}.ram[i],expected[i]);
        end
        ''')
    return '''module tb;
reg clk=0; always #5 clk=~clk;
reg resetn=0,h_valid=0,h_write=0;
reg [15:0] h_addr=0; reg [31:0] h_wdata=0; reg [3:0] h_wstrb=0;
wire h_ready,done_irq; wire [31:0] h_rdata;
mesh_soc #(.NX(16),.NY(8)) dut(.*);
string directory; integer i,ticks; reg remote,mutate;
reg [31:0] expected[0:8191];
task host(input bit write_op,input [15:0] addr,input [31:0] value);
begin
 @(negedge clk);h_valid=1;h_write=write_op;h_addr=addr;h_wdata=value;h_wstrb=15;
 wait(h_ready); @(negedge clk);h_valid=0;repeat(2) @(negedge clk);
end endtask
initial begin
 if (!$value$plusargs("directory=%s",directory)) $fatal(1,"MISSING_DIRECTORY");
 remote=$test$plusargs("remote");mutate=$test$plusargs("mutate");
''' + '\n'.join(loads) + '''
 repeat(5) @(negedge clk);resetn=1;
 host(0,8,0);if(h_rdata !== 128) $fatal(1,"CORE_COUNT");
 host(0,12,0);if(h_rdata !== 32'h00080010) $fatal(1,"SHAPE");
 host(1,40,100000);host(1,0,1);
 wait(done_irq); @(negedge clk);
 if(dut.failure !== 0) $fatal(1,"FAILURE %0d",dut.failure);
''' + '\n'.join(checks) + '''
 $display("RTL_PASS cores=128 nx=16 ny=8 simulated_cycles=%0d",dut.cycles);
 $finish;
end
initial begin repeat(110000) @(posedge clk);$fatal(1,"TESTBENCH_TIMEOUT");end
endmodule
'''


def prepare(directory, banks, expected):
    directory.mkdir()
    chip = Chip(core_count=CORES)
    chip.load_images(banks)
    result = chip.run(5_000_000)
    if result['reason'] != 'complete' or result['statuses'] != [0x80000000] * CORES:
        raise RuntimeError(f'interpreter failed: {result}')
    for core, (bank, oracle) in enumerate(zip(banks, expected)):
        words = struct.unpack('<8192I', bank)
        (directory / f'core-{core:03d}.hex').write_text(''.join(f'{word:08x}\n' for word in words))
        expected_words = ['xxxxxxxx'] * 8192
        for offset, data in oracle.items():
            actual = chip.read_bank(core, offset, len(data))
            if actual != data:
                raise RuntimeError(f'interpreter oracle mismatch: core {core} offset {offset:x}')
            # Padding is zero in both initial image and firmware output buffers.
            for index in range(0, len(data), 4):
                expected_words[(offset + index) // 4] = f'{int.from_bytes(data[index:index+4], "little"):08x}'
        (directory / f'expect-{core:03d}.hex').write_text('\n'.join(expected_words) + '\n')
    return result


def run(command, log, timeout=1800):
    start = time.monotonic()
    with log.open('w') as output:
        result = subprocess.run([str(arg) for arg in command], stdout=output,
                                stderr=subprocess.STDOUT, timeout=timeout)
    return {'command': list(map(str, command)), 'returncode': result.returncode,
            'elapsed_seconds': time.monotonic() - start, 'log': str(log)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--fpga-source', type=Path,
                        help='Verify the full upstream source tree. Defaults to the bundled RTL.')
    parser.add_argument('--output', type=Path, required=True)
    args = parser.parse_args()
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=False)
    contract = load_contract(ROOT / 'specifications/riscv/mesh128-contract.json')
    if args.fpga_source is None:
        source_root = ROOT / 'specifications'
        checked = verify_rtl_sources(contract, source_root)
    else:
        source_root = args.fpga_source.resolve()
        verify_sources(contract, source_root)
        checked = contract['sources']
    iverilog, vvp = shutil.which('iverilog'), shutil.which('vvp')
    if not iverilog or not vvp:
        raise RuntimeError('native iverilog and vvp are required')
    manifest = build_firmware(output / 'firmware', cores=CORES)
    images = [(output / 'firmware' / image['path']).read_bytes() for image in manifest['images']]
    evidence = {'scope': '128-core functional RTL elaboration and simulation; no synthesis, routed timing, physical FPGA or AXI/XDMA qualification',
                'source_revision': contract['source_revision'], 'sources': checked,
                'firmware': manifest, 'harness_sha256': digest(__file__), 'runs': [], 'backend': {}}
    for name, cases in [('life', life_cases(images)), ('remote', remote_cases())]:
        evidence['backend'][name] = prepare(output / name, *cases)
    tb = output / 'tb.sv'
    tb.write_text(testbench())
    evidence['testbench_sha256'] = digest(tb)
    sources = [source_root / source['path'] for source in checked
               if source['path'].endswith('.v')]
    executable = output / 'qualification.vvp'
    for tool in (iverilog, vvp):
        receipt = run([tool, '-V'], output / (Path(tool).name + '-version.log'))
        evidence['runs'].append(receipt)
    receipt = run([iverilog, '-g2012', '-s', 'tb', '-o', executable, tb, *sources], output / 'compile.log')
    evidence['runs'].append(receipt)
    if receipt['returncode']:
        raise RuntimeError(f'RTL compile failed: {receipt}')
    elaborated = executable.read_text()
    evidence['elaborated_instances'] = {
        module: len(re.findall(r'\.scope module, \"[^\"]+\" \"' + module + r'\"', elaborated))
        for module in ('mesh_node', 'picorv32', 'mesh_fabric', 'mesh_router')}
    if evidence['elaborated_instances'] != {'mesh_node': 128, 'picorv32': 128,
                                            'mesh_fabric': 2, 'mesh_router': 256}:
        raise RuntimeError(f"wrong elaboration: {evidence['elaborated_instances']}")
    evidence['input_sha256'] = {str(path.relative_to(output)): digest(path)
                                for path in sorted(output.glob('*/*.hex'))}
    for name, extra, expected_failure in [('life', [], False), ('remote', ['+remote'], False),
                                          ('life', ['+mutate'], True)]:
        label = 'negative-oracle' if expected_failure else name
        receipt = run([vvp, executable, f'+directory={output / name}', *extra], output / (label + '.log'))
        evidence['runs'].append(receipt)
        log = Path(receipt['log']).read_text()
        if expected_failure:
            if receipt['returncode'] == 0 or 'ORACLE core=0 word=5120' not in log:
                raise RuntimeError(f'negative control did not fail for expected reason: {receipt}')
        elif receipt['returncode'] or 'RTL_PASS cores=128' not in log:
            raise RuntimeError(f'RTL oracle failed: {receipt}')
    evidence['result'] = 'pass; deliberately wrong expected cell rejected'
    (output / 'evidence.json').write_text(json.dumps(evidence, indent=2) + '\n')
    print(json.dumps({'result': evidence['result'], 'evidence': str(output / 'evidence.json')}))


if __name__ == '__main__':
    main()
