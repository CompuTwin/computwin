"""Admission for the immutable mesh128 CPU-only execution contract, version 1.

The canonical digest pins both semantics and the source manifest. Exactly one
format and version are accepted; anything else is rejected.
JSON whitespace/key order are immaterial; duplicate keys are never accepted.
"""
import hashlib
import json
from pathlib import Path, PurePosixPath

CONTRACT_FORMAT = 'computwin-riscv-chip-contract'
CONTRACT_VERSION = 1
CONTRACT_SHA256 = '3d521e71b61596c54281f556996d7d5ac9f6d88c412edbc86af72da3fbe1f077'


def _unique_object(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError(f'duplicate contract key: {key}')
        result[key] = value
    return result


def _invalid_constant(value):
    raise ValueError(f'non-finite contract number: {value}')


def _validate(contract):
    if not isinstance(contract, dict):
        raise ValueError('contract must be an object')
    found, version = contract.get('format'), contract.get('version')
    if found != CONTRACT_FORMAT or type(version) is not int or version != CONTRACT_VERSION:
        raise ValueError(f'unsupported chip contract format: found {found} version {version}, '
                         f'accepted {CONTRACT_FORMAT} version {CONTRACT_VERSION}')
    sources = contract.get('sources')
    if not isinstance(sources, list) or not sources:
        raise ValueError('contract sources must be a nonempty list')
    seen = set()
    for source in sources:
        if not isinstance(source, dict) or set(source) != {'path', 'sha256'}:
            raise ValueError('invalid source record')
        path = source['path']
        if (not isinstance(path, str) or not path or '\\' in path
                or PurePosixPath(path).is_absolute()
                or any(part in ('', '.', '..') for part in path.split('/'))):
            raise ValueError('source path must be repository-relative without traversal')
        if path in seen:
            raise ValueError(f'duplicate source path: {path}')
        seen.add(path)
    try:
        canonical = json.dumps(contract, sort_keys=True, separators=(',', ':'),
                               ensure_ascii=True, allow_nan=False).encode('utf-8')
    except (TypeError, ValueError) as error:
        raise ValueError('invalid contract JSON values') from error
    if hashlib.sha256(canonical).hexdigest() != CONTRACT_SHA256:
        raise ValueError('unsupported contract content: shape, ABI, or source identity changed')
    return contract


def load_contract(path):
    """Read and strictly admit the supported version; return its JSON object."""
    try:
        contract = json.loads(Path(path).read_text(encoding='utf-8'),
                              object_pairs_hook=_unique_object,
                              parse_constant=_invalid_constant)
    except (OSError, UnicodeError) as error:
        raise ValueError(f'cannot read chip contract: {path}') from error
    return _validate(contract)


def verify_sources(contract, source_root):
    """Verify pinned source bytes, including archived checkouts without Git.

    The revision is provenance, not a substitute for checking every source byte.
    Symlinks that escape the supplied repository root are rejected.
    """
    _validate(contract)
    _verify_files(contract['sources'], source_root)


def verify_rtl_sources(contract, source_root):
    """Return the checked Verilog inputs for simulation under source_root."""
    _validate(contract)
    rtl = [item for item in contract['sources'] if item['path'].endswith('.v')]
    _verify_files(rtl, source_root)
    return rtl


def _verify_files(sources, source_root):
    root = Path(source_root).resolve()
    for source in sources:
        path = root / source['path']
        try:
            resolved = path.resolve(strict=True)
            if not resolved.is_relative_to(root) or not resolved.is_file():
                raise ValueError(f'source escapes repository or is not a file: {source["path"]}')
            actual = hashlib.sha256(resolved.read_bytes()).hexdigest()
        except (OSError, RuntimeError) as error:
            raise ValueError(f'cannot read source: {source["path"]}') from error
        if actual != source['sha256']:
            raise ValueError(f'source SHA-256 mismatch: {source["path"]}')
