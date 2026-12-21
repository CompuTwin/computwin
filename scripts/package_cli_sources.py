#!/usr/bin/env python3
"""Create real Cargo source archives and build the CLI from their extracted closure.

Does not publish crates. Uses the reviewed workspace lock and cached third-party
sources with --offline; use cargo fetch --locked beforehand to populate the cache.
"""
import argparse
import copy
import hashlib
import json
from pathlib import Path, PurePosixPath
import shutil
import subprocess
import tarfile


def run(command, log, *, cwd):
    with log.open('wb') as output:
        output.write(('command=' + json.dumps(command) + '\n').encode())
        output.flush()
        result = subprocess.run(command, cwd=cwd, stdout=output, stderr=subprocess.STDOUT)
    if result.returncode:
        raise RuntimeError(f'command failed ({result.returncode}); see {log}')


def extract_package(contents, destination, member, *, use_filter=hasattr(tarfile, "data_filter")):
    """Preflight every entry before extraction, including on Python 3.11.2."""
    root = Path(destination).resolve()
    safe = []
    # Cargo flattens input symlinks. Both paths require regular package data;
    # fallback safety must not depend on an unavailable extraction filter.
    for entry in contents.getmembers():
        if not (entry.isfile() or entry.isdir()):
            raise ValueError(f'non-regular package entry: {entry.name}')
        name = PurePosixPath(entry.name)
        if not name.parts or name.parts[0] != member or '..' in name.parts or name.is_absolute():
            raise ValueError(f'out-of-package entry: {entry.name}')
        if not root.joinpath(*name.parts).resolve().is_relative_to(root):
            raise ValueError(f'package entry follows an escaping path: {entry.name}')
        sanitized = copy.copy(entry)
        sanitized.mode &= 0o755
        # -1 leaves ownership unchanged even on pre-filter tarfile versions;
        # None-valued TarInfo attributes are only supported by newer runtimes.
        sanitized.uid = sanitized.gid = -1
        sanitized.uname = sanitized.gname = ''
        safe.append(sanitized)
    if use_filter:
        contents.extractall(destination, members=safe, filter='data')
    else:
        contents.extractall(destination, members=safe)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output', required=True, type=Path)
    parser.add_argument('--target-dir', required=True, type=Path,
                        help='Cargo build output, outside the checkout')
    parser.add_argument('--allow-dirty', action='store_true')
    args = parser.parse_args()
    root = Path(__file__).resolve().parents[1]
    output, target = args.output.resolve(), args.target_dir.resolve()
    if output.is_relative_to(root) or target.is_relative_to(root):
        parser.error('generated output and target must be outside the source checkout')
    output.mkdir(parents=True, exist_ok=False)
    metadata = json.loads(subprocess.check_output(
        ['cargo', 'metadata', '--no-deps', '--format-version', '1', '--offline'], cwd=root))
    packages = sorted(metadata['packages'], key=lambda item: item['name'])
    command = ['cargo', 'package', '--workspace', '--no-verify', '--exclude-lockfile',
               '--offline', '--target-dir', str(output / 'cargo')]
    if args.allow_dirty:
        command.append('--allow-dirty')
    run(command, output / 'package.log', cwd=root)
    isolated = output / 'extracted'
    isolated.mkdir()
    members, patches, archives = [], [], []
    for package in packages:
        name, version = package['name'], package['version']
        member = f'{name}-{version}'
        archive = output / 'cargo' / 'package' / f'{member}.crate'
        with tarfile.open(archive) as contents:
            extract_package(contents, isolated, member)
        members.append(member)
        patches.append(f'{json.dumps(name)} = {{ path = {json.dumps(member)} }}\n')
        archives.append({'name': name, 'version': version, 'bytes': archive.stat().st_size,
                         'sha256': hashlib.sha256(archive.read_bytes()).hexdigest()})
    (isolated / 'Cargo.toml').write_text(
        '[workspace]\nresolver = "2"\nmembers = ' + json.dumps(members) +
        '\n\n[patch.crates-io]\n' + ''.join(patches))
    shutil.copyfile(root / 'Cargo.lock', isolated / 'Cargo.lock')
    run(['python3', str(root / 'deploy/diag/guard_cargo_target.py'),
         '--source', str(isolated), '--target', str(target)],
        output / 'target-binding.log', cwd=root)
    run(['cargo', 'build', '--manifest-path', str(isolated / 'Cargo.toml'),
         '-p', 'fabric-cli', '--bin', 'computwin', '--locked', '--offline',
         '--target-dir', str(target)], output / 'build.log', cwd=isolated)
    (output / 'SHA256SUMS').write_text(''.join(
        f"{item['sha256']}  cargo/package/{item['name']}-{item['version']}.crate\n"
        for item in archives))
    (output / 'SOURCE').write_text(
        subprocess.check_output(['git', 'rev-parse', 'HEAD'], cwd=root, text=True) +
        'tracked_working_diff_sha256=' + hashlib.sha256(subprocess.check_output(
            ['git', 'diff', '--binary', 'HEAD'], cwd=root)).hexdigest() + '\n' +
        'workspace_lock_sha256=' + hashlib.sha256((root / 'Cargo.lock').read_bytes()).hexdigest() + '\n' +
        'complete_archive_set_sha256=' + hashlib.sha256((output / 'SHA256SUMS').read_bytes()).hexdigest() + '\n' +
        'packaging_script_sha256=' + hashlib.sha256(Path(__file__).read_bytes()).hexdigest() + '\n')
    print(f'PASS: {len(archives)} Cargo archives; isolated locked/offline CLI build; {output}')


if __name__ == '__main__':
    main()
