"""Check documented examples with real tools; no physical validation is claimed.

Every ```json, ```verilog and ```tcl fence in the design-conventions contract
must be preceded by an explicit `<!-- rt-example: <id> -->` marker naming a
registered example below (RT-ARCH-253). Examples are selected by marker, never
by counting blocks per language, and each registered example has its own check.

Run with YOSYS pointing to the pinned executable and the pinned tclsh on PATH
(or TCLSH pointing to it). A missing tool is an error, never a skip.
"""
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[2]
CONTRACT = ROOT / 'docs/contracts/verilog-design-conventions.md'
# The engine's trusted Tcl host and property registry; examples run under the
# same safe-interpreter command surface and must name registered properties.
ENGINE_TCL = ROOT / 'crates/fabric-verilog/src/constraints.tcl'
PROPERTY_REGISTRY = ROOT / 'crates/fabric-design/src/constraints.rs'

CHECKED_LANGUAGES = ('json', 'verilog', 'tcl')
MARKER = re.compile(r'^<!-- rt-example: ([a-z0-9][a-z0-9-]*) -->$')
FENCE = re.compile(r'^```([A-Za-z0-9_+-]*)[ \t]*$')


class ConventionsError(Exception):
    """A documented example is unmarked, missing, malformed or rejected."""


def fail(message):
    raise ConventionsError(message)


# Expected recorded calls for each documented Tcl example. A query records
# (kind, mode, selector); set_property records (property, value, objects).
def q(kind, selector, mode='exact'):
    return [kind, mode, selector]


