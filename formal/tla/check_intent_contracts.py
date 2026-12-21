#!/usr/bin/env python3
"""Require concrete counterexamples for rejected feasible tier inputs.

RT-ARCH-077 also requires the IntentExpansion minimality theorem to stay
scoped, and concrete TierSelection witnesses where production obligations
raise a count above its arithmetic ceiling.
"""
import json
import os
from pathlib import Path
import re

from check_allocation_contracts import run

ROOT = Path(__file__).resolve().parent


def main():
    logs = Path(os.environ.get('TLC_META_ROOT', ROOT.parents[1] / 'target/tlc-states'))
    logs.mkdir(parents=True, exist_ok=True)
    source = (ROOT / 'IntentExpansion.tla').read_text()
    config = (ROOT / 'IntentExpansion.cfg').read_text()
    # A singleton input makes the entire static counterexample deterministic.
    for name, value in [('PortChoices', '{4}'), ('OversubChoices', '{100}'),
                        ('EndpointChoices', '{2}'), ('NicChoices', '{1}')]:
        config, count = re.subn(name + r' = \{[^}]+\}', name + ' = ' + value, config)
        if count != 1:
            raise SystemExit(f'Cannot bind {name} exactly once')
    shared = {'ports': '<<4, 4>>', 'oversub': '<<100, 100>>',
              'endpoints': '2', 'nics': '1', 'rejected': 'TRUE', 'done': 'TRUE'}
    mutations = [
        ('zero_downlinks', r'ELSE \(pf\[t\] \* os\[t\]\) \\div \(os\[t\] \+ 100\)',
         'ELSE 0', {'demand': '<<2, 0>>', 'downlink': '<<0, 4>>',
                    'uplink': '<<4, 0>>', 'count': '<<0, 0>>'}),
        ('reject_every_candidate', r'rej == badPorts \\/ badSplit',
         'rej == TRUE', {'demand': '<<2, 2>>', 'downlink': '<<2, 4>>',
                         'uplink': '<<2, 0>>', 'count': '<<1, 1>>'}),
    ]
    for name, pattern, replacement, state in mutations:
        changed, count = re.subn(pattern, lambda _: replacement, source)
        if count != 1:
            raise SystemExit(f'Mutation {name} must apply exactly once (got {count})')
        run('IntentExpansion', changed, config, 'intent-mutation-' + name, logs,
            'RejectionJustified', initial_variables=shared | state)


TIER_SELECTION_BASE = """SPECIFICATION Spec
CONSTANTS
    DemandChoices <- WitnessDemands
    LatticeChoices <- WitnessLattices
    LeafDown = 4
    LeafUp = 2
    LeafPorts = 6
    SpineDown = 6
    SpinePorts = 6
    MaxLeaf = 6
    MaxSpine = 3
    PlacementChoices = {{"{placement}"}}
    RackMultipleChoices = {{{k}}}
    MinimumChoices = {{{minimum}}}
    PreferenceChoices = {{{prefer}}}
    TopologyChoices = {{"{topology}"}}
    ExactCount = 3
    ExactReserved = 1
    DfSwitchesPerGroup = 2
    DfInterGroupLinks = 1
    DfMaxGroups = 3
INVARIANTS
    {invariant}
"""

AUTO = '<<1, 6, 1>>'

# name, demand, lattice, placement, k, minimum, prefer, selected leaf, spine, topology.
# The topology column is last so the Rust refinement test's row binding
# (`, {prefer}, <<leaf>>, <<spine>>`) stays exact.
TIER_SELECTION_WITNESSES = [
    ('isolated_rack_multiple', '<<6, 6>>', AUTO, 'isolated', 3, 1, 0, '<<3, 3>>', '<<1, 1>>',
     'clos'),
    ('stepped_range_skips_ceiling', '<<5, 3>>', '<<1, 5, 3>>',
     'none', 1, 1, 0, '<<4, 1>>', '<<2, 1>>', 'clos'),
    ('fixed_count_nonminimal', '<<6, 6>>', '<<3, 3, 1>>',
     'none', 1, 1, 0, '<<3, 3>>', '<<1, 1>>', 'clos'),
    ('preference_selects_feasible_value', '<<6, 6>>', '<<2, 5, 1>>',
     'none', 1, 1, 3, '<<3, 3>>', '<<1, 1>>', 'clos'),
    ('preference_raises_auto_count', '<<6, 6>>', AUTO, 'none', 1, 1, 3, '<<3, 3>>', '<<1, 1>>',
     'clos'),
    ('shared_balanced_ownership', '<<12, 2>>', AUTO, 'shared', 1, 1, 0, '<<3, 2>>', '<<1, 1>>',
     'clos'),
    ('minimum_switches_per_scope', '<<5, 3>>', AUTO, 'shared', 1, 5, 0, '<<3, 2>>', '<<1, 1>>',
     'clos'),
    ('exact_topology_count', '<<6, 6>>', AUTO, 'none', 1, 1, 0, '<<3, 3>>', '<<0, 0>>',
     'exact'),
    ('dragonfly_groups_and_global_ports', '<<6, 6>>', AUTO, 'none', 1, 1, 0, '<<4, 4>>',
     '<<0, 0>>', 'dragonfly'),
]

