"""Independent admission and source-corruption checks for the pinned chip ABI."""
import copy
import hashlib
import importlib.util
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[3]
MODULE = ROOT / 'examples/workloads/riscv-life/chip_contract.py'
CONTRACT = ROOT / 'specifications/riscv/mesh128-contract.json'


class ChipContractTests(unittest.TestCase):
    def setUp(self):
        self.assertTrue(MODULE.is_file(), 'chip contract admission is not implemented')
        spec = importlib.util.spec_from_file_location('chip_contract', MODULE)
        self.api = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(self.api)

    def test_one_format_and_version_is_accepted(self):
        accepted = self.api.load_contract(CONTRACT)
        self.assertEqual(accepted['format'], self.api.CONTRACT_FORMAT)
        self.assertEqual(accepted['version'], self.api.CONTRACT_VERSION)
        self.assertEqual(CONTRACT.read_text().count(self.api.CONTRACT_FORMAT), 1)
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / 'contract.json'
            for field, found in (('format', 'computwin-riscv-chip-contract.v2'),
                                 ('format', 'racktwin-riscv-chip-contract'),
                                 ('format', ''), ('format', None),
                                 ('version', 2), ('version', 0), ('version', '1'),
                                 ('version', True), ('version', None)):
                with self.subTest(field=field, found=found):
                    rejected = copy.deepcopy(accepted)
                    rejected[field] = found
                    path.write_text(json.dumps(rejected))
                    shown = {'format': accepted['format'], 'version': accepted['version'], field: found}
                    with self.assertRaisesRegex(
                            ValueError, f"^unsupported chip contract format: found {shown['format']} "
                                        f"version {shown['version']}, "
                                        'accepted computwin-riscv-chip-contract version 1$'):
                        self.api.load_contract(path)

    def test_geometry_and_abi(self):
        c = self.api.load_contract(CONTRACT)
        self.assertEqual(c['shape'], {'nx': 16, 'ny': 8, 'cores': 128})
        self.assertEqual(c['cpu']['isa'], 'rv32i')
        self.assertEqual(c['cpu']['abi'], 'ilp32')
        self.assertEqual(c['cpu']['byte_order'], 'little')
        self.assertEqual(len(c['banks']), 128)
        for i, bank in enumerate(c['banks']):
            self.assertEqual(bank, dict(core=i, x=i % 16, y=i // 16,
                base=i * 32768, bytes=32768, reset_pc=i * 32768, stack_top=(i + 1) * 32768))
        self.assertEqual(c['cpu']['registers'], {'core_id': 0x10000010,
            'core_count': 0x10000014, 'status': 0x10000040})
        self.assertEqual(c['completion']['rtl'], 'all_status_nonzero')
        self.assertEqual(c['completion']['runtime_marker'], 0x80000000)
        self.assertFalse(c['memory']['start_clears_sram'])
        self.assertFalse(c['memory']['host_coherent'])

    def test_contract_mutations_rejected(self):
        base = self.api.load_contract(CONTRACT)
        mutations = [('version', 0), ('shape.ny', 16), ('shape.cores', 256),
            ('cpu.abi', 'lp64'), ('cpu.byte_order', 'big'),
            ('cpu.registers.status', 0x10000044), ('memory.host_coherent', True),
            ('memory.start_clears_sram', True), ('completion.rtl', 'high_bit'),
            ('host.bank_window_start', 0), ('cpu.extra', 1)]
        with tempfile.TemporaryDirectory() as directory:
            p = Path(directory) / 'contract.json'
            for field, value in mutations:
                c = copy.deepcopy(base)
                target = c
                parts = field.split('.')
                for key in parts[:-1]: target = target[key]
                target[parts[-1]] = value
                p.write_text(json.dumps(c))
                with self.subTest(field=field), self.assertRaises(ValueError):
                    self.api.load_contract(p)
            for path in ('../escape', '/absolute', 'riscv/../escape', 'riscv\\escape'):
                c = copy.deepcopy(base)
                c['sources'][0]['path'] = path
                p.write_text(json.dumps(c))
                with self.subTest(path=path), self.assertRaises(ValueError):
                    self.api.load_contract(p)
            for raw in ('{"version":1,"version":1}', '[]', '{"version":NaN}'):
                p.write_text(raw)
                with self.subTest(raw=raw), self.assertRaises(ValueError):
                    self.api.load_contract(p)

    def test_duplicate_key_in_otherwise_valid_contract(self):
        # Without the duplicate-key guard this decodes to the exact valid ABI.
        raw = CONTRACT.read_text()
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / 'contract.json'
            path.write_text('{"version": 1,' + raw.lstrip()[1:])
            with self.assertRaisesRegex(ValueError, 'duplicate contract key'):
                self.api.load_contract(path)

    def test_each_source_corruption_and_missing_file(self):
        # Exercise byte verification without depending on an external checkout.
        # Pin a complete, synthetic source bundle in this freshly imported module;
        # production contract identity is tested independently above and below.
        contract = self.api.load_contract(CONTRACT)
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            originals = {}
            for source in contract['sources']:
                data = ('fixture source: ' + source['path'] + '\n').encode()
                path = root / source['path']
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(data)
                originals[source['path']] = data
                source['sha256'] = hashlib.sha256(data).hexdigest()
            canonical = json.dumps(contract, sort_keys=True, separators=(',', ':'),
                                   ensure_ascii=True, allow_nan=False).encode()
            self.api.CONTRACT_SHA256 = hashlib.sha256(canonical).hexdigest()
            # A valid baseline is essential: an unrelated missing file cannot
            # satisfy a later negative assertion.
            self.api.verify_sources(contract, root)
            for source in contract['sources']:
                path = root / source['path']
                data = originals[source['path']]
                path.write_bytes(data + b'corruption')
                with self.subTest(source=source['path'], fault='bytes'):
                    with self.assertRaisesRegex(ValueError, 'source SHA-256 mismatch'):
                        self.api.verify_sources(contract, root)
                path.write_bytes(data)
                self.api.verify_sources(contract, root)
                path.unlink()
                with self.subTest(source=source['path'], fault='missing'):
                    with self.assertRaisesRegex(ValueError, 'cannot read source'):
                        self.api.verify_sources(contract, root)
                path.write_bytes(data)
                self.api.verify_sources(contract, root)

    def test_source_checks_fail_closed(self):
        c = self.api.load_contract(CONTRACT)
        with tempfile.TemporaryDirectory() as directory:
            with self.assertRaisesRegex(ValueError, 'source'):
                self.api.verify_sources(c, directory)
            path = Path(directory) / c['sources'][0]['path']
            path.parent.mkdir(parents=True)
            path.write_bytes(b'deliberately broken RTL')
            with self.assertRaisesRegex(ValueError, 'source'):
                self.api.verify_sources(c, directory)
            # Updating the claimed digest must not authorize substituted bytes.
            import hashlib
            c['sources'][0]['sha256'] = hashlib.sha256(path.read_bytes()).hexdigest()
            with self.assertRaises(ValueError):
                self.api.verify_sources(c, directory)

    def test_bundled_rtl_is_the_pinned_seven_file_subset(self):
        contract = self.api.load_contract(CONTRACT)
        root = ROOT / 'specifications'
        sources = [item for item in contract['sources'] if item['path'].endswith('.v')]
        self.assertEqual(len(sources), 7)
        for source in sources:
            path = root / source['path']
            self.assertTrue(path.is_file(), source['path'])
            self.assertEqual(hashlib.sha256(path.read_bytes()).hexdigest(), source['sha256'])
        self.assertEqual(self.api.verify_rtl_sources(contract, root), sources)
        # Verifying the RTL must never satisfy an explicit full-checkout request.
        with self.assertRaisesRegex(ValueError, 'cannot read source'):
            self.api.verify_sources(contract, root)

    def test_rtl_rejects_missing_substituted_or_escaping_files(self):
        contract = self.api.load_contract(CONTRACT)
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory) / 'rtl'
            for source in contract['sources']:
                if source['path'].endswith('.v'):
                    path = root / source['path']
                    path.parent.mkdir(parents=True, exist_ok=True)
                    path.write_bytes((ROOT / 'specifications' / source['path']).read_bytes())
            rtl = self.api.verify_rtl_sources(contract, root)
            for source in rtl:
                path = root / source['path']
                data = path.read_bytes()
                path.write_bytes(data + b'\n')
                with self.subTest(file=source['path'], fault='corrupt'):
                    with self.assertRaisesRegex(ValueError, 'SHA-256 mismatch'):
                        self.api.verify_rtl_sources(contract, root)
                path.unlink()
                with self.subTest(file=source['path'], fault='absent'):
                    with self.assertRaisesRegex(ValueError, 'cannot read source'):
                        self.api.verify_rtl_sources(contract, root)
                path.write_bytes(data)
            path.replace(root.parent / 'outside.v')
            path.symlink_to(root.parent / 'outside.v')
            with self.assertRaisesRegex(ValueError, 'escapes repository'):
                self.api.verify_rtl_sources(contract, root)
            path.unlink()
            (root.parent / 'outside.v').replace(path)
            # A changed non-RTL record also changes the immutable contract.
            other = next(item for item in contract['sources'] if not item['path'].endswith('.v'))
            other['sha256'] = '0' * 64
            with self.assertRaisesRegex(ValueError, 'source identity changed'):
                self.api.verify_rtl_sources(contract, root)

    def test_rtl_command_selects_the_requested_scope_before_running_tools(self):
        # Empty PATH stops the default run at tool discovery. An explicit
        # checkout must first pass the more extensive twelve-file check.
        with tempfile.TemporaryDirectory() as directory:
            for name, args, error in (
                ('bundled', [], 'native iverilog and vvp are required'),
                ('full', ['--fpga-source', ROOT / 'specifications'], 'cannot read source'),
            ):
                with self.subTest(scope=name):
                    result = subprocess.run(
                        [sys.executable, '-B', MODULE.with_name('check_rtl.py'),
                         '--output', Path(directory) / name, *args],
                        cwd=directory, env={'PATH': ''}, capture_output=True, text=True)
                    self.assertNotEqual(result.returncode, 0)
                    self.assertIn(error, result.stderr)

    def test_verify_revalidates_mutated_contract(self):
        c = self.api.load_contract(CONTRACT)
        c['banks'][127]['reset_pc'] = 0
        with self.assertRaises(ValueError):
            self.api.verify_sources(c, '/tmp')


if __name__ == '__main__':
    unittest.main()
