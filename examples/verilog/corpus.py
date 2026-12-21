"""Native corpus coverage and the parity report format (RT-ARCH-809).

The analysis of each built example (formulas of its HDL parameters, invariants read from the
model) runs in `crates/fabric-cli/tests/verilog_onboarding.rs` on the stored model; a term build
writes no `system-model.json` (RT-ARCH-1055).
"""
import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ORACLES = ROOT / 'tests/verilog/oracles'
CURRENT_CORPUS_PARITY_FORMAT = 'computwin-native-corpus-parity.v1'
FORMAT = CURRENT_CORPUS_PARITY_FORMAT
SCOPE = 'direct-native-build-analysis-parity'


def require(condition, message):
    if not condition:
        raise ValueError(message)


def admit_current_corpus_parity_format(value) -> bool:
    return value == CURRENT_CORPUS_PARITY_FORMAT


def load_report(report: dict) -> dict:
    """Admit a current corpus parity report. The caller keeps the original."""
    require(isinstance(report, dict), 'native corpus parity report must be an object')
    require(admit_current_corpus_parity_format(report.get('format')),
            'unsupported native corpus parity format: found '
            f"{report.get('format')}, accepted {CURRENT_CORPUS_PARITY_FORMAT}")
    require(report.get('scope') == SCOPE, 'native corpus parity scope mismatch')
    examples = report.get('examples')
    require(isinstance(examples, list) and examples, 'native corpus parity report has no examples')
    for example in examples:
        require(isinstance(example, dict)
                and example.get('system_model_parity') is True
                and isinstance(example.get('source'), str) and example['source'],
                'native corpus parity example mismatch')
    return report


def write_json(path, value):
    path.write_text(json.dumps(value, indent=2, allow_nan=False) + '\n')


def discover(root):
    return sorted(p.relative_to(root).as_posix()
                  for p in (root / 'examples/designs').glob('*/design.v'))


def check_coverage(root, entries):
    require(entries == discover(root), 'native corpus coverage mismatch')
