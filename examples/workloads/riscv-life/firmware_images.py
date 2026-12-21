"""Admit a complete bank-linked firmware set before touching any simulated chip.

Hashes bind the manifest to its images; they are integrity checks, not a claim
that arbitrary firmware is trusted. Execution remains instruction-budgeted.
"""
import hashlib
import json
from pathlib import Path


def _unique(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError(f'duplicate firmware manifest key: {key}')
        result[key] = value
    return result


def load_images(directory):
    """Return images in hardware hart order, accepting only the 128-core ABI."""
    root = Path(directory).resolve(strict=True)
    manifest_path = root / 'manifest.json'
    if (manifest_path.is_symlink() or not manifest_path.is_file()
            or manifest_path.stat().st_size > 1048576):
        raise ValueError('invalid firmware manifest file')
    manifest = json.loads(manifest_path.read_text(), object_pairs_hook=_unique)
    expected = {'format': 'computwin.riscv-life-firmware.v1', 'isa': 'rv32i',
                'abi': 'ilp32', 'bank_bytes': 32768,
                'workload_abi': 'computwin.riscv-life-tile.v1'}
    if not isinstance(manifest, dict):
        raise ValueError('firmware manifest must be an object')
    for key, value in expected.items():
        if type(manifest.get(key)) is not type(value) or manifest[key] != value:
            raise ValueError(f'unsupported firmware {key}: found {manifest.get(key)}, accepted {value}')
    records = manifest.get('images')
    if not isinstance(records, list) or len(records) != 128:
        raise ValueError('firmware requires exactly 128 core images')
    images = [None] * 128
    paths = set()
    for record in records:
        if not isinstance(record, dict):
            raise ValueError('invalid firmware image record')
        core, pc, name = record.get('core'), record.get('reset_pc'), record.get('path')
        if type(core) is not int or not 0 <= core < 128 or images[core] is not None:
            raise ValueError('invalid or duplicate firmware core')
        if type(pc) is not int or pc != core * 32768:
            raise ValueError('firmware reset address does not match bank')
        if not isinstance(name, str) or not name or Path(name).name != name or name in ('.', '..'):
            raise ValueError('firmware image must be a direct child filename')
        path = root / name
        if name in paths or path.is_symlink() or not path.is_file():
            raise ValueError('duplicate, missing, or symlinked firmware image')
        paths.add(name)
        if path.stat().st_size != 32768:
            raise ValueError('firmware image has wrong bank capacity')
        data = path.read_bytes()
        if len(data) != 32768 or hashlib.sha256(data).hexdigest() != record.get('sha256'):
            raise ValueError('firmware image digest mismatch')
        images[core] = data
    return images