TCL_EXPECTED = {
    'tcl-selection': [
        ['set_property', 'RT_RACK_U', '3', [q('cell', 'rack/servers[1]/host')]],
        ['set_property', 'RT_PHYSICAL_PORT', 'nic0', [q('pin', 'rack/servers[1]/host/uplink')]],
        ['set_property', 'RT_REQUIRE_RATE_BPS', '100000000000', [q('net', 'rack/uplink')]],
    ],
    'tcl-bandwidth': [
        ['set_property', 'RT_BANDWIDTH_DOWNLINKS', '{pin glob leaf/down*}', [q('cell', 'leaf')]],
        ['set_property', 'RT_BANDWIDTH_UPLINKS', '{pin glob leaf/up*}', [q('cell', 'leaf')]],
        ['set_property', 'RT_MAX_OVERSUBSCRIPTION', '3 2', [q('cell', 'leaf')]],
    ],
    'tcl-power': [
        ['set_property', 'RT_POWER_MEMBERS', '{cell glob compute_budget/racks*/unit}',
         [q('cell', 'compute_budget')]],
        ['set_property', 'RT_MAX_POWER_MILLIWATTS', '200000000000', [q('cell', 'compute_budget')]],
    ],
    'tcl-network-domain': [
        ['create_network_domain', 'plane0'],
        ['set_property', 'RT_REACHABILITY_TERMINALS',
         '{pin exact {net/left/uplink[0]}} {pin exact {net/right/uplink[0]}}',
         [q('domain', 'plane0')]],
        ['set_property', 'RT_MAX_HOP_COUNT', '12', [q('domain', 'plane0')]],
    ],
    'tcl-terminal-domain': [
        ['create_network_domain', 'recovery'],
        ['set_property', 'RT_REACHABILITY_TERMINALS',
         '{pin exact {mgmt/usb[0]}} {pin exact node/usb}',
         [q('domain', 'recovery')]],
    ],
    'tcl-isolation': [
        ['create_plane', 'plane0'],
        ['set_property', 'RT_PLANE_FROM_DOMAIN', '{domain exact plane0}', [q('plane', 'plane0')]],
        ['create_plane', 'plane1'],
        ['set_property', 'RT_PLANE_FROM_DOMAIN', '{domain exact plane1}', [q('plane', 'plane1')]],
        ['create_contract', 'independent_planes'],
        ['set_property', 'RT_CONTRACT_PLANES', '{plane glob plane*}',
         [q('contract', 'independent_planes')]],
        ['set_property', 'RT_CONTRACT_DISJOINT', 'switch cable',
         [q('contract', 'independent_planes')]],
    ],
    'tcl-isolation-severity': [
        ['set_property', 'RT_CONTRACT_SEVERITY', 'warning',
         [q('contract', 'independent_planes')]],
    ],
    'tcl-wiring': [
        ['create_wiring_rule', 'trunks'],
        ['set_property', 'RT_WIRING_FROM', '{pin glob racks*/leaf/up*}',
         [q('wiring_rule', 'trunks')]],
        ['set_property', 'RT_WIRING_TO', '{pin glob spines*/spine/down*}',
         [q('wiring_rule', 'trunks')]],
        ['set_property', 'RT_WIRING_PATTERN', 'full_bipartite', [q('wiring_rule', 'trunks')]],
        ['set_property', 'RT_WIRING_MAP', 'p; d', [q('wiring_rule', 'trunks')]],
    ],
    'tcl-wiring-severity': [
        ['set_property', 'RT_WIRING_SEVERITY', 'warning', [q('wiring_rule', 'trunks')]],
    ],
    'tcl-route': [
        ['set_property', 'RT_CONNECTOR_POSITION_MM', '1000 2000 1000', [q('pin', 'site/left/uplink')]],
        ['set_property', 'RT_CONNECTOR_POSITION_MM', '5000 2000 1000', [q('pin', 'site/right/uplink')]],
        ['set_property', 'RT_ROUTE_POLICY', 'fixed', [q('cell', 'site/cable')]],
        ['set_property', 'RT_ROUTE_SEGMENTS', 'first second', [q('cell', 'site/cable')]],
    ],
    'tcl-reference-designator': [
        ['set_property', 'RT_REFERENCE_DESIGNATOR', 'U1', [q('cell', 'board/pkg')]],
        ['set_property', 'RT_REFERENCE_DESIGNATOR', 'C1', [q('cell', 'board/coupling')]],
    ],
    'tcl-link-request': [
        ['set_property', 'RT_ALLOWED_CABLE_STOCK', 'example.fiber-3m.v1 example.fiber-5m.v1',
         [q('cell', 'link')]],
        ['set_property', 'RT_PREFERRED_CABLE_STOCK', 'example.fiber-5m.v1', [q('cell', 'link')]],
    ],
}

# Registered examples: marker id -> fenced language. Every checked-language
# fence in the contract must carry exactly one of these markers.
EXAMPLES = {
    'manifest': 'json',
    'panel': 'json',
    'library-declarations': 'verilog',
    'link-request-specification': 'json',
    'link-request-library': 'verilog',
    'connector-catalog-specification': 'json',
    **{name: 'tcl' for name in TCL_EXPECTED},
}


