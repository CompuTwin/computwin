"""Run caller firmware on one model-validated mesh chip (functional simulation)."""
import argparse
import json
import os
from pathlib import Path
import tempfile


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--model', type=Path, required=True)
    parser.add_argument('--computwin', default='computwin')
    parser.add_argument('--owner', required=True)
    parser.add_argument('--component', required=True)
    parser.add_argument('--firmware', type=Path, required=True)
    parser.add_argument('--reads', type=Path, required=True,
                        help='JSON array of [hart, byte offset, byte length]')
    parser.add_argument('--declared-cuts', type=Path)
    parser.add_argument('--instruction-budget', type=int, required=True)
    parser.add_argument('--output', type=Path, required=True)
    args = parser.parse_args()

    from computwin_topology.target import TargetSession
    from generic_program import execute_inspected, load_manifest, validate_guide_binding

    if args.output.exists():
        raise FileExistsError(args.output)
    images = load_manifest(args.firmware)
    reads = json.loads(args.reads.read_text())
    cuts_bytes = args.declared_cuts.read_bytes() if args.declared_cuts else None
    args.output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='generic-run-', dir=args.output.parent) as temporary:
        root = Path(temporary)
        with TargetSession(args.model, executable=args.computwin) as target:
            guide = target.guide(runtime_contract='riscv-hall-life-v1',
                                 declared_cuts=args.declared_cuts)
            if guide.get('runtime', {}).get('state') != 'model_validated':
                raise ValueError('runtime guide did not validate the model')
            summary = target.describe()
            if guide['source'] != summary['source'] or guide['snapshot'] != summary['snapshot']:
                raise ValueError('guide and capture do not share a snapshot')
            entity = {'kind': 'internal_component', 'owner_path': args.owner,
                      'component_id': args.component}
            inspected = target.query('inspect', entity=entity)
            result = execute_inspected(guide, summary['authority'], inspected, entity, images,
                                       instruction_budget=args.instruction_budget, reads=reads)
            validate_guide_binding(guide, result, cuts_bytes)
            target.verify()
        result_path = root / 'result.json'
        result_path.write_text(json.dumps(result, separators=(',', ':')) + '\n')
        os.link(result_path, args.output)
    print(json.dumps({'result': str(args.output), 'scope': 'functional simulation'}))


if __name__ == '__main__':
    main()
