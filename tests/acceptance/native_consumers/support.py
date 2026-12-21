"""Local compiler and evidence support shared by the native acceptance workflows."""
import json
import os
from pathlib import Path
import shutil
import signal
import time
import subprocess
import tempfile
from scripts.verify_toolkit import sealed_model_files

ROOT = Path(__file__).resolve().parents[3]
SOURCE = ROOT / 'examples/mpi-mapping/main.c'
JSON_SOURCE = SOURCE.parent / 'vendor/yyjson/yyjson.c'


def selected_client_bin():
    """Use the same native candidate as the suite's bundle-based refusal tests."""
    bundle = os.environ.get('COMPUTWIN_NATIVE_BUNDLE')
    override = os.environ.get('COMPUTWIN_GPU_CLIENT_BIN_DIR')
    if bundle:
        expected = Path(bundle).expanduser().resolve() / 'bin'
        expected = expected.resolve()
        if override and Path(override).expanduser().resolve() != expected:
            raise AssertionError(
                'Native acceptance must use the same candidate as COMPUTWIN_NATIVE_BUNDLE/bin')
        return expected
    return Path(override or ROOT / 'target/debug').expanduser().resolve()



def evidence_directory(prefix):
    parent = os.environ.get('COMPUTWIN_EVIDENCE_DIR')
    if parent:
        Path(parent).mkdir(parents=True, exist_ok=True)
    directory = Path(tempfile.mkdtemp(prefix=prefix, dir=parent))
    # Kubernetes fsGroup parents can propagate setgid even with a 0700 request.
    directory.chmod(0o700)
    return directory


def stage_sealed_model(graph):
    """Copy only the published model and its matching integrity seal."""
    published, sealed = sealed_model_files(graph)
    detached = graph.parent / 'detached.graph'
    (detached / 'trust').mkdir(parents=True)
    for relative in sealed:
        shutil.copyfile(graph / relative, detached / relative)
    model = detached / published.name
    assert sealed_model_files(detached) == (model, sealed)
    return model, sealed


def captured_from_seal(model, sealed, out):
    assert sealed_model_files(model.parent) == (model, sealed)
    capture = json.loads(out.read_text())
    assert capture['source']['kind'] == 'system_model'
    assert capture['source']['uri'] == model.resolve().as_uri()
    assert capture['source']['sha256'] == 'sha256:' + sealed[model.name]
    return capture


def _process_snapshot():
    """POSIX runner census; start time prevents signaling a reused process ID."""
    result = subprocess.run(['ps', '-axo', 'pid=,ppid=,rss=,lstart='],
                            capture_output=True, text=True, check=True)
    rows = {}
    for line in result.stdout.splitlines():
        fields = line.split(None, 3)
        if len(fields) == 4:
            pid, parent, rss = map(int, fields[:3])
            rows[pid] = (parent, rss * 1024, fields[3])
    return rows


def recorded(argv, directory, name, **kwargs):
    """Run with durable output, sampled tree RSS, and owned-child timeout cleanup."""
    argv = list(map(str, argv))
    directory = Path(directory)
    timeout = kwargs.pop('timeout', None)
    started = time.monotonic()
    tracked, peak = {}, 0
    timed_out = False
    interruption = None
    stdout_path, stderr_path = (directory / f'{name}.{stream}.log'
                                for stream in ('stdout', 'stderr'))
    with stdout_path.open('w') as stdout, stderr_path.open('w') as stderr:
        process = subprocess.Popen(argv, stdout=stdout, stderr=stderr,
                                   start_new_session=True, **kwargs)

        def sample():
            nonlocal peak
            rows = _process_snapshot()
            owned = {pid for pid, identity in tracked.items()
                     if pid in rows and rows[pid][2] == identity}
            if process.pid in rows and process.pid not in tracked:
                owned.add(process.pid)
            while True:
                descendants = {pid for pid, row in rows.items() if row[0] in owned}
                expanded = owned | descendants
                if expanded == owned:
                    break
                owned = expanded
            for pid in owned:
                tracked[pid] = rows[pid][2]
            peak = max(peak, sum(rows[pid][1] for pid in owned))
            return owned

        try:
            while process.poll() is None:
                sample()
                remaining = None if timeout is None else timeout - (time.monotonic() - started)
                if remaining is not None and remaining <= 0:
                    timed_out = True
                    break
                try:
                    process.wait(timeout=min(0.1, remaining) if remaining is not None else 0.1)
                except subprocess.TimeoutExpired:
                    pass
        except BaseException as error:
            interruption = error
        finally:
            # Workers may own separate process groups. Follow actual descendants,
            # retain start identities, and reap them even after parent exit.
            for sig, grace in ((signal.SIGTERM, 1.0), (signal.SIGKILL, 1.0)):
                alive = sample()
                for pid in alive:
                    try:
                        os.kill(pid, sig)
                    except ProcessLookupError:
                        pass
                end = time.monotonic() + grace
                while alive and time.monotonic() < end:
                    process.poll()
                    time.sleep(0.02)
                    alive = sample()
                if not alive:
                    break
            process.wait()
    out, err = stdout_path.read_text(), stderr_path.read_text()
    elapsed = time.monotonic() - started
    (directory / (name + '.command.json')).write_text(json.dumps({
        'argv': argv, 'exit_code': process.returncode,
        'cwd': str(kwargs.get('cwd', Path.cwd())), 'timed_out': timed_out,
        'elapsed_seconds': elapsed, 'peak_process_tree_rss_bytes': peak,
        'interruption': None if interruption is None else type(interruption).__name__,
        'rss_measurement': 'sampled POSIX ps RSS sum; shared pages may be counted more than once',
        'sample_interval_seconds': 0.1, 'tracked_process_count': len(tracked),
    }, indent=2) + '\n')
    if interruption is not None:
        raise interruption
    if timed_out:
        raise subprocess.TimeoutExpired(argv, timeout, output=out, stderr=err)
    return subprocess.CompletedProcess(argv, process.returncode, out, err)


def compile_mapping(directory):
    compiler = shutil.which('mpicc')
    if compiler is None:
        raise AssertionError('mpicc is required; install an MPI development toolchain in the selected environment')
    binary = directory / 'mapping-program'
    result = recorded([compiler, '-O2', '-std=c11', '-Wall', '-Werror',
                       '-o', binary, SOURCE, JSON_SOURCE], directory, 'compile', timeout=120)
    if result.returncode:
        raise AssertionError(result.stderr)
    return binary
