"""Independent NUMA membership and unknown-fact controls for native preflight."""
import copy
import importlib.util
from pathlib import Path
import unittest

SPEC = importlib.util.spec_from_file_location('reference_audit', Path(__file__).parents[1] / 'check_reference_architectures.py')
AUDIT = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(AUDIT)


def model():
    components = [{'id': 'hardware/' + kind + '_' + suffix, 'kind': kind, 'ports': []}
                  for kind in ('cpu', 'memory') for suffix in 'abcdefgh']
    components.append({'id': 'hardware/nic', 'kind': 'nic', 'ports': []})
    domains = [{'id': 'domain_' + suffix, 'socket_id': 'socket_a' if index < 4 else 'socket_b',
                'cpu_components': ['hardware/cpu_' + suffix], 'memory_components': ['hardware/memory_' + suffix]}
               for index, suffix in enumerate('abcdefgh')]
    return {'format': 'computwin.system-model.v1', 'fabric': {
        'computes': [{'path': 'host'}], 'internal_topology': {'instances': [{
            'owner_path': 'host', 'topology': {'components': components, 'links': [], 'resources': [],
                'configured_numa': {'sockets': ['socket_a', 'socket_b'], 'domains': domains}}}]}}}


class NativeReferenceTests(unittest.TestCase):
    def test_target_pages_reject_a_missing_final_page_or_repeated_cursor(self):
        arguments = {"kinds": ["device"], "hierarchy_scope": "DC/HALL"}
        first = {"status": "ok", "items": [{"path": "a"}], "returned_count": 1,
                 "total_count": 2, "next_cursor": "continuation"}
        last = {"status": "ok", "items": [{"path": "b"}], "returned_count": 1,
                "total_count": 2, "next_cursor": None}
        cursors = []

        def list_with(replies):
            remaining = iter(replies)

            def query(operation, supplied):
                self.assertEqual(operation, "list")
                self.assertEqual({key: supplied[key] for key in arguments}, arguments)
                self.assertEqual(supplied["page_size"], 1)
                cursors.append(supplied.get("cursor"))
                return next(remaining)

            return list(AUDIT.target_pages(query, "list", arguments, 1))

        self.assertEqual(list_with([first, last]), [{"path": "a"}, {"path": "b"}])
        self.assertEqual(cursors, [None, "continuation"])
        with self.assertRaisesRegex(ValueError, "do not cover"):
            list_with([{**first, "next_cursor": None}])
        with self.assertRaisesRegex(ValueError, "cursor did not advance"):
            list_with([first, {**last, "next_cursor": "continuation"}])

    def test_power_oracle_reads_native_members_and_cap(self):
        racks = {f"rack{index}" for index in range(181)}
        budget = {"scope": "DC/HALL/compute_budget", "basis": "configured",
                  "members": [{"cell": rack, "power_milliwatts": 1_100_000_000} for rack in sorted(racks)],
                  "used_milliwatts": 199_100_000_000, "effective_cap_milliwatts": 200_000_000_000}
        value = {"power_budgets": {"assessments": [budget]}}
        self.assertEqual(AUDIT.audit_datacenter_power(value, racks)["configured_endpoint_power_kw"], 199100)
        for mutate, message in (
            (lambda b: b.update(effective_cap_milliwatts=201_000_000_000), "power cap"),
            (lambda b: b["members"][0].update(power_milliwatts=1), "rack power"),
            (lambda b: b["members"][0].update(cell="unrelated-rack"), "membership"),
            (lambda b: b.update(members=[{**b["members"][0], "count": len(racks)}]), "membership"),
            (lambda b: b.update(used_milliwatts=0), "usage"),
        ):
            with self.subTest(message=message):
                broken = copy.deepcopy(value)
                mutate(broken["power_budgets"]["assessments"][0])
                with self.assertRaisesRegex(ValueError, message):
                    AUDIT.audit_datacenter_power(broken, racks)

    def test_saved_power_oracle_requires_the_exact_181_default_rack_paths(self):
        scope = "DC/HALL/compute_budget"
        rows = (24, 24, 24, 24, 24, 24, 24, 13)
        racks = [f"{scope}/rows[{row}]/row/computes[{rack}]/unit"
                 for row, width in enumerate(rows) for rack in range(width)]
        budget = {"scope": scope, "basis": "configured",
                  "members": [{"cell": rack, "count": 1, "power_milliwatts": 1_100_000_000}
                              for rack in racks],
                  "used_milliwatts": 199_100_000_000, "effective_cap_milliwatts": 200_000_000_000}
        self.assertEqual(AUDIT.audit_saved_datacenter_power(budget),
                         {"configured_endpoint_power_kw": 199100, "configured_endpoint_power_limit_kw": 200000})
        budget["members"][-1]["cell"] = f"{scope}/rows[7]/row/computes[13]/unit"
        with self.assertRaisesRegex(ValueError, "membership"):
            AUDIT.audit_saved_datacenter_power(budget)

    def test_complete_configured_population(self):
        self.assertEqual(AUDIT.audit_model('dual-epyc-9654-nps4', model()),
                         {'sockets': 2, 'domains': 8, 'cpu_groups': 8, 'memory_groups': 8, 'unassigned_nics': 1})

    def test_population_membership_and_invented_facts_fail_independently(self):
        for mutate, message in (
            (lambda f: f['computes'].append({'path': 'host'}), 'compute population'),
            (lambda f: f['internal_topology']['instances'][0]['topology']['components'].pop(), 'CPU/memory/NIC'),
            (lambda f: f['internal_topology']['instances'][0]['topology']['configured_numa']['domains'][0].update(socket_id='socket_b'), 'NUMA membership'),
            (lambda f: f['internal_topology']['instances'][0]['topology']['components'][0].update(capacity_bytes=1), 'unknown capacity'),
        ):
            with self.subTest(message=message):
                broken = copy.deepcopy(model())
                mutate(broken['fabric'])
                with self.assertRaisesRegex(ValueError, message):
                    AUDIT.audit_model('dual-epyc-9654-nps4', broken)


if __name__ == '__main__':
    unittest.main()