# Bounded inputs whose complete feasible set is empty.
# name, demand, lattice, placement, k, minimum, prefer, topology
TIER_SELECTION_REJECTIONS = [
    ('fixed_count_below_capacity', '<<6, 6>>', '<<1, 1, 1>>', 'none', 1, 1, 0, 'clos'),
    ('dragonfly_count_outside_isolated_multiple', '<<6, 6>>', AUTO, 'isolated', 5, 1, 0,
     'dragonfly'),
]

# RT-ARCH-077 box 2: every conjunct of UnconstrainedAutoClos is load-bearing.
# Deleting one conjunct must expose a concrete UnconstrainedCountMinimal
# counterexample at a witness that violates only that conjunct.
SCOPE_CONJUNCT_WITNESSES = [
    ('lattice', 'lattice = AutoLattice', 'stepped_range_skips_ceiling'),
    ('placement', 'placement = "none"', 'isolated_rack_multiple'),
    ('preference', 'prefer = 0', 'preference_raises_auto_count'),
    ('topology', 'topology = "clos"', 'exact_topology_count'),
]

FEASIBLE_SETS = ROOT / 'tier_selection_feasible_sets.json'
FEASIBLE_SET_FORMAT = 'computwin.tier-selection-feasible-sets/v1'


def tier_selection_witness_source(demand, lattice, extra=''):
    source = (ROOT / 'TierSelection.tla').read_text()
    marker = '\n' + '=' * 77
    if source.count(marker) != 1:
        raise SystemExit('TierSelection.tla module terminator not found exactly once')
    definitions = (f'\nWitnessDemands == {{{demand}}}\n'
                   f'WitnessLattices == {{{lattice}}}\n{extra}')
    return source.replace(marker, definitions + marker)


def feasible_set_literal(rows):
    """TLA+ set of candidate records for fixture rows."""
    members = [f'[c |-> <<{r[0]}, {r[1]}>>, s |-> <<{r[2]}, {r[3]}>>]' for r in rows]
    return '{' + ', '.join(members) + '}'


def load_feasible_sets(path=None):
    data = json.loads(Path(path or FEASIBLE_SETS).read_text())
    if data.get('format') != FEASIBLE_SET_FORMAT:
        raise SystemExit(
            f"unsupported tier-selection feasible-set format: found {data.get('format')}, "
            f"accepted {FEASIBLE_SET_FORMAT}")
    expected = {row[0] for row in TIER_SELECTION_WITNESSES} | {
        row[0] for row in TIER_SELECTION_REJECTIONS}
    if set(data['witnesses']) != expected:
        raise SystemExit('feasible-set fixture must cover exactly the declared witnesses')
    return data['witnesses']


def check_scoped_intent_expansion():
    source = (ROOT / 'IntentExpansion.tla').read_text()
    if re.search(r'(?m)^CountMinimal\s*==', source):
        raise SystemExit('IntentExpansion.tla must not define the unconditional CountMinimal')
    for operator in ('CapacityLowerBound', 'UnconstrainedCountMinimal', 'UnconstrainedAutoClos'):
        if not re.search(rf'(?m)^{operator}\s*==', source):
            raise SystemExit(f'IntentExpansion.tla must define {operator}')
    if not re.search(r'UnconstrainedCountMinimal\s*==\s*\n\s*\(~rejected /\\ UnconstrainedAutoClos\)', source):
        raise SystemExit('UnconstrainedCountMinimal must be guarded by UnconstrainedAutoClos')
    for config in ROOT.glob('IntentExpansion*.cfg'):
        if re.search(r'(?m)^\s*CountMinimal\s*$', config.read_text()):
            raise SystemExit(f'{config.name} still checks the unconditional CountMinimal')
    print('PASS intent-expansion-minimality-scope', flush=True)


def witness_state(demand, lattice, placement, k, minimum, prefer, topology, *,
                  leaf, spine, rejected=False, winners=1):
    return {
        'demand': demand, 'lattice': lattice, 'placement': f'"{placement}"',
        'rackMultiple': str(k), 'minimum': str(minimum), 'prefer': str(prefer),
        'topology': f'"{topology}"',
        'rejected': 'TRUE' if rejected else 'FALSE', 'leaf': leaf, 'spine': spine,
        'winners': str(winners), 'done': 'TRUE',
    }


def check_feasible_set(name, demand, lattice, state, common, rows, logs):
    """TLC proves CurrentFeasible equals the fixture set; dropping or adding
    one member is a concrete counterexample, so the equality is not vacuous."""
    def source_with(members):
        return tier_selection_witness_source(
            demand, lattice,
            f'ExpectedFeasible == {feasible_set_literal(members)}\n'
            'FeasibleSetMatchesFixture == CurrentFeasible = ExpectedFeasible\n')
    config = TIER_SELECTION_BASE.format(invariant='FeasibleSetMatchesFixture', **common)
    run('TierSelection', source_with(rows), config, f'tier-selection-{name}-feasible-set', logs)
    # A member outside every topology/lattice: count 6 in plane 1 with spine 3.
    foreign = [6, 1, 3, 3]
    mutated = rows[1:] if rows else [foreign]
    if rows and foreign in [r[:4] for r in rows]:
        raise SystemExit(f'{name}: foreign control member is feasible')
    run('TierSelection', source_with(mutated), config,
        f'tier-selection-{name}-feasible-set-mutation', logs, 'FeasibleSetMatchesFixture',
        initial_variables=state)


