"""Technical JSON access. No model decisions or implicit constructor I/O."""
import json
import os
from pathlib import Path
import tempfile


def read_json(path):
    def invalid_constant(value):
        raise ValueError(f"JSON number must be finite: {value}")
    return json.loads(Path(path).read_text(), parse_constant=invalid_constant)


def write_json(path, value):
    """Replace a complete JSON document atomically; retain the old file on failure."""
    path = Path(path)
    payload = json.dumps(value, indent=2, allow_nan=False) + '\n'
    temporary = None
    try:
        with tempfile.NamedTemporaryFile(mode='w', encoding='utf-8', dir=path.parent,
                                         prefix=f'.{path.name}.', suffix='.tmp', delete=False) as output:
            temporary = Path(output.name)
            output.write(payload)
        os.replace(temporary, path)
    finally:
        if temporary is not None:
            temporary.unlink(missing_ok=True)
