#!/usr/bin/env python3
"""Install a versioned, relocatable HDL toolchain; never overwrite an installation."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import tarfile
import tempfile
import urllib.request

HERE=Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from native_yosys import build_yosys
YOSYS_VERSION="Yosys 0.70 (git sha1 28ba3cb92,"


def sha256(path):
    digest=hashlib.sha256()
    with Path(path).open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024*1024),b""):
            digest.update(chunk)
    return digest.hexdigest()


# Reproducibility rules (RT-ARCH-144). SHA256SUMS, whose digest is the installation
# pin, must depend only on installer inputs:
# 1. The bundled interpreter never writes bytecode during installation or use:
#    every invocation passes -B (-I ignores PYTHON* variables) and child
#    processes get PYTHONDONTWRITEBYTECODE=1. Import-written .pyc bodies differ
#    from run to run, so they would make the pin identify one directory.
# 2. Bytecode is never silently excluded from the manifest. The only .pyc files
#    allowed are those shipped byte-for-byte in the pinned runtime archive;
#    any other bytecode fails the installation.
# 3. pip's generated console scripts (site-packages/bin) embed the absolute
#    staging interpreter path in their shebang and RECORD hashes. They are not
#    package content, are unusable after relocation and are not the product
#    entry points (bin/ launchers are), so they are removed with their RECORD
#    rows. Any other RECORD row outside the target fails the installation.
# 4. The manifest lists every regular file (and file symlink) as
#    "<sha256>  <relative POSIX path>" sorted by path; directory symlinks and
#    escaping symlinks fail the installation.
PYTHON_FLAGS=("-I","-B")


def child_env():
    env={key:value for key,value in os.environ.items() if key!="PYTHONPYCACHEPREFIX"}
    env["PYTHONDONTWRITEBYTECODE"]="1"
    return env


def run(*args, **kwargs):
    return subprocess.check_output([str(arg) for arg in args],text=True,env=child_env(),**kwargs)


def is_bytecode(relative):
    return relative.endswith((".pyc",".pyo")) or "__pycache__" in relative.split("/")


def manifest(root, shipped_bytecode=None):
    """Return SHA256SUMS text for every file under root (rule 4), enforcing rule 2."""
    root=Path(root)
    shipped_bytecode=shipped_bytecode or {}
    resolved_root=root.resolve()
    entries={}
    for directory,directories,files in os.walk(root):
        for name in directories:
            if (Path(directory)/name).is_symlink():
                raise ValueError(f"installed runtime contains a directory symlink {name}")
        for name in files:
            path=Path(directory)/name
            relative=path.relative_to(root).as_posix()
            if "\n" in relative:
                raise ValueError("newline in installed runtime filename")
            if not path.resolve().is_relative_to(resolved_root) or not path.is_file():
                raise ValueError(f"installed runtime contains an escaping or unsupported entry {relative}")
            digest=sha256(path)
            if is_bytecode(relative) and shipped_bytecode.get(relative)!=digest:
                raise ValueError(f"installed runtime contains bytecode not shipped in the pinned archive: {relative}")
            entries[relative]=digest
    return "".join(f"{entries[relative]}  {relative}\n" for relative in sorted(entries))


def drop_console_scripts(site_packages):
    """Remove pip-generated console scripts and their RECORD rows (rule 3)."""
    site_packages=Path(site_packages)
    for record in sorted(site_packages.glob("*.dist-info/RECORD")):
        rows=record.read_text().splitlines(keepends=True)
        kept=[]
        for row in rows:
            if row.startswith("../../bin/"):
                continue
            if row.startswith("../") or row.startswith("/"):
                raise ValueError(f"{record.parent.name} RECORD installs outside the target: {row.strip()}")
            kept.append(row)
        if kept!=rows:
            record.write_text("".join(kept))
    shutil.rmtree(site_packages/"bin",ignore_errors=True)


def install(output, cache=None):
    output=Path(output).absolute()
    if output.exists():
        raise ValueError(f"refusing to overwrite toolchain {output}; install upgrades to a new directory")
    if sys.version_info<(3,12):
        raise ValueError("the toolchain installer requires Python 3.12+; installed tools bundle their own interpreter")
    lock=json.loads((HERE/"python-runtime.json").read_text())
    if lock.get("format") != "computwin.verilog-runtime.v1":
        raise ValueError(f"unsupported Verilog runtime lock format: found {lock.get('format')}, accepted computwin.verilog-runtime.v1")
    provenance=json.loads((HERE/"licenses/provenance.json").read_text())
    if provenance.get("format") != "computwin.toolchain-licenses.v1":
        raise ValueError(f"unsupported toolchain license provenance format: found {provenance.get('format')}, accepted computwin.toolchain-licenses.v1")
    key=f"{platform.system()}-{platform.machine()}"
    if key not in lock["platforms"]:
        raise ValueError(f"unsupported toolchain platform {key}")
    release=lock["platforms"][key]
    output.parent.mkdir(parents=True,exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=".verilog-install-",dir=output.parent) as temporary:
        work=Path(temporary)
        archive=(Path(cache).absolute() if cache else work)/f"python-{release['sha256']}.tar.gz"
        archive.parent.mkdir(parents=True,exist_ok=True)
        if not archive.exists():
            with urllib.request.urlopen(release["url"],timeout=120) as response, archive.open("wb") as target:
                shutil.copyfileobj(response,target)
        if sha256(archive)!=release["sha256"]:
            raise ValueError("Python runtime archive checksum mismatch")
        staged=work/"toolchain"
        staged.mkdir()
        shipped_bytecode={}
        with tarfile.open(archive,"r:gz") as tar:
            for member in tar.getmembers():
                if member.isfile() and is_bytecode(member.name):
                    shipped_bytecode[member.name.removeprefix("./")]=hashlib.sha256(tar.extractfile(member).read()).hexdigest()
            tar.extractall(staged,filter="data")
        python=staged/"python/bin/python3"
        build_yosys(staged, work, cache)
        for name,script in (("tclsh","run_tcl.py"),):
            shutil.copy2(HERE/script,staged/script)
            launcher=staged/"bin"/name
            launcher.write_text('#!/bin/sh\nset -eu\nroot=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)\nexec "$root/python/bin/python3" -I -B "$root/'+script+'" "$@"\n')
            launcher.chmod(0o755)
        shutil.copy2(HERE/"requirements.txt",staged/"requirements.txt")
        shutil.copy2(HERE/"python-runtime.json",staged/"python-runtime.json")
        licenses=staged/"licenses"
        shutil.copytree(HERE/"licenses",licenses,dirs_exist_ok=True)
        shutil.copy2(staged/"python/lib/python3.13/LICENSE.txt",licenses/"Python-LICENSE.txt")
        # Keep original package metadata/licenses in site-packages as well.
        for license_file in (staged/"site-packages").glob("*.dist-info/licenses/*"):
            if license_file.is_file():
                shutil.copy2(license_file,licenses/f"{license_file.parent.parent.name}-{license_file.name}")
        version=run(staged/"bin/yosys","-V").strip()
        if not version.startswith(YOSYS_VERSION):
            raise ValueError(f"unexpected installed elaborator {version}")
        (licenses/"Yosys-LICENSES.txt").write_text(run(staged/"bin/yosys","-Q","-T","-p","license"))
        tcl_script=work/"version.tcl"
        tcl_script.write_text("puts [info patchlevel]\n")
        tcl_version=run(staged/"bin/tclsh",tcl_script).strip()
        packages=[]
        (staged/"toolchain.json").write_text(json.dumps({"format":"computwin.installed-verilog.v1","platform":key,"python":lock["python"],"python_archive_sha256":release["sha256"],"yosys_source_sha256":sha256(HERE/"yosys-source.json"),"yosys":version,"tcl":tcl_version,"packages":packages},sort_keys=True,indent=2)+"\n")
        (staged/"SHA256SUMS").write_text(manifest(staged,shipped_bytecode))
        staged.rename(output)
    return output


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output",type=Path,required=True)
    parser.add_argument("--cache",type=Path)
    args=parser.parse_args()
    print(install(args.output,args.cache))


if __name__=="__main__":
    try:
        main()
    except (OSError,ValueError,subprocess.CalledProcessError) as error:
        print(f"toolchain installation failed: {error}",file=sys.stderr)
        sys.exit(1)
