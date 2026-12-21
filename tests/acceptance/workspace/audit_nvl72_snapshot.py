"""Independent population oracle for exact JSON artifacts displayed in the editor."""
import hashlib
import json
import sys
from pathlib import Path

source_path, materialized_path = map(Path, sys.argv[1:3])
source = json.loads(source_path.read_text())
view = json.loads(materialized_path.read_text())
assert source['format'] == 'computwin.system-model.v1'
assert view['artifact_format'] == 'computwin-development-materialized-v1'
assert view['snapshot_fingerprint'] == sys.argv[3]
assert view['engine']['build_id'] == sys.argv[4]
assert view['source']['kind'] == 'system_model'
assert view['source']['sha256'] == 'sha256:' + hashlib.sha256(source_path.read_bytes()).hexdigest()
fabric = source['fabric']
view = view['materialized']
assert view['kind'] == 'materialized'
computes = [device for device in view['devices'] if device['node_kind'] == 'compute']
switches = [device for device in view['devices'] if device['node_kind'] == 'nv_switch']
assert len(computes) == 18 and len(switches) == 9
compute_racks = {device['rack_id'] for device in computes}
assert compute_racks == {'DC/HALL/ROW_0/RACK_0'}
assert {device['rack_id'] for device in switches} == compute_racks
assert all(device['hardware_facts']['configured_gpu_count'] == 4 for device in computes)
assert sum(device['hardware_facts']['configured_gpu_count'] for device in computes) == 72
owners = {device['path'] for device in computes}
instances = [row for row in fabric['internal_topology']['instances'] if row['owner_path'] in owners]
assert len(instances) == 18
assert all(sum(c['kind'] == 'gpu_package' for c in row['topology']['components']) == 4 for row in instances)
assert all(sum(c['kind'] == 'nic' for c in row['topology']['components']) == 4 for row in instances)
# The native model represents configured 800G NIC partitions as two 400G
# terminal slices. It does not invent a populated transceiver inventory.
partitions = [part for device in computes for part in device['hardware_facts']['port_capacity_partitions']]
assert len(partitions) == 72
assert all(len(device['hardware_facts']['port_capacity_partitions']) == 4 for device in computes)
assert all(part['capacity_bps'] == 800_000_000_000 for part in partitions)
assert all(len(part['slices']) == 2 and all(face['capacity_bps'] == 400_000_000_000 for face in part['slices']) for part in partitions)
assert all(part['lane_mapping_unknown'] for part in partitions)
assert all(device['num_ports'] == len(device['ports']) == 8 for device in computes)
assert sum(device['num_ports'] for device in computes) == 144
terminals = {face['terminal'] for part in partitions for face in part['slices']}
connectors = [row for row in view['connectors'] if row.get('bind_port') in terminals]
assert len(connectors) == 144 and all(row['connector_type'] == 'Mpo8' for row in connectors)
assert len(fabric['required_reachability_domains']) == 4
racks = {rack['id'] for rack in view['racks']}
assert compute_racks < racks
print(json.dumps({'compute_racks': 1, 'compute_trays': 18, 'nvswitch_trays': 9, 'modeled_gpus': 72,
 'configured_nic_partitions': 72, 'configured_nic_capacity_gbps': 800, 'compute_connector_ports': 144,
 'fabric_planes': 4, 'support_racks': len(racks - compute_racks),
 'provenance': 'Hash-verified native model and materialization displayed by VS Code; configured 800G two-face NIC partitions, unknown electrical lane mapping and no claimed transceiver inventory. Runtime placement/performance and physical power remain unobserved.'}))