def extract(text):
    """Return {marker id: (language, body, line)} for every marked fence."""
    lines = text.split('\n')
    found = {}
    pending = None  # (id, line number) of a marker awaiting its fence
    index = 0
    while index < len(lines):
        line = lines[index]
        number = index + 1
        marker = MARKER.match(line)
        if marker:
            if pending:
                fail(f'line {pending[1]}: rt-example marker {pending[0]!r} is not '
                     'immediately followed by a fenced block')
            pending = (marker.group(1), number)
            index += 1
            continue
        if line.lstrip().startswith('<!-- rt-example'):
            fail(f'line {number}: malformed rt-example marker {line!r}; expected '
                 '`<!-- rt-example: <id> -->`')
        fence = FENCE.match(line)
        if fence:
            language = fence.group(1)
            end = index + 1
            while end < len(lines) and lines[end] != '```':
                end += 1
            if end == len(lines):
                fail(f'line {number}: unterminated ```{language} fence')
            body = '\n'.join(lines[index + 1:end])
            if language in CHECKED_LANGUAGES:
                if not pending:
                    fail(f'line {number}: unmarked ```{language} fence; every '
                         f'{"/".join(CHECKED_LANGUAGES)} example needs a preceding '
                         '`<!-- rt-example: <id> -->` marker registered in '
                         'tests/verilog/check_design_conventions.py')
                name = pending[0]
                if name in found:
                    fail(f'line {pending[1]}: duplicate rt-example marker {name!r} '
                         f'(first at line {found[name][2]})')
                found[name] = (language, body, number)
            elif pending:
                fail(f'line {pending[1]}: rt-example marker {pending[0]!r} precedes '
                     f'an unchecked ```{language} fence')
            pending = None
            index = end + 1
            continue
        if pending:
            fail(f'line {pending[1]}: rt-example marker {pending[0]!r} is not '
                 'immediately followed by a fenced block')
        index += 1
    if pending:
        fail(f'line {pending[1]}: rt-example marker {pending[0]!r} is not '
             'immediately followed by a fenced block')
    for name, (language, _, number) in found.items():
        if name not in EXAMPLES:
            fail(f'line {number}: rt-example marker {name!r} is not registered in '
                 'tests/verilog/check_design_conventions.py')
        if EXAMPLES[name] != language:
            fail(f'line {number}: rt-example {name!r} must be a ```{EXAMPLES[name]} '
                 f'fence, found ```{language}')
    for name, language in EXAMPLES.items():
        if name not in found:
            fail(f'missing rt-example marker {name!r} (```{language}) in {CONTRACT.name}')
    return found


def require_tool(variable, default):
    value = os.environ.get(variable) or default
    if value is None:
        fail(f'{variable} is not set; point it at the pinned executable')
    resolved = shutil.which(value)
    if resolved is None:
        fail(f'required tool {value!r} ({variable}) is not executable or not on PATH')
    return resolved


def check_manifest(body):
    manifest = json.loads(body)
    if manifest.get('format') != 'computwin.design.v1':
        fail(f'manifest example format is {manifest.get("format")!r}, not computwin.design.v1')
    if manifest.get('top') != 'design':
        fail(f'manifest example top is {manifest.get("top")!r}, not design')
    overlap = set(manifest['parameters']) & set(manifest['parameter_domains'])
    if overlap:
        fail(f'manifest example parameters and parameter_domains overlap: {sorted(overlap)}')


PANEL_FIELDS = {'signal_model', 'modules', 'row_layout', 'front', 'back', 'wiring',
                'strand_continuity'}
PANEL_REQUIRED = {'front', 'back', 'wiring', 'strand_continuity'}


def check_panel(body):
    """Mirror fabric-design PanelSpecification (deny_unknown_fields) and mapping()."""
    document = json.loads('{' + body + '}')
    if set(document) != {'panel'}:
        fail(f'panel example must be a single "panel" member, found {sorted(document)}')
    panel = document['panel']
    if not PANEL_REQUIRED <= set(panel) <= PANEL_FIELDS:
        fail(f'panel example fields {sorted(panel)} do not match PanelSpecification')
    front, back = panel['front'], panel['back']
    terminals = front + back
    if len(front) != len(back) or not front:
        fail(f'panel example front/back sizes differ: {len(front)} vs {len(back)}')
    if len(set(terminals)) != len(terminals):
        fail('panel example names a terminal more than once')
    if panel['strand_continuity'] != 'identity':
        fail(f'panel strand_continuity {panel["strand_continuity"]!r} is not "identity"')
    wiring = panel['wiring']
    if isinstance(wiring, str):
        if wiring not in ('straight_through', 'reverse'):
            fail(f'panel wiring {wiring!r} is not a named wiring')
    else:
        if set(wiring) != {'type', 'mapping'} or wiring['type'] != 'shuffle':
            fail(f'panel wiring {wiring!r} is not a shuffle')
        if sorted(wiring['mapping']) != list(range(len(front))):
            fail(f'panel shuffle mapping {wiring["mapping"]} is not a bijection')


