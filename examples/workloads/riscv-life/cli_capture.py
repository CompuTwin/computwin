"""Build a Life consumer capture from scoped CLI/SDK exports.

Bulk records remain in files and are copied incrementally; the agent receives
only counts and identities. No model JSON or HDL source is interpreted here.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import tempfile

from computwin_topology.target import TargetSession


def _write_records(output, source: Path, receipt: dict, *, first: bool = True) -> int:
    digest = hashlib.sha256()
    count = 0
    size = 0
    with source.open('rb') as records:
        for line in records:
            digest.update(line)
            size += len(line)
            value = json.loads(line)
            if not isinstance(value, dict):
                raise ValueError('export record is not an object')
            if not first:
                output.write(',')
            output.write(json.dumps(value, ensure_ascii=False, separators=(',', ':')))
            first = False
            count += 1
    if (size != receipt['bytes'] or count != receipt['records']
            or digest.hexdigest() != receipt['sha256']):
        raise ValueError('export bytes do not match receipt')
    return count


def capture_model(source: Path, destination: Path, *, executable: str = 'computwin') -> dict:
    """Write one complete, snapshot-bound capture without overwriting files."""
    source, destination = Path(source), Path(destination)
    if destination.exists():
        raise FileExistsError(destination)
    destination.parent.mkdir(parents=True, exist_ok=True)
    temp_path = None
    try:
        with tempfile.TemporaryDirectory(prefix='life-export-', dir=destination.parent) as scratch:
            scratch = Path(scratch)
            with TargetSession(source, executable=executable) as target:
                summary = target.describe()
                selections = [('details', 'device'), ('components', 'internal_component'),
                              ('connections', 'relation')]
                exports = [(name, scratch / f'{name}.jsonl', target.export([kind], scratch / f'{name}.jsonl'))
                           for name, kind in selections]
                temporary = tempfile.NamedTemporaryFile(
                    mode='w', encoding='utf-8', dir=destination.parent,
                    prefix='.life-capture-', delete=False,
                )
                temp_path = Path(temporary.name)
                counts = {}
                with temporary as output:
                    metadata = {'version': 1, 'strategy': 'rack', **{
                        key: summary[key] for key in ('source', 'snapshot', 'coverage', 'authority')
                    }, 'capture_receipts': [receipt for _, _, receipt in exports]}
                    output.write(json.dumps(metadata, ensure_ascii=False, separators=(',', ':'))[:-1])
                    for name, path, receipt in exports:
                        output.write(',' + json.dumps(name) + ':[')
                        counts[name] = _write_records(output, path, receipt)
                        output.write(']')
                    output.write('}')
        # Publish only after exports are verified and the session closes cleanly.
        os.link(temp_path, destination)
        return {'output': str(destination), 'counts': counts,
                'snapshot': summary['snapshot']}
    finally:
        if temp_path is not None:
            temp_path.unlink(missing_ok=True)



def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--model', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--computwin', default='computwin')
    args = parser.parse_args()
    print(json.dumps(capture_model(args.model, args.output, executable=args.computwin)))


if __name__ == '__main__':
    main()
