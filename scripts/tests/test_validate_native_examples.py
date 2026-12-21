"""check_outcome admits only versioned `computwin validate --format json` reports."""
import importlib.util
import json
from pathlib import Path
import subprocess
import tempfile
import unittest


SPEC = importlib.util.spec_from_file_location(
    'validate_native_examples', Path(__file__).parents[1] / 'validate_native_examples.py')
VALIDATE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(VALIDATE)


def passing_report(**extra):
    report = {
        'passed': True,
        'checks': [{'check_name': 'E1:PortUniqueness', 'severity': 'error', 'passed': True}],
        'summary': {'failed_errors': 0},
        'omitted_findings': 0,
        'display_filter': None,
    }
    report.update(extra)
    return report


def completed(report, returncode=0):
    return subprocess.CompletedProcess(['computwin'], returncode, json.dumps(report), '')


class NativeExampleOutcomeTests(unittest.TestCase):
    def test_validate_json_v1_is_read_and_any_other_format_is_rejected(self):
        self.assertEqual(
            VALIDATE.check_outcome(
                completed(passing_report(format='computwin.validate-json/v1')), None),
            'passed')
        for found in (None, 'computwin.validate-json/v2', 'computwin.validation-report/v1', 1):
            report = passing_report() if found is None else passing_report(format=found)
            with self.subTest(format=found), self.assertRaisesRegex(
                    ValueError,
                    f'unsupported validation report format: found {found}, '
                    'accepted computwin.validate-json/v1'):
                VALIDATE.check_outcome(completed(report), None)

    def test_outcome_policy_v1_is_read_and_another_version_is_rejected(self):
        root = Path(__file__).parents[2]
        projects = {'opg256-shared-nics'}
        self.assertEqual(VALIDATE.load_outcomes(root, projects)['opg256-shared-nics']['check_name'],
                         'E2:NicCoverage')
        with tempfile.TemporaryDirectory() as temporary:
            other = Path(temporary)
            (other / 'examples/designs').mkdir(parents=True)
            (other / 'examples/designs/validation-outcomes.json').write_text(json.dumps(
                {'format': 'computwin.native-example-outcomes.v2', 'expected_failures': {}}))
            with self.assertRaisesRegex(
                    ValueError,
                    'unsupported native example outcome policy format: found '
                    'computwin.native-example-outcomes.v2, accepted '
                    'computwin.native-example-outcomes.v1'):
                VALIDATE.load_outcomes(other, projects)


if __name__ == '__main__':
    unittest.main()