def check_library(body, yosys, work):
    (work / 'design.v').write_text(body)
    result = subprocess.run([yosys, '-Q', '-T', '-p',
        'read_verilog -defer design.v; hierarchy -check -top design; write_json elaborated.json'],
        cwd=work, capture_output=True, text=True, timeout=60)
    if result.returncode != 0:
        fail('rt-example \'library-declarations\' rejected by Yosys:\n'
             + (result.stderr or result.stdout).strip())
    modules = json.loads((work / 'elaborated.json').read_text())['modules']
    cells = modules['design']['cells']
    if set(cells) != {'host', 'leaf', 'cable'}:
        fail(f'library example design cells are {sorted(cells)}')
    connections = {name: cell['connections'] for name, cell in cells.items()}
    if connections['host']['uplink'] != connections['cable']['a']:
        fail('library example cable end a is not wired to host.uplink')
    if connections['leaf']['downlink'] != connections['cable']['b']:
        fail('library example cable end b is not wired to leaf.downlink')
    if connections['cable']['a'] == connections['cable']['b']:
        fail('library example cable ends share one net')
    specs = {name: modules[name]['attributes'].get('rt_spec')
             for name in ('server', 'ethernet_switch', 'fiber_cable')}
    expected = {'server': 'example.server.v1', 'ethernet_switch': 'example.switch.v1',
                'fiber_cable': 'example.fiber.v1'}
    if specs != expected:
        fail(f'library example rt_spec attributes are {specs}, expected {expected}')


# Mirrors fabric-design ComponentSpecification::validate_link_request: a
# link_request is nonhardware and has exactly two link interfaces of one fixed
# terminal each. The engine compile of these examples is
# crates/fabric-engine/tests/verilog_link_requests.rs.
LINK_REQUEST_FIELDS = {'id', 'revision', 'kind', 'source', 'interfaces', 'terminals', 'modes'}


def check_link_request(body):
    spec = json.loads(body)
    if spec.get('kind') != 'link_request':
        fail(f'link_request example kind is {spec.get("kind")!r}')
    if set(spec) != LINK_REQUEST_FIELDS:
        fail(f'link_request example fields {sorted(spec)} are not exactly '
             f'{sorted(LINK_REQUEST_FIELDS)}; a request asserts no hardware facts')
    if spec['modes']:
        fail('link_request example declares modes')
    terminals = spec['terminals']
    if len(terminals) != 2 or any(set(t) != {'id', 'modes'} or t['modes'] for t in terminals):
        fail(f'link_request example terminals {terminals} are not two bare terminals')
    interfaces = spec['interfaces']
    ids = sorted(t['id'] for t in terminals)
    bound = sorted(i['binding']['terminals'][0] for i in interfaces.values()
                   if i.get('granularity') == 'link' and i['binding'].get('kind') == 'fixed'
                   and len(i['binding']['terminals']) == 1)
    if len(interfaces) != 2 or bound != ids:
        fail(f'link_request example interfaces {interfaces} are not two fixed link interfaces')


def check_link_request_library(body, yosys, work):
    (work / 'design.v').write_text(body)
    result = subprocess.run([yosys, '-Q', '-T', '-p',
        'read_verilog -defer design.v; hierarchy -check -top design; write_json elaborated.json'],
        cwd=work, capture_output=True, text=True, timeout=60)
    if result.returncode != 0:
        fail('rt-example \'link-request-library\' rejected by Yosys:\n'
             + (result.stderr or result.stdout).strip())
    modules = json.loads((work / 'elaborated.json').read_text())['modules']
    cells = modules['design']['cells']
    if set(cells) != {'left', 'right', 'link'}:
        fail(f'link_request example design cells are {sorted(cells)}')
    connections = {name: cell['connections'] for name, cell in cells.items()}
    if connections['link']['a'] != connections['left']['uplink'] \
            or connections['link']['b'] != connections['right']['uplink'] \
            or connections['link']['a'] == connections['link']['b']:
        fail('link_request example does not join left.uplink to right.uplink')
    specs = {name: modules[name]['attributes'].get('rt_spec')
             for name in ('host', 'link_request')}
    if specs != {'host': 'example.host.v1', 'link_request': 'example.link.v1'}:
        fail(f'link_request example rt_spec attributes are {specs}')


