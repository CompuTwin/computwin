import test from 'node:test';
import assert from 'node:assert/strict';
import { mkdtemp, readFile, writeFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

test('a failed fact projection retains the completed native transcript', async t => {
  const directory = await mkdtemp(join(tmpdir(), 'memdev-capture-cli-'));
  t.after(() => rm(directory, { recursive: true, force: true }));
  const preload = join(directory, 'fixture.mjs');
  const client = new URL('../../../packages/core/build/targetClient.js', import.meta.url).href;
  // The service test supplies a completed capture with no CPU/memory members.
  // Projection must fail, while its input and successful release remain reviewable.
  await writeFile(preload, `import { TargetSessionClient } from ${JSON.stringify(client)};
    const snapshot = { session_id: 'fixture', snapshot_id: 'fixture', fingerprint: 'fixture' };
    TargetSessionClient.connect = async () => ({ capabilities: { limits: { default_page_size: 100 } },
      async call(tool) {
        if (tool === 'computwin_resolve_machine') return { status: 'ok', snapshot, source: { uri: 'file:///fixture/machine.yaml' } };
        if (tool === 'computwin_list_components') return { status: 'ok', items: [], next_cursor: null };
        if (tool === 'computwin_release_machine') return { status: 'ok', snapshot };
        throw new Error('Unexpected fixture operation ' + tool);
      }, async close() {} });
  `);
  const out = join(directory, 'facts.json');
  const result = spawnSync(process.execPath, ['--import', preload,
    fileURLToPath(new URL('../../../scripts/capture_machine.mjs', import.meta.url)),
    '--bundle', directory, '--machine', join(directory, 'machine.yaml'), '--root', directory,
    '--owner', 'Lab.host', '--scratch', join(directory, 'scratch'), '--out', out, '--numa-facts'],
    { encoding: 'utf8' });
  assert.equal(result.status, 1, result.stderr);
  const receipt = JSON.parse(await readFile(out + '.failure.json', 'utf8'));
  assert.match(receipt.error.message, /CPU and memory membership/);
  assert.equal(receipt.partial.source.uri, 'file:///fixture/machine.yaml');
  assert.equal(receipt.partial.calls.at(-1).tool, 'computwin_release_machine');
  assert.deepEqual(JSON.parse(await readFile(out + '.capture.json', 'utf8')), receipt.partial);
});

test('include-components exposes rack components and rejects NUMA use', async t => {
  const directory = await mkdtemp(join(tmpdir(), 'memdev-capture-components-cli-'));
  t.after(() => rm(directory, { recursive: true, force: true }));
  const preload = join(directory, 'fixture.mjs');
  const client = new URL('../../../packages/core/build/targetClient.js', import.meta.url).href;
  await writeFile(preload, `import { TargetSessionClient } from ${JSON.stringify(client)};
    const snapshot = { session_id: 'fixture', snapshot_id: 'fixture', fingerprint: 'fixture' };
    TargetSessionClient.connect = async () => ({ capabilities: { limits: { default_page_size: 100 } },
      async call(tool, request) {
        if (tool === 'computwin_resolve_machine') return { status: 'ok', snapshot, source: { uri: 'file:///fixture/model.sqlite' } };
        if (tool === 'computwin_list_components') return { status: 'ok', items: request.kinds[0] === 'device' ? [{entity:{kind:'device',path:'opaque-host'}}] : [{entity:{kind:'internal_component',owner_path:'opaque-host',component_id:'gpu'}}], next_cursor: null };
        if (tool === 'computwin_inspect_component') return {status:'ok',detail:{entity:request.entity,properties: request.entity.kind === 'device' ? {rack_id:{state:'known',value:'rack'}} : {component_kind:{state:'known',value:'gpu_package'}}}};
        if (tool === 'computwin_release_machine') return { status: 'ok', snapshot };
        throw new Error('Unexpected fixture operation ' + tool);
      }, async close() {} });
  `);
  const out = join(directory, 'capture.json');
  const args = ['--import', preload,
    fileURLToPath(new URL('../../../scripts/capture_machine.mjs', import.meta.url)),
    '--bundle', directory, '--machine', join(directory, 'model.sqlite'), '--root', directory,
    '--owner', 'rack', '--scratch', join(directory, 'scratch'), '--out', out, '--include-components'];
  const rack = spawnSync(process.execPath, [...args, '--kind', 'rack'], { encoding: 'utf8' });
  assert.equal(rack.status, 0, rack.stderr);
  const capture = JSON.parse(await readFile(out, 'utf8'));
  assert.deepEqual(capture.components.map(c=>c.entity), [{kind:'internal_component',owner_path:'opaque-host',component_id:'gpu'}]);
  assert.equal(capture.calls.at(-1).tool, 'computwin_release_machine');
  const numa = spawnSync(process.execPath, [...args, '--kind', 'numa'], { encoding: 'utf8' });
  assert.equal(numa.status, 1);
  assert.match(numa.stderr, /--include-components needs --kind rack, nvl or device/);
});


test('device CLI selects an exact owner and captures components and connections', async t => {
  const directory = await mkdtemp(join(tmpdir(), 'memdev-device-cli-'));
  t.after(() => rm(directory, { recursive: true, force: true }));
  const preload = join(directory, 'fixture.mjs');
  const client = new URL('../../../packages/core/build/targetClient.js', import.meta.url).href;
  await writeFile(preload, `import { TargetSessionClient } from ${JSON.stringify(client)};
    const snapshot = {session_id:'fixture',snapshot_id:'fixture',fingerprint:'fixture'};
    TargetSessionClient.connect = async () => ({capabilities:{limits:{default_page_size:100}},
      async call(tool, request) {
        if(tool === 'computwin_resolve_machine') return {status:'ok',snapshot,source:{uri:'file:///fixture/model.sqlite'}};
        if(tool === 'computwin_inspect_component') return {status:'ok',detail:{entity:request.entity,properties:{rack_id:{state:'unknown',reason:'not_modeled'}}}};
        if(tool === 'computwin_list_components') {
          if(request.hierarchy_scope || request.owner_path !== 'opaque/device[0]' || request.kinds[0] !== 'internal_component') throw new Error('invalid explicit device enumeration');
          return {status:'ok',items:[],next_cursor:null};
        }
        if(tool === 'computwin_query_connections') return {status:'ok',items:[],next_cursor:null};
        if(tool === 'computwin_release_machine') return {status:'ok',snapshot};
        throw new Error('Unexpected fixture operation '+tool);
      },async close() {}});
  `);
  const out = join(directory, 'capture.json');
  const result = spawnSync(process.execPath, ['--import', preload,
    fileURLToPath(new URL('../../../scripts/capture_machine.mjs', import.meta.url)),
    '--bundle', directory, '--machine', join(directory, 'model.sqlite'), '--root', directory,
    '--owner', 'opaque/device[0]', '--scratch', join(directory, 'scratch'), '--out', out,
    '--kind', 'device', '--include-components'], {encoding:'utf8'});
  assert.equal(result.status, 0, result.stderr);
  const capture = JSON.parse(await readFile(out, 'utf8'));
  assert.equal(capture.strategy, 'device');
  assert.deepEqual(capture.scope, {owner:'opaque/device[0]'});
  assert.deepEqual(capture.details[0].entity, {kind:'device',path:'opaque/device[0]'});
  assert.equal(capture.details[0].properties.rack_id.state,'unknown');
  assert.deepEqual(capture.components, []);
  assert.deepEqual(capture.connections, []);
  assert.equal(capture.calls.at(-1).tool, 'computwin_release_machine');
});
