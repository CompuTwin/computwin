#!/usr/bin/env python3
"""RT-ARCH-114 closed-loop and non-vacuity checks for panel-balance/v1.

1. Project every neutral fixture in panel_balance_fixtures.json into TLA+
   constants and require TLC's E4/R4 verdict pair to equal the expected pair
   (the Rust projection of the same fixtures lives in
   crates/fabric-verify/tests/panel_balance_closed_loop.rs).
2. Run the enforcement model, then remove each enforcement guard separately and
   require a counterexample to exactly the matching invariant, plus a witness
   that routed states are reachable.
3. Check E4/R4 traceability: the Rust R4 implementation must not delegate to
   E4, and the formal README / correctness-gap descriptions must state each
   invariant's own meaning. --self-test proves the traceability check rejects
   an alias, swapped descriptions, and one operator mapped to both IDs.

Usage: check_panel_balance_semantics.py [--self-test] [--traceability-only]
"""
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parent
REPO = ROOT.parents[1]
sys.path.insert(0, str(REPO / 'deploy/diag'))
from check_tlc_output import state_counts  # noqa: E402


def tla_end(end):
    if end == 'dev':
        return '<<"dev">>'
    if end == 'remote':
        return '<<"remote">>'
    side, position = end
    if side not in ('front', 'back') or not isinstance(position, int):
        raise SystemExit(f'malformed fixture end {end!r}')
    return f'<<"{side}", {position}>>'


def tla_decl(panel, active_pairs):
    wiring = panel['wiring']
    if wiring is None:
        name, fanout = 'none', 0
    elif isinstance(wiring, dict):
        name, fanout = 'breakout', wiring['breakout']
    else:
        name, fanout = wiring, 0
    (front, front_type), (back, back_type) = panel['front'], panel['back']
    pairs = lambda t: active_pairs.get(t, -1)  # noqa: E731 - unknown stays unknown
    return ('[present |-> {}, duplicate |-> {}, front |-> {}, back |-> {}, '
            'fpairs |-> {}, bpairs |-> {}, wiring |-> "{}", fanout |-> {}]').format(
        'FALSE' if panel.get('absent') else 'TRUE',
        'TRUE' if panel.get('duplicate') else 'FALSE',
        front, back, pairs(front_type), pairs(back_type), name, fanout)


def tla_cables(cables):
    records = [
        '[id |-> {}, ends |-> <<{}>>]'.format(i, ', '.join(tla_end(e) for e in ends))
        for i, ends in enumerate(cables)
    ]
    return '{' + ', '.join(records) + '}'


def run_tlc(module_text, module_name, config, name, logs, extra_modules=()):
    with tempfile.TemporaryDirectory(prefix='panel-balance-') as tmp:
        directory = Path(tmp)
        for extra in extra_modules:
            (directory / extra).write_text((ROOT / extra).read_text())
        spec = directory / f'{module_name}.tla'
        spec.write_text(module_text)
        cfg = directory / 'model.cfg'
        cfg.write_text(config)
        result = subprocess.run([
            os.environ.get('TLC', 'tlc'), str(spec), '-config', str(cfg),
            '-metadir', str(directory / 'states'), '-workers', '1', '-deadlock',
        ], cwd=directory, capture_output=True, text=True,
            timeout=int(os.environ.get('TLC_TIMEOUT', '300')))
    output = result.stdout + result.stderr
    (logs / f'{name}.log').write_text(output)
    errors = re.findall(r'^Error: (.*)$', output, re.M)
    try:
        generated, distinct, _queued = state_counts(output)
    except ValueError:
        generated, distinct = 0, 0
    return result.returncode, errors, output, generated, distinct


def verdict(returncode, errors, output, generated, invariant, name, logs):
    """True when TLC completed without error, False for exactly `invariant`."""
    if returncode == 0 and not errors and \
            'Model checking completed. No error has been found.' in output:
        if generated <= 0:
            raise SystemExit(f'FAIL {name}: vacuous run; inspect {logs / name}.log')
        return True
    if errors and errors[0] == f'Invariant {invariant} is violated.' and 'State 1:' in output:
        return False
    # An empty allocation is complete in the initial state; TLC then reports
    # the violating initial assignment instead of a behavior trace.
    if errors == [f'Invariant {invariant} is violated by the initial state:'] \
            and re.search(r'^(/\\ )?alloc = ', output, re.M):
        return False
    raise SystemExit(f'FAIL {name}: unexpected TLC result {errors}; inspect {logs / name}.log')


def mc_module(name, extends, definitions):
    body = '\n'.join(f'{k} == {v}' for k, v in definitions.items())
    return f'---- MODULE {name} ----\nEXTENDS {extends}\n{body}\n====\n'