def _catalog_fixture_components(plug, receptacle, positions):
    """Illustrative parts that use the documented entries: two receptacle faces joined by a cable."""
    source = {'title': 'Illustrative fixture', 'reference': 'fixture', 'revision': '1'}
    modes = [{'id': 'eth1g', 'protocol': 'ethernet',
              'rate_bps': {'literal': 1_000_000_000}, 'lanes': {'literal': 1}}]

    def interface(terminal):
        return {'direction': 'inout', 'granularity': 'link',
                'binding': {'kind': 'fixed', 'terminals': [terminal]}, 'required': True}

    def terminal(name, connector):
        return {'id': name, 'logical_index': 0, 'modes': ['eth1g'], 'connector': connector}

    base = {'revision': '1', 'source': source, 'modes': modes}
    switch = dict(base, id='fx.switch.v1', kind='switch', switch_tier='leaf',
                  interfaces={'q': interface('t0')}, terminals=[terminal('t0', receptacle)],
                  facts={'rack_units': {'value': {'literal': 1}, 'unit': 'rack_units'}})
    card = dict(base, id='fx.card.v1', kind='component', interfaces={'q': interface('s0')},
                terminals=[{'id': 's0', 'modes': ['eth1g'], 'connector': receptacle}], facts={})
    computer = dict(switch, id='fx.computer.v1', kind='computer', interfaces={'u': interface('t0')},
                    terminals=[dict(terminal('t0', receptacle),
                                    export={'instance': ['k'], 'interface': 'q', 'bit': 0})])
    del computer['switch_tier']
    cable = dict(base, id='fx.cable.v1', kind='cable',
                 interfaces={'a': interface('a'), 'b': interface('b')},
                 terminals=[{'id': 'a', 'modes': ['eth1g'], 'connector': plug},
                            {'id': 'b', 'modes': ['eth1g'], 'connector': plug}],
                 cable={'medium': 'copper', 'positions': {'literal': positions}},
                 facts={'length': {'value': {'literal': 300}, 'unit': 'millimeters'}})
    return [switch, card, computer, cable]


CATALOG_DESIGN_V = """
(* blackbox, rt_spec = "fx.switch.v1" *) module sw(inout wire q); endmodule
(* blackbox, rt_spec = "fx.card.v1" *) module card(inout wire q); endmodule
(* blackbox, rt_spec = "fx.cable.v1" *) module cable(inout wire a, b); endmodule
(* rt_spec = "fx.computer.v1" *)
module host(inout wire u);
    card k(.q(u));
endmodule
module design;
    wire x, y;
    sw s(.q(x));
    host h(.u(y));
    cable c(.a(x), .b(y));
endmodule
"""


def computwin_binary():
    value = os.environ.get('COMPUTWIN_BINARY') or str(ROOT / 'target/debug/computwin')
    if not (Path(value).is_file() and os.access(value, os.X_OK)):
        fail(f'required tool COMPUTWIN_BINARY ({value!r}) is not an executable computwin binary')
    return value


