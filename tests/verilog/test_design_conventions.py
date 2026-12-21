"""Gate the design-conventions contract examples (RT-ARCH-253).

Runs in every `tests/verilog` lane (`make test-hdl`, the canonical full gate's
HDL example regressions). Yosys and tclsh are required: a missing tool fails.
"""
import os
from pathlib import Path
import sys
import unittest
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import check_design_conventions as conventions  # noqa: E402

TEXT = conventions.CONTRACT.read_text()


def mutate(old, new):
    if TEXT.count(old) != 1:
        raise AssertionError(f'mutation anchor occurs {TEXT.count(old)} times: {old!r}')
    return TEXT.replace(old, new)


class DesignConventionsExamples(unittest.TestCase):
    def assertRejected(self, text, pattern):
        with self.assertRaisesRegex(conventions.ConventionsError, pattern):
            conventions.check(text)

    def test_every_marked_example_passes_with_pinned_tools(self):
        self.assertEqual(conventions.check(TEXT), sorted(conventions.EXAMPLES))

    def test_missing_yosys_fails_instead_of_skipping(self):
        with mock.patch.dict(os.environ, {'YOSYS': '/nonexistent/racktwin-yosys'}):
            self.assertRejected(TEXT, r"required tool '/nonexistent/racktwin-yosys' \(YOSYS\)")
        environment = {key: value for key, value in os.environ.items() if key != 'YOSYS'}
        with mock.patch.dict(os.environ, environment, clear=True):
            self.assertRejected(TEXT, r'YOSYS is not set')

    def test_missing_tclsh_fails_instead_of_skipping(self):
        with mock.patch.dict(os.environ, {'TCLSH': '/nonexistent/racktwin-tclsh'}):
            self.assertRejected(TEXT, r"required tool '/nonexistent/racktwin-tclsh' \(TCLSH\)")

    def test_removed_marker_fails_precisely(self):
        text = mutate('<!-- rt-example: manifest -->\n', '')
        self.assertRejected(text, r'line \d+: unmarked ```json fence')
        text = mutate('<!-- rt-example: tcl-route -->\n', '')
        self.assertRejected(text, r'line \d+: unmarked ```tcl fence')

    def test_unmarked_duplicate_fails_precisely(self):
        _, body, _ = conventions.extract(TEXT)['manifest']
        self.assertRejected(TEXT + '\n```json\n' + body + '\n```\n',
                            r'line \d+: unmarked ```json fence')

    def test_duplicate_or_unregistered_marker_fails_precisely(self):
        _, body, _ = conventions.extract(TEXT)['manifest']
        duplicate = TEXT + '\n<!-- rt-example: manifest -->\n```json\n' + body + '\n```\n'
        self.assertRejected(duplicate, r"duplicate rt-example marker 'manifest'")
        unregistered = TEXT + '\n<!-- rt-example: extra -->\n```json\n{}\n```\n'
        self.assertRejected(unregistered, r"marker 'extra' is not registered")
        dangling = TEXT + '\n<!-- rt-example: manifest -->\nprose\n'
        self.assertRejected(dangling, r"marker 'manifest' is not immediately followed")

    def test_manifest_format_and_disjointness_are_checked(self):
        self.assertRejected(
            mutate('"format": "computwin.design.v1"', '"format": "racktwin.design.v1"'),
            r'manifest example format')
        self.assertRejected(
            mutate('"parameter_domains": {}', '"parameter_domains": {"LEAVES": [2]}'),
            r"overlap: \['LEAVES'\]")

    def test_panel_bijection_is_checked(self):
        self.assertRejected(mutate('"mapping": [1, 2, 0]', '"mapping": [1, 1, 0]'),
                            r'not a bijection')

    # Ticket mutation controls: each must turn the check red.
    def test_mutation_wrong_rt_spec(self):
        self.assertRejected(
            mutate('rt_spec = "example.server.v1"', 'rt_spec = "example.server.v2"'),
            r'rt_spec attributes')

    def test_mutation_broken_cable_connection(self):
        self.assertRejected(
            mutate('fiber_cable cable(.a(host_end), .b(switch_end));',
                   'fiber_cable cable(.a(host_end), .b(host_end));'),
            r'cable end b is not wired to leaf.downlink')

    def test_mutation_unsupported_tcl_command(self):
        self.assertRejected(
            mutate('set_property RT_MAX_HOP_COUNT 12 [get_domains plane0]',
                   'set_false_path -to [get_domains plane0]'),
            r"rt-example tcl-network-domain rejected by the engine command surface: "
            r'invalid command name "set_false_path"')
        # Ordinary Tcl outside the engine's safe-interpreter allowlist is refused too.
        self.assertRejected(
            mutate('set_property RT_ROUTE_POLICY fixed [get_cells site/cable]',
                   'exec true'),
            r'invalid command name "exec"')
        # A safe-interpreter command the engine hides (not in its permitted list).
        self.assertRejected(
            mutate('set_property RT_ROUTE_POLICY fixed [get_cells site/cable]',
                   'proc helper {} {}'),
            r'invalid command name "proc"')

    def test_mutation_link_request_examples(self):
        # RT-ARCH-122: a request asserts no hardware fact and joins two ends.
        self.assertRejected(
            mutate('"terminals": [{"id": "a", "modes": []}, {"id": "b", "modes": []}],',
                   '"terminals": [{"id": "a", "modes": []}, {"id": "b", "modes": []}],\n'
                   '  "facts": {},'),
            r'a request asserts no hardware facts')
        self.assertRejected(
            mutate('"kind": "link_request"', '"kind": "cable"'),
            r"link_request example kind is 'cable'")
        self.assertRejected(
            mutate('link_request link(.a(left_end), .b(right_end));',
                   'link_request link(.a(left_end), .b(left_end));'),
            r'does not join left.uplink to right.uplink')
        self.assertRejected(
            mutate('[get_cells link]\nset_property RT_PREFERRED_CABLE_STOCK',
                   '[get_nets left_end]\nset_property RT_PREFERRED_CABLE_STOCK'),
            r"rt-example 'tcl-link-request' recorded")

    def test_mutation_connector_catalog_example(self):
        # RT-ARCH-740: the documented catalog is read by the real specification reader.
        self.assertRejected(
            mutate('"mates_with": ["UsbC4Receptacle"],\n     "contacts": [{"position": 0, "function": "vbus"}, {"position": 1, "function": "d_minus"},\n                  {"position": 2, "function": "d_plus"}, {"position": 3, "function": "ground"}]},\n    {"id": "UsbC4Receptacle"',
                   '"mates_with": ["UsbC4Receptacle"],\n     "contacts": [{"position": 0, "function": "vbus"}, {"position": 1, "function": "d_minus"},\n                  {"position": 2, "function": "d_plus"}, {"position": 9, "function": "ground"}]},\n    {"id": "UsbC4Receptacle"'),
            r'connector `UsbC4Plug`: contact position 9 is outside the 4 positions')
        self.assertRejected(
            mutate('"mates_with": ["UsbC4Plug"]', '"mates_with": ["UsbC4Socket"]'),
            r'UsbC4Socket')
        # With neither entry listing the other, the cable end no longer mates the receptacle face.
        unmated = mutate('"mates_with": ["UsbC4Receptacle"],', '"mates_with": [],').replace(
            '"mates_with": ["UsbC4Plug"],', '"mates_with": [],')
        self.assertRejected(unmated, r'rejected by computwin validate')
        self.assertRejected(
            mutate('"format": "computwin.specifications.v1",\n  "connectors"',
                   '"format": "computwin.specifications.v2",\n  "connectors"'),
            r'connector catalog example format')

    def test_unregistered_property_fails(self):
        self.assertRejected(
            mutate('set_property RT_MAX_HOP_COUNT 12 [get_domains plane0]',
                   'set_property RT_MAX_HOPS 12 [get_domains plane0]'),
            r"rt-example 'tcl-network-domain' sets unregistered property RT_MAX_HOPS")


if __name__ == '__main__':
    unittest.main()
