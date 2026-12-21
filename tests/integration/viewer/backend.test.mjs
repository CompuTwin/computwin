import assert from 'node:assert/strict';
import {access} from 'node:fs/promises';
import {fileURLToPath} from 'node:url';
import test from 'node:test';
import {nativeTestPaths} from '../../../scripts/native_test_paths.mjs';
import {startBackend,queryBackend} from '../../../packages/extension/build/machineViewer/backend.js';

test('embedded backend serves real layout and closes its listener',async t=>{
 const root=fileURLToPath(new URL('../../../',import.meta.url));
 const {binary:executable}=nativeTestPaths(root);
 await access(executable); // Explicit real-native regression; no fake success.
 const backend=startBackend({executable,source:root+'examples/designs/rack-to-chip/design.v',cwd:root,environment:{}});
 t.after(()=>backend.close());
 const base=await backend.ready;
 const signal = new AbortController().signal;
 const layout = await queryBackend(base, '/api/layout?scope=rack', null, false, signal);
 assert.equal(layout.ok, true);
 assert.equal(layout.data.counts.computer, '8');
 assert.equal(layout.data.counts.switch, '2');
 const path = '/api/packed/cables?scope=rack';
 const page = await queryBackend(base, path, null, false, signal);
 assert.equal(page.ok, true);
 assert.deepEqual(page.data.records.string_tables.device_paths.toSorted(), [
  ...Array.from({length:8},(_,i)=>`rack/servers[${i}]/host`),
  'rack/tor_a_switch','rack/tor_b_switch',
 ].sort());
 const packed = await queryBackend(base, path, null, true, signal);
 assert.equal(packed.ok, true);
 const bytes = Buffer.from(packed.data, 'base64');
 assert.equal(bytes.toString('ascii', 0, 4), 'RTCB');
 assert.equal(bytes.readUInt16LE(4), 1);
 assert.equal(bytes.readUInt8(6), 1);
 assert.equal(bytes.readUInt32LE(8), 60);
 assert.equal(bytes.readUInt32LE(12), bytes.length);
 assert.equal(bytes.readUInt32LE(16), page.data.records.connectors.length);
 assert.equal(bytes.readUInt32LE(20), page.data.records.cable_ids.length);
 assert.equal(bytes.readUInt32LE(24), page.data.records.panel_peers.length);
 await assert.rejects(queryBackend(base,'https://example.invalid/api/layout',null,false,new AbortController().signal),/Invalid viewer API/);
 await backend.close();
 await assert.rejects(fetch(base+'/api/layout'));
});