def check_fixtures(logs):
    data = json.loads((ROOT / 'panel_balance_fixtures.json').read_text())
    if data.get('semantics') != 'panel-balance/v1':
        raise SystemExit(f"unsupported panel-balance fixture format: found {data.get('semantics')}, accepted panel-balance/v1")
    names = [f['name'] for f in data['fixtures']]
    if len(set(names)) != len(names):
        raise SystemExit('fixture names must be unique')
    pairs_seen = set()
    for fixture in data['fixtures']:
        definitions = {
            'MCDecl': tla_decl(fixture['panel'], data['active_pairs']),
            'MCCables': tla_cables(fixture['cables']),
        }
        module = mc_module('MCPanelBalance', 'PanelBalanceSemantics', definitions)
        actual = {}
        for invariant, key in (('E4AtCompletion', 'E4'), ('R4AtCompletion', 'R4')):
            config = ('SPECIFICATION Spec\nCONSTANTS\nDecl <- MCDecl\nCables <- MCCables\n'
                      f'INVARIANTS\nTypeOK\n{invariant}\n')
            run_name = f'panel-balance-fixture-{fixture["name"]}-{key}'
            result = run_tlc(module, 'MCPanelBalance', config, run_name, logs,
                             ('PanelBalanceSemantics.tla',))
            actual[key] = verdict(*result[:4], invariant, run_name, logs)
        expected = fixture['expect']
        if actual != expected:
            raise SystemExit(f'FAIL fixture {fixture["name"]}: TLC {actual} != expected {expected}')
        pairs_seen.add((expected['E4'], expected['R4']))
        print(f'PASS fixture {fixture["name"]}: E4={actual["E4"]} R4={actual["R4"]}', flush=True)
    # The fixture set must exercise opposite verdict pairs, not only agreement.
    if not {(False, True), (True, False)} <= pairs_seen:
        raise SystemExit('fixtures must include capacity-only and allocation-only mismatches')


ENFORCEMENT_CONFIG = '''SPECIFICATION ESpec
CONSTANTS
Decl <- NoDecl
Cables <- MCNoCables
MaxPositions = 3
Widths = {1, 4, 8}
MaxRoutes = 2
INVARIANTS
'''

MUTATIONS = [
    # (name, pattern, replacement, invariant expected to be violated)
    ('drop_e4_guard', r'/\\ f \* fw = b \* bw\s+\\\* E4 enforcement guard',
     '/\\ TRUE', 'DeclaredE4'),
    ('drop_r4_guard', r'/\\ q \\in Partners\(decl, <<"front", p>>\)\s+\\\* R4 enforcement guard',
     '/\\ TRUE', 'AllocatedR4'),
    ('patch_without_trunk',
     r'alloc\' = alloc \\cup \{\[id \|-> routes, ends \|-> <<<<"dev">>, <<"front", p>>>>\],\s*'
     r'\[id \|-> -1 - routes, ends \|-> <<<<"back", q>>, <<"remote">>>>\]\}',
     'alloc\' = alloc \\cup {[id |-> routes, ends |-> <<<<"dev">>, <<"front", p>>>>]}',
     'AllocatedR4'),
]


def enforcement_module(source):
    module = source.replace('MODULE PanelBalanceEnforcement', 'MODULE MCEnforcement', 1)
    return re.sub(r'^={4,}\s*$', 'MCNoCables == {}\n' + '=' * 77, module, count=1, flags=re.M)


def check_enforcement(logs):
    source = (ROOT / 'PanelBalanceEnforcement.tla').read_text()
    extras = ('PanelBalanceSemantics.tla',)
    for invariant in ('DeclaredE4', 'AllocatedR4'):
        name = f'panel-balance-enforcement-{invariant}'
        result = run_tlc(enforcement_module(source), 'MCEnforcement',
                         ENFORCEMENT_CONFIG + invariant + '\n', name, logs, extras)
        if not verdict(*result[:4], invariant, name, logs):
            raise SystemExit(f'FAIL {name}: enforced model violates {invariant}')
        print(f'PASS {name}: {result[4]} distinct states', flush=True)
    name = 'panel-balance-enforcement-witness'
    result = run_tlc(enforcement_module(source), 'MCEnforcement',
                     ENFORCEMENT_CONFIG + 'NoTwoRoutes\n', name, logs, extras)
    if verdict(*result[:4], 'NoTwoRoutes', name, logs):
        raise SystemExit(f'FAIL {name}: routed states are unreachable (vacuous model)')
    print(f'PASS {name}: two-route state reachable', flush=True)
    for mutation, pattern, replacement, violated in MUTATIONS:
        changed, count = re.subn(pattern, lambda _: replacement, source, flags=re.S)
        if count != 1:
            raise SystemExit(f'mutation {mutation} must apply exactly once (got {count})')
        for invariant in ('DeclaredE4', 'AllocatedR4'):
            name = f'panel-balance-mutation-{mutation}-{invariant}'
            result = run_tlc(enforcement_module(changed), 'MCEnforcement',
                             ENFORCEMENT_CONFIG + invariant + '\n', name, logs, extras)
            holds = verdict(*result[:4], invariant, name, logs)
            if holds == (invariant == violated):
                raise SystemExit(
                    f'FAIL {name}: expected {invariant} '
                    f'{"violated" if invariant == violated else "to hold"}')
        print(f'PASS mutation {mutation}: only {violated} is falsified', flush=True)


