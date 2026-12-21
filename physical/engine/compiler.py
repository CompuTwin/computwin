"""Invoke the native checked-design compiler and atomic snapshot publisher."""
import os
import subprocess
import sys
from pathlib import Path


class BuildError(ValueError):
    def __init__(self, process):
        self.stdout = process.stdout
        self.stderr = process.stderr
        super().__init__((self.stdout + self.stderr).strip() or "design build failed")


def compile_design(manifest, output, *, constraints="strict"):
    process = subprocess.run(
        [os.environ.get("COMPUTWIN_BIN", "computwin"), "build", manifest,
         "-o", output, "--constraints", constraints], capture_output=True, text=True)
    if process.returncode:
        raise BuildError(process)
    if "COMPUTWIN_STAGE_TIMING" in os.environ:
        sys.stderr.write(process.stderr)
    return Path(output) / "model.sqlite"
