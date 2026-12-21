"""Technical file and subprocess boundaries for the local experiment."""
import json
import subprocess


def read_json(path):
    return json.loads(path.read_text())


def write_json(path, data):
    path.write_text(json.dumps(data, indent=2) + '\n')


def run_logged(command, name, out):
    result = subprocess.run(command, text=True, capture_output=True)
    (out / (name + '.stdout.log')).write_text(result.stdout)
    (out / (name + '.stderr.log')).write_text(result.stderr)
    write_json(out / (name + '.command.json'), {'argv': command, 'exit_code': result.returncode})
    result.check_returncode()
    return result.stdout
