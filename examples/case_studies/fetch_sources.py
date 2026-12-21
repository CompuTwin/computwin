"""Explicit source-download command; the case-study runner never downloads code."""
import argparse
from pathlib import Path
import tempfile
from .io import command, read_json, source_record, write_json


def execute(parent):
    """Process: fetch isolated sparse source checkouts and retain every outcome."""
    parent.mkdir(parents=True, exist_ok=True)
    out = Path(tempfile.mkdtemp(prefix='sources-', dir=parent))
    print('Source directory:', out, flush=True)
    specs = read_json(Path(__file__).with_name('upstream.json'))
    sources = []
    try:
        for spec in specs:
            destination = out / spec['name']
            command(['git', 'clone', '--depth', '1', '--filter=blob:none', '--sparse', spec['repository'], destination],
                    out, spec['name'] + '-clone')
            command(['git', '-C', destination, 'sparse-checkout', 'set', '--no-cone', *spec['paths']],
                    out, spec['name'] + '-sparse')
            command(['git', '-C', destination, 'fetch', '--depth', '1', 'origin', spec['commit']],
                    out, spec['name'] + '-revision')
            command(['git', '-C', destination, 'checkout', '--detach', spec['commit']],
                    out, spec['name'] + '-checkout')
            sources.append({**spec, **source_record(destination)})
            print(spec['name'], 'ready', flush=True)
    except Exception as error:
        write_json(out / 'checkpoint.json', {'status': 'failed', 'completed_sources': sources,
                                           'error_type': type(error).__name__, 'error': str(error)})
        raise
    write_json(out / 'sources.json', sources)
    print('Manifest:', out / 'sources.json', flush=True)
    return out


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--directory', type=Path, default=Path('build/case-study-sources'))
    args = parser.parse_args()
    execute(args.directory.resolve())


if __name__ == '__main__':
    main()