def function_body(source, signature):
    start = source.find(signature)
    if start < 0:
        raise ValueError(f'missing {signature}')
    end = source.find('\n}\n', start)
    return source[start:end]


def traceability_errors(invariants_rs, readme, gaps):
    errors = []
    try:
        r4 = function_body(invariants_rs, 'pub fn assert_panel_balance(')
        e4 = function_body(invariants_rs, 'pub fn assert_panel_port_conservation(')
    except ValueError as error:
        return [str(error)]
    if 'assert_panel_port_conservation' in r4 or 'declared_panel_catalog_pair_capacity' in r4 \
            or 'E4_PANEL_PORT_CONSERVATION' in r4:
        errors.append('R4 delegates to or relabels the E4 predicate')
    if 'check_panel_route_allocation' not in r4:
        errors.append('R4 does not evaluate route-allocation evidence')
    if 'R4_PANEL_BALANCE' in e4 or 'check_panel_route_allocation' in e4:
        errors.append('E4 evaluates the R4 predicate')
    readme_line = re.search(r'^- \*\*PanelBalance\*\*.*$', readme, re.M)
    if not readme_line or 'route-allocat' not in readme_line.group(0) \
            or 'active-pair' in readme_line.group(0):
        errors.append('formal README PanelBalance does not state route-allocation balance')
    if 'PanelBalanceSemantics.tla' not in readme:
        errors.append('formal README does not map E4/R4 to PanelBalanceSemantics.tla')
    gap_r4 = re.search(r'^- Panel balance.*$', gaps, re.M)
    if not gap_r4 or 'route-allocat' not in gap_r4.group(0):
        errors.append('correctness-gaps panel balance claim is stale')
    gap_e4 = re.search(r'^- Panel port conservation.*$', gaps, re.M)
    if not gap_e4 or 'declared' not in gap_e4.group(0) or 'E4' not in gap_e4.group(0):
        errors.append('correctness-gaps does not state E4 declared capacity conservation')
    return errors


def read_traceability_inputs():
    return ((REPO / 'crates/fabric-verify/src/invariants.rs').read_text(),
            (ROOT / 'README.md').read_text(),
            (REPO / 'docs/correctness-gaps.md').read_text())


def check_traceability():
    errors = traceability_errors(*read_traceability_inputs())
    if errors:
        raise SystemExit('FAIL traceability: ' + '; '.join(errors))
    print('PASS traceability: E4 and R4 have distinct executable meanings', flush=True)


def self_test():
    invariants_rs, readme, gaps = read_traceability_inputs()
    if traceability_errors(invariants_rs, readme, gaps):
        raise SystemExit('self-test requires a clean baseline')
    r4 = function_body(invariants_rs, 'pub fn assert_panel_balance(')
    alias = invariants_rs.replace(r4, r4 + '\n    assert_panel_port_conservation(def, _connector_catalog)?;', 1)
    readme_line = re.search(r'^- \*\*PanelBalance\*\*.*$', readme, re.M).group(0)
    swapped = readme.replace(readme_line, '- **PanelBalance** — declared front and back '
                             'active-pair capacity is equal per panel')
    e4 = function_body(invariants_rs, 'pub fn assert_panel_port_conservation(')
    one_operator = invariants_rs.replace(e4, e4 + '\n    let _ = check_panel_route_allocation;', 1)
    cases = [('alias R4 to E4', (alias, readme, gaps)),
             ('swap descriptions', (invariants_rs, swapped, gaps)),
             ('one operator for both IDs', (one_operator, readme, gaps))]
    for label, inputs in cases:
        if not traceability_errors(*inputs):
            raise SystemExit(f'FAIL self-test: traceability accepted mutation "{label}"')
        print(f'PASS self-test: rejects {label}', flush=True)


def main():
    if '--self-test' in sys.argv:
        self_test()
        return
    check_traceability()
    if '--traceability-only' in sys.argv:
        return
    logs = Path(os.environ.get('TLC_META_ROOT', REPO / 'target/tlc-states')) / 'panel-balance'
    logs.mkdir(parents=True, exist_ok=True)
    check_fixtures(logs)
    check_enforcement(logs)


if __name__ == '__main__':
    main()