def check_connector_catalog(body, yosys, work):
    """Feed the documented catalog, with parts that use it, to the real `computwin validate`."""
    spec = json.loads(body)
    if spec.get('format') != 'computwin.specifications.v1':
        fail(f'connector catalog example format is {spec.get("format")!r}, '
             'not computwin.specifications.v1')
    if set(spec) != {'format', 'connectors', 'components'} or spec['components']:
        fail(f'connector catalog example fields {sorted(spec)} must be format, connectors and an '
             'empty components array')
    entries = {entry.get('id'): entry for entry in spec['connectors']}
    if set(entries) != {'UsbC4Plug', 'UsbC4Receptacle'} or len(spec['connectors']) != 2:
        fail(f'connector catalog example entries are {sorted(entries)}, expected the plug and '
             'the receptacle it mates with')
    spec['components'] = _catalog_fixture_components(
        'UsbC4Plug', 'UsbC4Receptacle', entries['UsbC4Plug']['positions'])
    (work / 'devices.json').write_text(json.dumps(spec))
    (work / 'catalog.v').write_text(CATALOG_DESIGN_V)
    (work / 'catalog.json').write_text(json.dumps({
        'format': 'computwin.design.v1', 'top': 'design', 'sources': ['catalog.v'],
        'include_dirs': [], 'library_dirs': [], 'defines': {},
        'specifications': ['devices.json'], 'constraints': [], 'parameters': {},
        'parameter_domains': {}, 'objectives': []}))
    env = dict(os.environ, COMPUTWIN_YOSYS=yosys)
    result = subprocess.run([computwin_binary(), 'validate', 'catalog.json'], cwd=work, env=env,
                            capture_output=True, text=True, timeout=300)
    if result.returncode != 0:
        fail('rt-example \'connector-catalog-specification\' rejected by computwin validate:\n'
             + (result.stderr or result.stdout).strip())


def engine_tcl_surface():
    source = ENGINE_TCL.read_text()
    permitted = re.search(r'^set permitted \{([^}]*)\}$', source, re.M)
    aliases = re.findall(r'^interp alias rt (\S+) \{\} guarded (.+)$', source, re.M)
    if not permitted or not aliases:
        fail(f'cannot read the safe-interpreter command surface from {ENGINE_TCL}')
    return permitted.group(1).split(), dict(aliases)


def registered_properties():
    names = set(re.findall(r'Self::\w+ => "(RT_[A-Z0-9_]+)"', PROPERTY_REGISTRY.read_text()))
    if not names:
        fail(f'cannot read registered constraint properties from {PROPERTY_REGISTRY}')
    return names


TCL_HARNESS = r'''
proc json_string {value} {
 return "\"[string map {\\ \\\\ \" \\\" \n \\n \t \\t \r \\r} $value]\""
}
proc json_objects {objects} {
 set items {}
 foreach object $objects {
  if {[llength $object] != 3} { error "malformed object $object" }
  set fields {}
  foreach field $object { lappend fields [json_string $field] }
  lappend items "\[[join $fields ,]\]"
 }
 return "\[[join $items ,]\]"
}
proc record {call} { lappend ::calls $call }
# Stubs record arguments only; they do not implement constraint semantics.
proc query {kind args} {
 set mode exact
 if {[llength $args] == 2 && [lindex $args 0] in {-glob -regexp}} { set mode [string range [lindex $args 0] 1 end]; set args [lrange $args 1 end] }
 if {[llength $args] != 1} { error "expected one selector or -glob/-regexp selector" }
 return [list [list $kind $mode [lindex $args 0]]]
}
proc create_network_domain {name} {
 record "\[\"create_network_domain\",[json_string $name]\]"
 return [list [list domain exact $name]]
}
proc query_dyn {kind args} { return [query $kind {*}$args] }
proc create_plane {name} {
 record "\[\"create_plane\",[json_string $name]\]"
 return [list [list plane exact $name]]
}
proc create_contract {name} {
 record "\[\"create_contract\",[json_string $name]\]"
 return [list [list contract exact $name]]
}
proc create_wiring_rule {name} {
 record "\[\"create_wiring_rule\",[json_string $name]\]"
 return [list [list wiring_rule exact $name]]
}
proc assign_property {property value targets} {
 record "\[\"set_property\",[json_string $property],[json_string $value],[json_objects $targets]\]"
 return {}
}
proc read_property {property targets} { error "get_property is not exercised by documented examples" }
proc guarded {command args} { uplevel #0 [list $command {*}$args] }
set source [open [lindex $argv 0] r]
fconfigure $source -encoding utf-8 -translation lf
set examples [read $source]
close $source
foreach {name script} $examples {
 set ::calls {}
 interp create -safe rt
 foreach command [rt eval {info commands}] {
  if {$command ni $permitted} { interp hide rt $command }
 }
 foreach {alias target} $aliases { interp alias rt $alias {} guarded {*}$target }
 if {[catch {rt eval $script} message]} {
  puts stderr "rt-example $name rejected by the engine command surface: $message"
  exit 1
 }
 interp delete rt
 puts "[json_string $name]\t\[[join $::calls ,]\]"
}
'''


