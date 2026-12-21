"""Compile bank-linked RV32I Life firmware using native LLVM tools."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

FORMAT = 'computwin.riscv-life-firmware.v1'
BANK_BYTES = 32768


def _tool(env, name, candidates=()):
    configured = os.environ.get(env)
    if configured:
        found = shutil.which(configured)
        if not found:
            raise ValueError(f'{env} does not name an executable')
        return found
    for candidate in candidates:
        if Path(candidate).is_file():
            return str(candidate)
    found = shutil.which(name)
    if not found:
        raise ValueError(f'{name} unavailable; set {env}')
    return found


def _run(command):
    return subprocess.run([str(arg) for arg in command], check=True, capture_output=True,
                   text=True)


def build_firmware(output, cores=128):
    """Atomically publish full zero-padded banks and a source/artifact manifest."""
    if type(cores) is not int or not 1 <= cores <= 128:
        raise ValueError('cores must be an integer in [1,128]')
    output = Path(output)
    if output.exists():
        raise FileExistsError(output)
    source = Path(__file__).resolve().parent / 'firmware'
    clang = _tool('COMPUTWIN_RISCV_CLANG', 'clang', ['/opt/homebrew/opt/llvm/bin/clang'])
    objcopy = _tool('COMPUTWIN_RISCV_OBJCOPY', 'llvm-objcopy', ['/opt/homebrew/opt/llvm/bin/llvm-objcopy'])
    rust_lld = Path.home() / '.rustup/toolchains/stable-aarch64-apple-darwin/lib/rustlib/aarch64-apple-darwin/bin/rust-lld'
    linker = _tool('COMPUTWIN_RISCV_LD', 'ld.lld', [rust_lld])
    flags = ['--target=riscv32-unknown-elf', '-march=rv32i', '-mabi=ilp32', '-O2',
             '-ffreestanding', '-fno-builtin', '-fno-stack-protector', '-fno-pic',
             '-mno-relax', '-msmall-data-limit=0', '-fstack-usage']
    flavor = ['-flavor', 'gnu'] if Path(linker).name == 'rust-lld' else []
    toolchain = {role: {'executable': str(Path(tool).resolve()),
                        'version': _run([tool, *extra, '--version']).stdout.strip()}
                 for role, tool, extra in [('compiler', clang, []),
                                            ('linker', linker, flavor),
                                            ('objcopy', objcopy, [])]}
    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='.life-build-', dir=output.parent) as temporary:
        work = Path(temporary)
        publish = work / 'publish'
        publish.mkdir()
        for filename in ('start.S', 'life.c'):
            _run([clang, *flags, '-c', source / filename, '-o', work / (filename + '.o')])
        stack_usage = []
        for report in sorted(work.glob('*.su')):
            for line in report.read_text().splitlines():
                function, size, kind = line.split('\t')
                stack_usage.append({'function': function.rsplit(':', 1)[-1],
                                    'bytes': int(size), 'kind': kind})
        if not stack_usage or any(entry['kind'] != 'static' or entry['bytes'] > 2048
                                  for entry in stack_usage):
            raise ValueError('firmware compiler stack frame exceeds reserved static budget')
        manifest = {'format': FORMAT, 'isa': 'rv32i', 'abi': 'ilp32', 'bank_bytes': BANK_BYTES,
                    'workload_abi': 'computwin.riscv-life-tile.v1',
                    'toolchain': toolchain, 'compile_flags': flags,
                    'compiler_stack_usage': stack_usage,
                    'memory_layout': {
                        'addressing': 'byte offsets relative to each 32768-byte bank',
                        'stack_budget_bytes': 2048, 'stack_grows': 'down',
                        'scope': 'reserved budget; compiler per-function static frames, not measured peak usage',
                        'regions': [{'name': name, 'offset': offset, 'bytes': size}
                                    for name, offset, size in [
                                        ('firmware', 0, 0x4000), ('current', 0x5000, 64),
                                        ('halo', 0x5100, 100), ('config', 0x5200, 16),
                                        ('next', 0x5400, 64), ('mailbox', 0x7000, 16),
                                        ('stack', 0x7800, 2048)]]},
                    'source_sha256': {name: hashlib.sha256((source / name).read_bytes()).hexdigest()
                                      for name in ('start.S', 'life.c', 'link.ld')},
                    'images': []}
        for core in range(cores):
            elf, binary = work / 'image.elf', work / 'image.bin'
            _run([linker, *flavor, '-m', 'elf32lriscv', '--image-base=0',
                  f'--defsym=BANK_BASE={core * BANK_BYTES}', '-T', source / 'link.ld',
                  work / 'start.S.o', work / 'life.c.o', '-o', elf])
            _run([objcopy, '-O', 'binary', elf, binary])
            data = binary.read_bytes()
            if len(data) > 0x4000:
                raise ValueError('firmware overlaps workload memory')
            program_bytes = len(data)
            data = data.ljust(BANK_BYTES, b'\0')
            name = f'core-{core:03d}.bin'
            (publish / name).write_bytes(data)
            manifest['images'].append({'core': core, 'reset_pc': core * BANK_BYTES,
                                       'path': name, 'program_bytes': program_bytes, 'sha256': hashlib.sha256(data).hexdigest()})
        (publish / 'manifest.json').write_text(json.dumps(manifest, indent=2) + '\n')
        if output.exists():
            raise FileExistsError(output)
        publish.rename(output)
    return manifest


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--cores', type=int, default=128)
    args = parser.parse_args()
    print(json.dumps(build_firmware(args.output, args.cores)))
