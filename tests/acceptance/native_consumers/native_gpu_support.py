"""Real native project inputs for GPU acceptance; no authored facts are inferred."""
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

from tests.acceptance.native_consumers.support import (
    ROOT, captured_from_seal, recorded, selected_client_bin, stage_sealed_model,
)
from tests.acceptance.native_consumers.test_cpu_template import capture_machine

KNOWN_GPU_PROJECT = 'rack-to-chip-illustrative-gpu'
KNOWN_COMPUTER_SPEC = 'illustrative.gpu-capacity.computer.v1'


def prepare_native_gpu_project(name, directory, *, remove_gpu_count=False):
    project = ROOT / 'examples/designs' / name
    source = directory / 'source'
    source.mkdir(parents=True)
    manifest = json.loads((project / 'design.json').read_text())
    inputs = {}
    removed = 0
    for field in ('sources', 'specifications', 'constraints', 'library_dirs'):
        copied = []
        for index, relative in enumerate(manifest.get(field, [])):
            original = (project / relative).resolve()
            target_name = f'{field}{index}{original.suffix if original.is_file() else ""}'
            target = source / target_name
            if original.is_dir():
                shutil.copytree(original, target)
                paths = [path for path in original.rglob('*') if path.is_file()]
            else:
                shutil.copyfile(original, target)
                paths = [original]
            for path in paths:
                inputs[str(path.relative_to(ROOT))] = hashlib.sha256(path.read_bytes()).hexdigest()
            if field == 'specifications' and remove_gpu_count:
                specifications = json.loads(target.read_text())
                for component in specifications['components']:
                    count_spec = ('configured.nvl72.compute.v1'
                                  if name == 'nvl72-one-rack' else KNOWN_COMPUTER_SPEC)
                    if component['id'] == count_spec:
                        del component['facts']['gpu_count']
                        removed += 1
                target.write_text(json.dumps(specifications))
                with (directory / 'count-omission-inputs.sha256').open('a') as receipt:
                    receipt.write(f'{hashlib.sha256(target.read_bytes()).hexdigest()}  {target_name}\n')
            copied.append(target_name)
        if field in manifest:
            manifest[field] = copied
    if remove_gpu_count:
        assert removed == 1, 'count removal must target exactly the authored positive computer spec'
    (source / 'design.json').write_text(json.dumps(manifest))
    (directory / 'project-inputs.json').write_text(json.dumps(inputs, indent=2))
    return source


def build_native_gpu_project(name, directory, *, remove_gpu_count=False):
    source = prepare_native_gpu_project(name, directory, remove_gpu_count=remove_gpu_count)
    graph = directory / 'native.graph'
    built = recorded([selected_client_bin() / 'computwin', 'build', source / 'design.json',
                      '-o', graph], directory, 'build', cwd=ROOT, timeout=120)
    return built, graph, source


def capture_native_gpu_project(graph, *, owner='rack', include_components=True, kind='nvl'):
    model, sealed = stage_sealed_model(graph)
    result, out = capture_machine(model, graph.parent, owner, kind=kind,
                                  include_components=include_components, timeout=300,
                                  env={**os.environ, 'COMPUTWIN_YOSYS': '/nonexistent/disabled-yosys'})
    if result.returncode == 0:
        captured_from_seal(model, sealed, out)
    return result, out


def infer_native_gpu_capture(capture, output):
    return subprocess.run(
        [sys.executable, '-m', 'examples.workloads', 'infer', str(capture),
         '--mode', 'inference', '--model', str(ROOT / 'examples/llm-topology/model-70b.json'),
         '--launch-map', str(output)],
        cwd=ROOT, capture_output=True, text=True,
        env={**os.environ, 'PYTHONPATH': str(ROOT / 'python/computwin_topology/src')}, timeout=60)


def assert_native_provenance(test, detail, model, inputs, specification_id, source):
    """Check sealed record references and separately retained authoring evidence."""
    from computwin_topology.target import TargetSession

    entity = detail['entity']
    with TargetSession(model, executable=selected_client_bin() / 'computwin', timeout=60) as target:
        inspected = target.query('inspect', entity=entity)
        current = inspected['detail']
        test.assertEqual(current['entity'], entity)
        test.assertEqual(current['producer_origin'], detail['producer_origin'])
        test.assertEqual(current['evidence'], detail['evidence'])
        test.assertTrue(target.verify()['verified'])

    refs = detail['evidence'][0]['source_refs']
    test.assertTrue(refs)
    identity = (inspected['source']['uri'], inspected['source']['sha256'])
    test.assertEqual(identity[0], model.resolve().as_uri())
    test.assertRegex(identity[1], r'^sha256:[0-9a-f]{64}$')
    for reference in refs:
        test.assertEqual((reference['uri'], reference['sha256']), identity)
        test.assertIn(reference['selector']['collection'], ('term.computes', 'term.internal_topology.instances'))
        test.assertRegex(reference['selector']['index'], r'^\d+$')
    origin = detail['producer_origin']
    test.assertEqual(origin['attribution'], 'producer')
    test.assertIn(origin['document']['sha256'], inputs.values())
    origin_refs = detail['evidence'][origin['evidence_index']]['source_refs']
    test.assertEqual(len(origin_refs), 2)
    for reference, collection in zip(origin_refs, ('term.source', 'term.cell'), strict=True):
        test.assertEqual((reference['uri'], reference['sha256']), identity)
        test.assertEqual(reference['selector']['collection'], collection)
    test.assertEqual(origin_refs[0]['selector']['index'], origin['document']['path'])
    test.assertRegex(origin_refs[1]['selector']['index'], r'^\d+$')
    owner = (f"{entity['owner_path']}/{entity['component_id']}"
             if entity['kind'] == 'internal_component' else entity['path'])
    test.assertTrue(owner.startswith(origin_refs[1]['selector']['path'] + '/'))
    specification = current['properties']['specification']
    test.assertEqual(specification['state'], 'known')
    definition = json.loads(specification['value'])
    test.assertEqual(definition['id'], specification_id)
    test.assertEqual(definition['source'], source)