def tcl_word(value):
    return '{' + value + '}' if value and '{' not in value and '}' not in value \
        and '\\' not in value else '"' + re.sub(r'([\\"$\[\]])', r'\\\1', value) + '"'


def check_tcl(examples, tclsh, work):
    permitted, aliases = engine_tcl_surface()
    properties = registered_properties()
    script = 'set permitted {' + ' '.join(permitted) + '}\n'
    script += 'set aliases {' + ' '.join(
        f'{alias} {{{target}}}' for alias, target in sorted(aliases.items())) + '}\n'
    script += TCL_HARNESS
    (work / 'harness.tcl').write_text(script)
    (work / 'examples.tcl').write_text(
        '\n'.join(f'{tcl_word(name)} {tcl_word(body)}' for name, body in examples) + '\n')
    result = subprocess.run([tclsh, str(work / 'harness.tcl'), str(work / 'examples.tcl')],
                            capture_output=True, text=True, timeout=30)
    if result.returncode != 0:
        fail(result.stderr.strip() or f'tclsh exited with {result.returncode}')
    actual = {}
    for line in result.stdout.splitlines():
        name, calls = line.split('\t', 1)
        actual[json.loads(name)] = json.loads(calls)
    for name, _ in examples:
        calls = actual.get(name)
        if calls is None:
            fail(f'rt-example {name!r} produced no Tcl result')
        for call in calls:
            if call[0] == 'set_property' and call[1] not in properties:
                fail(f'rt-example {name!r} sets unregistered property {call[1]}')
        if calls != TCL_EXPECTED[name]:
            fail(f'rt-example {name!r} recorded {calls}, expected {TCL_EXPECTED[name]}')


def check(text):
    examples = extract(text)
    yosys = require_tool('YOSYS', None)
    tclsh = require_tool('TCLSH', 'tclsh')
    check_manifest(examples['manifest'][1])
    check_panel(examples['panel'][1])
    check_link_request(examples['link-request-specification'][1])
    with tempfile.TemporaryDirectory(prefix='racktwin-conventions-') as directory:
        work = Path(directory)
        check_library(examples['library-declarations'][1], yosys, work)
        check_link_request_library(examples['link-request-library'][1], yosys, work)
        check_connector_catalog(examples['connector-catalog-specification'][1], yosys, work)
        check_tcl([(name, examples[name][1]) for name in TCL_EXPECTED], tclsh, work)
    return sorted(examples)


def main():
    try:
        names = check(CONTRACT.read_text())
    except ConventionsError as error:
        print(f'design-conventions example check failed: {error}', file=sys.stderr)
        return 1
    print(f'{len(names)} marked examples passed manifest, panel, real Yosys elaboration '
          'and real Tcl engine-surface checks: ' + ', '.join(names))
    return 0


if __name__ == '__main__':
    sys.exit(main())
