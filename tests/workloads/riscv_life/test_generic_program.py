import hashlib
import copy
import json
import os
from pathlib import Path
import re
import sys
import subprocess
import tempfile
import unittest

RUNTIME = Path(__file__).resolve().parents[3] / 'examples/workloads/riscv-life'
sys.path.insert(0, str(RUNTIME))

# RV32I: read hart ID, store it at offset 256 in its own bank, signal
# completion, then park. Identical position-independent image on every hart.
PROGRAM = bytes.fromhex(
    'b70200109382020103a302009313f3009383031023a06300'
    'b7020010938202043703008023a062006f000000'
)


def chip_context():
    from test_discovery import capture_fixture
    from discovery import _profile, HALL_PROFILE_SHA256
    capture = capture_fixture(1)[0]
    detail = next(row for row in capture['components']
                  if row['properties']['specification_id']['value'] == 'riscv.mesh128.chip.v1')
    guide = {'format': 'computwin.target-programming-guide.v1', 'version': 1,
             'source': capture['source'], 'snapshot': capture['snapshot'],
             'runtime': {'state': 'model_validated', 'provenance': {
                 'profile_sha256': 'sha256:' + HALL_PROFILE_SHA256,
                 'chip_contract_sha256': _profile(True)['chip_contract_sha256'],
                 'declared_cuts_sha256': None},
                 'execution': {'shape': {'cores': 128, 'nx': 16, 'ny': 8}},
                 'memory': {'bank_bytes': 32768, 'base': 0, 'limit_exclusive': 4194304}}}
    return guide, capture['authority'], {'snapshot': capture['snapshot'], 'detail': detail,
                                         'status': 'ok'}, detail['entity'].copy()


