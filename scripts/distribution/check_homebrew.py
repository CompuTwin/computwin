"""Install the candidate on the ephemeral Mac and identify the exact tested formula."""
import hashlib
import os
from pathlib import Path
import re
import subprocess
import sys


def check_install(version):
    name = f"computwin-{version}-aarch64-apple-darwin.tar.gz"
    file = (Path("dist") / name).resolve(strict=True)
    with file.open("rb") as src:
        digest = hashlib.file_digest(src, "sha256").hexdigest()
    tap = subprocess.check_output(["brew", "--repository", "computwin/tap"], text=True).strip()
    formula = Path(tap) / "Formula/computwin.rb"
    original = formula.read_bytes()
    url = f"https://github.com/CompuTwin/computwin/releases/download/v{version}/{name}"
    fields = f'  url "{url}"\n  version "{version}"\n  sha256 "{digest}"'
    tested, count = re.subn(
        r'^  url "[^"\n]+"\n  version "[^"\n]+"\n  sha256 "[0-9a-f]{64}"$',
        fields, original.decode(), flags=re.MULTILINE)
    if count != 1:
        raise ValueError("Unexpected formula format")
    # The release is still private to this job. Only the download location changes.
    try:
        formula.write_text(tested.replace(url, file.as_uri(), 1))
        subprocess.run(["brew", "install", "computwin/tap/computwin"], check=True)
        subprocess.run(["brew", "test", "computwin/tap/computwin"], check=True)
        installed = subprocess.check_output(["computwin", "--version"], text=True).strip()
        if installed != f"computwin {version}":
            raise ValueError(f"Unexpected installed version {installed}")
    finally:
        formula.write_bytes(original)
    with open(os.environ["GITHUB_OUTPUT"], "a") as out:
        print("formula=" + hashlib.sha256(tested.encode()).hexdigest(), file=out)


if __name__ == "__main__":
    check_install(sys.argv[1])
