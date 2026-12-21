"""Functional execution of caller-provided images on one discovered mesh chip.

The caller must obtain the guide and inspection from one trusted native session.
This is an instruction-level simulation, not physical execution or timing.
"""
import hashlib
import json
from pathlib import Path

from discovery import HALL_PROFILE_SHA256, _profile
from rv32 import Chip

GENERIC_FIRMWARE_FORMAT = 'computwin.riscv-generic-firmware.v1'
GUIDE_FORMAT = 'computwin.target-programming-guide.v1'
GUIDE_VERSION = 1


def validate_guide_binding(guide, result, cuts_bytes):
    runtime = guide.get('runtime', {})
    if runtime.get('state') != 'model_validated':
        raise ValueError('runtime guide did not validate the model')
    if guide.get('source') != result.get('source') or guide.get('snapshot') != result.get('snapshot'):
        raise ValueError('guide and capture do not share a snapshot')
    provenance = runtime.get('provenance', {})
    if (provenance.get('profile_sha256') != result.get('execution_profile_sha256') or
            provenance.get('chip_contract_sha256') != result.get('chip_contract_sha256')):
        raise ValueError('runtime profile or chip contract mismatch')
    cuts_digest = None if cuts_bytes is None else 'sha256:' + hashlib.sha256(cuts_bytes).hexdigest()
    if provenance.get('declared_cuts_sha256') != cuts_digest:
        raise ValueError('declared cuts differ from validated guide')


def _unique(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError('duplicate JSON key')
        result[key] = value
    return result


def load_manifest(directory):
    """Load exactly one separately identified, digest-checked image per hart."""
    root = Path(directory).resolve(strict=True)
    manifest_path = root / 'manifest.json'
    if manifest_path.is_symlink() or not manifest_path.is_file() or manifest_path.stat().st_size > 1048576:
        raise ValueError('invalid firmware manifest')
    manifest = json.loads(manifest_path.read_bytes(), object_pairs_hook=_unique)
    found = manifest.get('format') if isinstance(manifest, dict) else None
    if found != GENERIC_FIRMWARE_FORMAT:
        raise ValueError('unsupported generic firmware format: '
                         f'found {found}, accepted {GENERIC_FIRMWARE_FORMAT}')
    records = manifest.get('images')
    if not isinstance(records, list) or len(records) != 128:
        raise ValueError('exactly 128 firmware images required')
    images, paths = [None] * 128, set()
    for record in records:
        if not isinstance(record, dict):
            raise ValueError('invalid image record')
        hart, name = record.get('hart'), record.get('path')
        if type(hart) is not int or not 0 <= hart < 128 or images[hart] is not None:
            raise ValueError('invalid or duplicate hart')
        if (not isinstance(name, str) or not name or Path(name).name != name or
                name in ('.', '..') or name in paths):
            raise ValueError('invalid or duplicate image path')
        path = root / name
        if path.is_symlink() or not path.is_file() or not 0 < path.stat().st_size <= 32768:
            raise ValueError('invalid image file or size')
        data = path.read_bytes()
        if not 0 < len(data) <= 32768 or hashlib.sha256(data).hexdigest() != record.get('sha256'):
            raise ValueError('image digest mismatch')
        images[hart], paths = data, paths | {name}
    return images


def execute_inspected(guide, authority, inspected, entity, images, *, instruction_budget, reads):
    """Execute only a chip selected from the same model-validated session."""
    found, version = guide.get('format'), guide.get('version')
    if found != GUIDE_FORMAT or type(version) is not int or version != GUIDE_VERSION:
        raise ValueError(f'unsupported guide format: found {found} version {version}, '
                         f'accepted {GUIDE_FORMAT} version {GUIDE_VERSION}')
    runtime = guide.get('runtime', {})
    if runtime.get('state') != 'model_validated':
        raise ValueError('runtime guide is not model validated')
    if authority.get('policy_satisfied') is not True:
        raise ValueError('model authority policy is not satisfied')
    if inspected.get('snapshot') != guide.get('snapshot') or inspected.get('status') != 'ok':
        raise ValueError('inspect snapshot or status mismatch')
    detail = inspected.get('detail', {})
    if (not isinstance(entity, dict) or entity.get('kind') != 'internal_component' or
            detail.get('entity') != entity or
            detail.get('properties', {}).get('specification_id', {}).get('state') != 'known' or
            detail['properties']['specification_id'].get('value') != 'riscv.mesh128.chip.v1'):
        raise ValueError('selected chip identity or specification mismatch')
    memory = runtime.get('memory', {})
    if (runtime.get('execution', {}).get('shape') != {'cores': 128, 'nx': 16, 'ny': 8} or
            memory.get('bank_bytes') != 32768 or memory.get('base') != 0 or
            memory.get('limit_exclusive') != 4194304):
        raise ValueError('unsupported chip geometry')
    provenance = runtime['provenance']
    if (provenance.get('profile_sha256') != 'sha256:' + HALL_PROFILE_SHA256 or
            provenance.get('chip_contract_sha256') != _profile(True)['chip_contract_sha256']):
        raise ValueError('unsupported runtime profile or chip contract')
    result = _execute_images(images, instruction_budget, reads)
    result.update({'guide_format': guide['format'], 'source': guide['source'],
                   'snapshot': guide['snapshot'], 'authority': authority,
                   'execution_profile_sha256': provenance['profile_sha256'],
                   'chip_contract_sha256': provenance['chip_contract_sha256'],
                   'chip': {'owner': entity['owner_path'], 'component': entity['component_id']}})
    return result


def _execute_images(images, instruction_budget, reads):
    if type(instruction_budget) is not int or instruction_budget <= 0:
        raise ValueError('instruction budget must be a positive integer')
    if not isinstance(reads, (tuple, list)):
        raise ValueError('reads must be a list of bank ranges')
    for item in reads:
        if (not isinstance(item, (tuple, list)) or len(item) != 3 or
                any(type(n) is not int for n in item) or
                not 0 <= item[0] < 128 or item[1] < 0 or item[2] < 0 or
                item[1] + item[2] > 32768):
            raise ValueError('invalid bank read range')
    chip = Chip(core_count=128, bank_bytes=32768)
    chip.load_images(images)
    execution = chip.run(instruction_budget)
    if execution['reason'] != 'complete':
        raise ValueError(f"execution {execution['reason']}: {execution}")
    if execution['statuses'] != [0x80000000] * 128:
        raise ValueError(f"execution failure statuses: {execution['statuses']}")
    return {
        'format': 'computwin.riscv-generic-run.v1',
        'image_sha256': [hashlib.sha256(image).hexdigest() for image in images],
        'execution': execution,
        'reads': [{'hart': hart, 'offset': offset, 'hex': chip.read_bank(hart, offset, size).hex()}
                  for hart, offset, size in reads],
    }