class GenericProgramIntegrationTests(unittest.TestCase):
    @unittest.skipUnless(os.environ.get('COMPUTWIN_GENERIC_MODEL'), 'requires sealed hall model')
    def test_real_session_guide_and_selected_chip_end_to_end(self):
        root = Path(__file__).resolve().parents[3]
        with tempfile.TemporaryDirectory() as directory:
            out = Path(directory)
            firmware = out / 'firmware'
            firmware.mkdir()
            digest = hashlib.sha256(PROGRAM).hexdigest()
            images = []
            for hart in range(128):
                name = f'{hart}.bin'
                (firmware / name).write_bytes(PROGRAM)
                images.append({'hart': hart, 'path': name, 'sha256': digest})
            from generic_program import GENERIC_FIRMWARE_FORMAT
            (firmware / 'manifest.json').write_text(json.dumps(
                {'format': GENERIC_FIRMWARE_FORMAT, 'images': images}))
            (out / 'reads.json').write_text(json.dumps([[hart, 256, 4] for hart in range(128)]))
            env = dict(os.environ, PYTHONPATH=str(root / 'python/computwin_topology/src'))
            result = subprocess.run([
                sys.executable, str(RUNTIME / 'run_generic.py'),
                '--model', env['COMPUTWIN_GENERIC_MODEL'], '--computwin', env['COMPUTWIN_BIN'],
                '--owner', env['COMPUTWIN_GENERIC_OWNER'], '--component', env['COMPUTWIN_GENERIC_COMPONENT'],
                '--firmware', str(firmware), '--reads', str(out / 'reads.json'),
                '--instruction-budget', '5000', '--output', str(out / 'result.json'),
            ], env=env, capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            receipt = json.loads((out / 'result.json').read_text())
            self.assertEqual(receipt['format'], 'computwin.riscv-generic-run.v1')
            self.assertEqual(receipt['execution']['reason'], 'complete')
            self.assertEqual([int.from_bytes(bytes.fromhex(row['hex']), 'little')
                              for row in receipt['reads']], list(range(128)))


class GenericProgramTests(unittest.TestCase):
    def test_scoped_chip_inspect_runs_without_whole_hall_capture(self):
        from generic_program import execute_inspected
        guide, authority, inspect, entity = chip_context()
        detail = inspect['detail']
        result = execute_inspected(guide, authority, inspect, entity, [PROGRAM] * 128,
                                   instruction_budget=5000, reads=[(127, 256, 4)])
        self.assertEqual(result['format'], 'computwin.riscv-generic-run.v1')
        self.assertEqual(int.from_bytes(bytes.fromhex(result['reads'][0]['hex']), 'little'), 127)
        wrong = copy.deepcopy(inspect)
        wrong['snapshot']['fingerprint'] = 'other'
        with self.assertRaisesRegex(ValueError, 'snapshot'):
            execute_inspected(guide, authority, wrong, entity, [PROGRAM] * 128,
                              instruction_budget=5000, reads=[])
        wrong = copy.deepcopy(entity)
        wrong['owner_path'] += '/other'
        with self.assertRaisesRegex(ValueError, 'chip'):
            execute_inspected(guide, authority, inspect, wrong, [PROGRAM] * 128,
                              instruction_budget=5000, reads=[])
        wrong_guide = copy.deepcopy(guide)
        wrong_guide['runtime']['memory']['bank_bytes'] = 1
        with self.assertRaisesRegex(ValueError, 'geometry'):
            execute_inspected(wrong_guide, authority, inspect, entity, [PROGRAM] * 128,
                              instruction_budget=5000, reads=[])
        for found_format, found_version in (
                ('computwin.target-programming-guide.v2', 1),
                ('racktwin.target-programming-guide.v1', 1),
                ('', 1), (None, 1),
                ('computwin.target-programming-guide.v1', None),
                ('computwin.target-programming-guide.v1', 0),
                ('computwin.target-programming-guide.v1', 2),
                ('computwin.target-programming-guide.v1', 7),
                ('computwin.target-programming-guide.v1', True),
                ('computwin.target-programming-guide.v1', '1')):
            wrong_guide = copy.deepcopy(guide)
            wrong_guide['format'], wrong_guide['version'] = found_format, found_version
            expected = re.escape(
                f'unsupported guide format: found {found_format} version {found_version}, '
                'accepted computwin.target-programming-guide.v1 version 1')
            with self.subTest(found_format=found_format, found_version=found_version), \
                    self.assertRaisesRegex(ValueError, f'^{expected}$'):
                execute_inspected(wrong_guide, authority, inspect, entity, [PROGRAM] * 128,
                                  instruction_budget=5000, reads=[])
        wrong_guide = copy.deepcopy(guide)
        wrong_guide['runtime']['provenance']['chip_contract_sha256'] = 'different'
        with self.assertRaisesRegex(ValueError, 'profile'):
            execute_inspected(wrong_guide, authority, inspect, entity, [PROGRAM] * 128,
                              instruction_budget=5000, reads=[])
        detail['properties']['specification_id']['value'] = 'unknown'
        with self.assertRaisesRegex(ValueError, 'chip'):
            execute_inspected(guide, authority, inspect, entity, [PROGRAM] * 128,
                              instruction_budget=5000, reads=[])

    def test_guide_binding_rejects_changed_cut_and_profile(self):
        from generic_program import validate_guide_binding
        digest = 'sha256:' + hashlib.sha256(b'[]').hexdigest()
        guide = {'source': {'sha256': 'model'}, 'snapshot': {'fingerprint': 'snapshot'},
                 'runtime': {'state': 'model_validated', 'provenance': {
                     'profile_sha256': 'profile', 'chip_contract_sha256': 'chip',
                     'declared_cuts_sha256': digest}}}
        result = {'source': guide['source'], 'snapshot': guide['snapshot'],
                  'execution_profile_sha256': 'profile', 'chip_contract_sha256': 'chip'}
        validate_guide_binding(guide, result, b'[]')
        with self.assertRaisesRegex(ValueError, 'cuts'):
            validate_guide_binding(guide, result, b'[ ]')
        result['execution_profile_sha256'] = 'other'
        with self.assertRaisesRegex(ValueError, 'profile'):
            validate_guide_binding(guide, result, b'[]')

    def test_cli_exposes_model_and_chip_selection(self):
        result = subprocess.run([sys.executable, str(RUNTIME / 'run_generic.py'), '--help'],
                                capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        for option in ('--model', '--computwin', '--owner', '--component', '--firmware', '--reads', '--instruction-budget', '--output'):
            self.assertIn(option, result.stdout)

    def test_manifest_rejects_changed_image_and_duplicate_hart(self):
        from generic_program import GENERIC_FIRMWARE_FORMAT, load_manifest
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            records = []
            for hart in range(128):
                name = f'{hart}.bin'
                (root / name).write_bytes(PROGRAM)
                records.append({'hart': hart, 'path': name,
                                'sha256': hashlib.sha256(PROGRAM).hexdigest()})
            manifest = {'format': GENERIC_FIRMWARE_FORMAT, 'images': records}
            (root / 'manifest.json').write_text(json.dumps(manifest))
            self.assertEqual(load_manifest(root), [PROGRAM] * 128)
            (root / '17.bin').write_bytes(PROGRAM + b'\0')
            with self.assertRaisesRegex(ValueError, 'digest'):
                load_manifest(root)
            (root / '17.bin').write_bytes(PROGRAM)
            records[17]['hart'] = 0
            (root / 'manifest.json').write_text(json.dumps(manifest))
            with self.assertRaisesRegex(ValueError, 'hart'):
                load_manifest(root)
            records[17]['hart'] = 17
            (root / 'manifest.json').write_text(json.dumps(manifest))
            (root / '17.bin').write_bytes(b'x' * 32769)
            with self.assertRaisesRegex(ValueError, 'size'):
                load_manifest(root)
            (root / '17.bin').unlink()
            (root / '17.bin').symlink_to(root / '16.bin')
            with self.assertRaisesRegex(ValueError, 'file'):
                load_manifest(root)

    def test_one_generic_firmware_format_is_accepted(self):
        from generic_program import GENERIC_FIRMWARE_FORMAT, load_manifest
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            records = []
            for hart in range(128):
                name = f'{hart}.bin'
                (root / name).write_bytes(PROGRAM)
                records.append({'hart': hart, 'path': name,
                                'sha256': hashlib.sha256(PROGRAM).hexdigest()})
            manifest_path = root / 'manifest.json'
            manifest_path.write_text(json.dumps({'format': GENERIC_FIRMWARE_FORMAT, 'images': records}))
            self.assertEqual(load_manifest(root), [PROGRAM] * 128)
            for found in ('computwin.riscv-generic-firmware.v2', 'racktwin.riscv-generic-firmware.v1', '', None):
                text = json.dumps({'format': found, 'images': records})
                manifest_path.write_text(text)
                with self.subTest(found=found):
                    with self.assertRaisesRegex(
                            ValueError, f'^unsupported generic firmware format: found {found}, '
                                        'accepted computwin.riscv-generic-firmware.v1$'):
                        load_manifest(root)
                    self.assertEqual(manifest_path.read_text(), text)

    def test_full_chip_writes_each_hart_id_and_reports_provenance(self):
        from generic_program import execute_inspected
        guide, authority, inspect, entity = chip_context()
        result = execute_inspected(guide, authority, inspect, entity, [PROGRAM] * 128,
                                   instruction_budget=5000, reads=[(hart, 256, 4) for hart in range(128)])
        self.assertEqual(result['execution']['reason'], 'complete')
        self.assertEqual(result['execution']['statuses'], [0x80000000] * 128)
        self.assertEqual([int.from_bytes(bytes.fromhex(row['hex']), 'little')
                          for row in result['reads']], list(range(128)))
        self.assertEqual(result['source'], guide['source'])
        self.assertEqual(result['image_sha256'], [hashlib.sha256(PROGRAM).hexdigest()] * 128)

    def test_trap_and_budget_are_not_success(self):
        from generic_program import execute_inspected
        guide, authority, inspect, entity = chip_context()
        with self.assertRaisesRegex(ValueError, 'trap'):
            execute_inspected(guide, authority, inspect, entity, [b'\x00' * 4] * 128,
                              instruction_budget=5000, reads=[])
        with self.assertRaisesRegex(ValueError, 'budget'):
            execute_inspected(guide, authority, inspect, entity, [PROGRAM] * 128,
                              instruction_budget=1, reads=[])

    def test_rejects_unknown_chip_bad_ranges_and_failure_status(self):
        from generic_program import execute_inspected
        guide, authority, inspect, entity = chip_context()
        with self.assertRaisesRegex(ValueError, 'range'):
            execute_inspected(guide, authority, inspect, entity, [PROGRAM] * 128,
                              instruction_budget=5000, reads=[(0, 32767, 2)])
        # Same program, except the completion marker is 0x80000001.
        failed = PROGRAM[:36] + bytes.fromhex('13031300') + PROGRAM[36:]
        with self.assertRaisesRegex(ValueError, 'statuses'):
            execute_inspected(guide, authority, inspect, entity, [failed] * 128,
                              instruction_budget=5000, reads=[])
