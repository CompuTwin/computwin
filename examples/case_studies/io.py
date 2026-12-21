"""Technical file, source-record and subprocess I/O; no use-case decisions."""
import json
import subprocess
from pathlib import Path
import tempfile


def read_json(path):
    return json.loads(path.read_text())


def write_json(path, value):
    path.write_text(json.dumps(value, indent=2) + '\n')


def read_text(path):
    return path.read_text()


def write_text(path, value):
    path.write_text(value)


def create_run_directory(parent, prefix='run-'):
    parent.mkdir(parents=True, exist_ok=True)
    return Path(tempfile.mkdtemp(prefix=prefix, dir=parent))


def ensure_directory(path):
    path.mkdir(parents=True, exist_ok=True)


def command(argv, out, name, env=None):
    result = subprocess.run([str(arg) for arg in argv], text=True, capture_output=True, env=env)
    (out / (name + '.stdout.log')).write_text(result.stdout)
    (out / (name + '.stderr.log')).write_text(result.stderr)
    write_json(out / (name + '.command.json'), {'argv': [str(arg) for arg in argv], 'exit_code': result.returncode})
    result.check_returncode()
    return result.stdout


def source_record(root):
    return {'path': str(root),
            'commit': subprocess.check_output(['git', '-C', str(root), 'rev-parse', 'HEAD'], text=True).strip(),
            'status': subprocess.check_output(['git', '-C', str(root), 'status', '--porcelain'], text=True)}


def write_cost_plot(records, destination):
    """Technical figure serialization; domain metrics are supplied by the caller."""
    import matplotlib
    matplotlib.use('Agg')
    import matplotlib.pyplot as plt
    import numpy as np
    labels = [r['id'] for r in records]
    values = [r['after'] / r['before'] if r['before'] else 1 for r in records]
    positions = np.arange(len(records))
    fig, ax = plt.subplots(figsize=(9, 5), layout='constrained')
    ax.barh(positions + 0.16, np.ones(len(records)), 0.3, label='Baseline', color='#b7c2ce')
    ax.barh(positions - 0.16, values, 0.3, label='Candidate', color='#277e9d')
    ax.set_yticks(positions, labels); ax.invert_yaxis(); ax.set_xlim(0, 1.15)
    ax.set_xlabel('Defined cost / baseline cost (different units by case; not target speedup)')
    ax.set_title('Model and algorithm costs in the recorded case studies')
    ax.legend(loc='upper right', bbox_to_anchor=(1.0, -0.15), ncol=2)
    for i, record in enumerate(records):
        ax.text(1.02, i, f"{record['reduction']:.1%} less", va='center', fontsize=9)
    fig.savefig(destination)
    fig.savefig(destination.with_suffix('.png'), dpi=120)
    plt.close(fig)
