"""Firmware artifacts must be admitted as one complete 128-bank image set."""
import copy
import hashlib
import json
import os
import subprocess
from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[3] / 'examples/workloads/riscv-life'))


class FirmwareAdmissionTests(unittest.TestCase):
    def test_fifo_manifest_rejected_without_blocking(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            os.mkfifo(root / 'manifest.json')
            code = ("import sys; sys.path.insert(0, sys.argv[1]); "
                    "from firmware_images import load_images; load_images(sys.argv[2])")
            result = subprocess.run([sys.executable, '-c', code, sys.path[0], str(root)],
                                    capture_output=True, text=True, timeout=2)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn('ValueError: invalid firmware manifest file', result.stderr)

    def test_complete_set_and_corruption_controls(self):
        from firmware_images import load_images
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            data = bytes(32768)
            manifest = {'format': 'computwin.riscv-life-firmware.v1', 'isa': 'rv32i',
                        'abi': 'ilp32', 'bank_bytes': 32768,
                        'workload_abi': 'computwin.riscv-life-tile.v1', 'images': []}
            for core in range(128):
                name = f'{core}.bin'
                (root / name).write_bytes(data)
                manifest['images'].append({'core': core, 'reset_pc': core * 32768,
                                           'path': name, 'sha256': hashlib.sha256(data).hexdigest()})
            def admit(value):
                (root / 'manifest.json').write_text(json.dumps(value))
                return load_images(root)
            self.assertEqual(admit(manifest), [data] * 128)
            for field, accepted, others in (
                    ('format', 'computwin.riscv-life-firmware.v1',
                     ('computwin.riscv-life-firmware.v2', 'racktwin.riscv-life-firmware.v1', '', None)),
                    ('workload_abi', 'computwin.riscv-life-tile.v1',
                     ('computwin.riscv-life-tile.v2', 'racktwin.riscv-life-tile.v1', '', None))):
                for found in others:
                    mutated = copy.deepcopy(manifest)
                    mutated[field] = found
                    with self.subTest(field=field, found=found), self.assertRaisesRegex(
                            ValueError, f'^unsupported firmware {field}: found {found}, accepted {accepted}$'):
                        admit(mutated)
            for field, bad in [('isa', 'rv64i'), ('abi', 'lp64'), ('bank_bytes', 16384)]:
                mutated = copy.deepcopy(manifest)
                mutated[field] = bad
                with self.subTest(field=field, bad=bad), self.assertRaises(ValueError):
                    admit(mutated)
            for field, bad in [('core', 1), ('core', False), ('reset_pc', 4),
                               ('path', '../0.bin'), ('path', '/tmp/0.bin'), ('sha256', '0' * 64)]:
                mutated = copy.deepcopy(manifest)
                mutated['images'][0][field] = bad
                with self.subTest(field=field, bad=bad), self.assertRaises(ValueError):
                    admit(mutated)
            mutated = copy.deepcopy(manifest)
            mutated['images'].pop()
            with self.assertRaises(ValueError):
                admit(mutated)
            (root / '0.bin').write_bytes(data[:-1])
            with self.assertRaises(ValueError):
                admit(manifest)
            (root / '0.bin').write_bytes(data[:-1] + b'\1')
            with self.assertRaises(ValueError):
                admit(manifest)
            (root / '0.bin').unlink()
            (root / '0.bin').symlink_to(root / '1.bin')
            with self.assertRaises(ValueError):
                admit(manifest)
            (root / 'manifest.json').write_text('{"format":0,"format":1}')
            with self.assertRaises(ValueError):
                load_images(root)


if __name__ == '__main__':
    unittest.main()