def check_tier_selection_witnesses(logs):
    feasible = load_feasible_sets()
    by_name = {}
    for (name, demand, lattice, placement, k, minimum, prefer,
         leaf, spine, topology) in TIER_SELECTION_WITNESSES:
        by_name[name] = (demand, lattice, placement, k, minimum, prefer, leaf, spine, topology)
        source = tier_selection_witness_source(demand, lattice)
        state = witness_state(demand, lattice, placement, k, minimum, prefer, topology,
                              leaf=leaf, spine=spine)
        common = dict(placement=placement, k=k, minimum=minimum, prefer=prefer,
                      topology=topology)
        rows = feasible[name]
        selected = sorted(rows, key=lambda r: (r[4], r[5], r[0], r[1], r[2], r[3]))[0]
        if f'<<{selected[0]}, {selected[1]}>>' != leaf or f'<<{selected[2]}, {selected[3]}>>' != spine:
            raise SystemExit(f'{name}: fixture optimum {selected} disagrees with the witness')
        # Positive control: the selection is the scoped production optimum.
        for invariant in ('SelectedLexicographicallyOptimal', 'CapacityLowerBound',
                          'UnconstrainedCountMinimal', 'SelectionUnique'):
            run('TierSelection', source, TIER_SELECTION_BASE.format(invariant=invariant, **common),
                f'tier-selection-{name}-{invariant}', logs)
        # The retired unconditional claim has a concrete counterexample.
        run('TierSelection', source,
            TIER_SELECTION_BASE.format(invariant='UnguardedCountMinimal', **common),
            f'tier-selection-{name}-unguarded', logs, 'UnguardedCountMinimal',
            initial_variables=state)
        check_feasible_set(name, demand, lattice, state, common, rows, logs)
    for name, demand, lattice, placement, k, minimum, prefer, topology in TIER_SELECTION_REJECTIONS:
        if feasible[name]:
            raise SystemExit(f'{name}: a rejection witness must have an empty feasible set')
        common = dict(placement=placement, k=k, minimum=minimum, prefer=prefer,
                      topology=topology)
        state = witness_state(demand, lattice, placement, k, minimum, prefer, topology,
                              leaf='<<0, 0>>', spine='<<0, 0>>', rejected=True, winners=0)
        check_feasible_set(name, demand, lattice, state, common, [], logs)
    # Scope-guard mutations: the whole predicate, then each conjunct alone.
    mutations = [('scope-guard-mutation', 'stepped_range_skips_ceiling', None)] + [
        (f'scope-conjunct-{label}', witness, conjunct)
        for label, conjunct, witness in SCOPE_CONJUNCT_WITNESSES]
    for label, witness, conjunct in mutations:
        demand, lattice, placement, k, minimum, prefer, leaf, spine, topology = by_name[witness]
        source = tier_selection_witness_source(demand, lattice)
        if conjunct is None:
            mutated, count = re.subn(r'UnconstrainedAutoClos ==\n(    /\\ [^\n]+\n)+',
                                     'UnconstrainedAutoClos == TRUE\n', source)
        else:
            body = re.search(r'UnconstrainedAutoClos ==\n((?:    /\\ [^\n]+\n)+)', source)
            if body is None:
                raise SystemExit('UnconstrainedAutoClos body not found')
            conjuncts = [line[len('    /\\ '):] for line in body[1].splitlines()]
            if sorted(conjuncts) != sorted(c for _, c, _ in SCOPE_CONJUNCT_WITNESSES):
                raise SystemExit(f'UnconstrainedAutoClos conjuncts changed: {conjuncts}; '
                                 'every conjunct needs a load-bearing witness')
            mutated, count = re.subn(rf'    /\\ {re.escape(conjunct)}\n', '', source)
        if count != 1:
            raise SystemExit(f'{label} must apply exactly once (got {count})')
        run('TierSelection', mutated,
            TIER_SELECTION_BASE.format(invariant='UnconstrainedCountMinimal', placement=placement,
                                       k=k, minimum=minimum, prefer=prefer, topology=topology),
            f'tier-selection-{label}', logs, 'UnconstrainedCountMinimal',
            initial_variables=witness_state(demand, lattice, placement, k, minimum, prefer,
                                            topology, leaf=leaf, spine=spine))


if __name__ == '__main__':
    main()
    logs = Path(os.environ.get('TLC_META_ROOT', ROOT.parents[1] / 'target/tlc-states'))
    check_scoped_intent_expansion()
    check_tier_selection_witnesses(logs)
