"""The GPU walkthrough must consume engine output and retain exact GPU identities."""
import html
import json
from pathlib import Path
import re
import shlex
import unittest

ROOT = Path(__file__).resolve().parents[2]


def code_blocks(page):
    return [html.unescape(code) for code in re.findall(r'<pre(?: [^>]*)?><code>(.*?)</code></pre>', page, re.S)]


class WikiGpuClient(unittest.TestCase):
    def test_published_recording_uses_native_projects_and_preserves_numerical_results(self):
        assets = ROOT / 'docs/wiki/assets'
        recording = json.loads((assets / 'demonstration.json').read_text())
        self.assertEqual(recording['source'], 'examples/designs/{numa,numa-interleaved}')
        self.assertEqual(recording['status'], 'passed')
        self.assertEqual(recording['shape'], [64, 8, 8])
        original, interleaved = recording['cases']
        self.assertEqual([original['machine'], interleaved['machine']], ['numa', 'numa-interleaved'])
        expected_vectors = [
            {'case': 0, 'sum_eighths': 611392, 'weighted_sum_eighths': 10017352224},
            {'case': 1, 'sum_eighths': -9185, 'weighted_sum_eighths': 168861371},
            {'case': 2, 'sum_eighths': 120, 'weighted_sum_eighths': 1960008},
        ]
        for case, baseline in ((original, 37440), (interleaved, 5184)):
            with self.subTest(machine=case['machine']):
                result = case['result']
                self.assertEqual(result['numerical_cases'], expected_vectors)
                self.assertTrue(result['all_outputs_equal'])
                self.assertEqual(result['baseline_cross_socket_bytes'], baseline)
                self.assertEqual(result['optimized_cross_socket_bytes'], 5184)
                self.assertEqual(result['assignments_examined'], 70)
                self.assertEqual(result['physical_numa_binding'], 'not_performed')
                self.assertEqual(case['inspected_components'], 17)
                self.assertEqual(case['native_calls'][0], 'computwin_resolve_machine')
                self.assertEqual(case['native_calls'][-1], 'computwin_release_machine')
                facts = json.loads((assets / (case['machine'] + '-facts.json')).read_text())
                self.assertEqual(facts['domains'], case['facts'])
        self.assertNotEqual(original['result']['partition_to_domain'],
                            interleaved['result']['partition_to_domain'])

    def test_capture_uses_built_output_with_components(self):
        page = (ROOT / 'docs/wiki/datacenter.html').read_text()
        blocks = code_blocks(page)
        self.assertTrue(blocks)
        for block in blocks:
            self.assertNotRegex(block, r'--machine\s+\S+\.(?:v|yaml)(?:\s|$)',
                                'clients must consume the built system model')
        commands = [shlex.split(line) for block in blocks
                    for line in block.replace('\\\n', ' ').splitlines() if line.strip()]
        builds = [cmd for cmd in commands if cmd[:6] == ['cargo', 'run', '-p', 'fabric-cli', '--', 'build']]
        captures = [cmd for cmd in commands if cmd[:2] == ['node', 'scripts/capture_machine.mjs']]
        self.assertEqual(len(builds), 1)
        self.assertEqual(len(captures), 1)
        build, capture = builds[0], captures[0]
        source = build[6]
        self.assertEqual(source, 'examples/designs/nvl72-one-rack/design.v')
        self.assertTrue((ROOT / source).is_file())
        output = build[build.index('-o') + 1]
        self.assertEqual(capture[capture.index('--machine') + 1], output + '/model.sqlite')
        self.assertEqual(capture[capture.index('--root') + 1], output)
        self.assertEqual(capture[capture.index('--owner') + 1], 'DC/HALL/ROW_0/RACK_0')
        self.assertEqual(capture[capture.index('--kind') + 1], 'nvl')
        self.assertIn('--include-components', capture)
        self.assertLess(commands.index(build), commands.index(capture))
        self.assertIn('DC/HALL/compute_budget/rows[0]/row/computes[0]/unit', page)
        self.assertNotIn('DC.HALL.ROW_0', page)

    def test_historical_replay_links_to_current_authored_scope(self):
        page = (ROOT / 'docs/wiki/case-rack-aggregation.html').read_text()
        self.assertIn('DC/HALL/compute_budget/rows[0]/row/computes[0]/unit', page)
        self.assertNotIn('DC.HALL.ROW_0.RACK_0', page)
        self.assertIn('24-rack replay', page)
        self.assertIn('192 configured compute devices', page)

    def test_video_capture_uses_system_model_owner(self):
        script = (ROOT / 'docs/wiki/walkthrough.js').read_text()
        self.assertNotIn('--machine numa.yaml', script)
        self.assertIn('--machine numa.graph/model.sqlite', script)
        self.assertIn('--owner host', script)
        self.assertNotIn('Lab.A.machine.host', script)

    def test_mapping_uses_exact_gpu_identity_and_component_capacity(self):
        page = (ROOT / 'docs/wiki/datacenter.html').read_text()
        self.assertIn('computwin-launch-mapping-v1', page)
        self.assertNotIn('computwin-launch-mapping-v2', page)
        for field in ('owner_path', 'component_id', 'rack_id', 'capacity_bytes'):
            self.assertIn(f'<code>{field}</code>', page)
        self.assertNotIn('<code>gpu_slot</code>', page)
        self.assertIn('explicit ASIC forwarding', page)
        self.assertIn('GPU component', page)
        validation = (ROOT / 'docs/wiki/model-validation.html').read_text()
        self.assertNotIn('configured_gpu_memory_bytes', validation)
        self.assertIn('capacity_bytes', validation)
        self.assertIn('owner_path', validation)
        self.assertIn('component_id', validation)


if __name__ == '__main__':
    unittest.main()
