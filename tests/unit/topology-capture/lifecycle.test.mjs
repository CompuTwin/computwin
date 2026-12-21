import test from 'node:test';
import assert from 'node:assert/strict';
import { TargetSessionClient } from '@memdev/core/target-client';
import { captureDefinition } from '@memdev/core/capture';

const options = { executable: '/fixture/server', root: '/fixture', stdlib: '/fixture/stdlib',
  worker: '/fixture/worker', scratch: '/fixture/scratch', machine: '/fixture/machine.yaml',
  strategy: 'numa', owner: 'Lab.host' };

function fixture(t, failures = {}) {
  const events = [];
  const snapshot = { session_id: 'fixture-session', snapshot_id: 'fixture-snapshot', fingerprint: 'fixture' };
  t.mock.method(TargetSessionClient, 'connect', async () => ({
    capabilities: { limits: { default_page_size: 100 } },
    async call(tool, request) {
      assert.equal(request.contract_version, 1, `v1 request required for ${tool}`);
      events.push(tool);
      if (failures[tool]) throw failures[tool];
      if (tool === 'computwin_resolve_machine') return { status: 'ok', snapshot, source: { uri: 'file:///fixture/machine.yaml' } };
      if (tool === 'computwin_list_components') return { status: 'ok', items: [], next_cursor: null };
      if (tool === 'computwin_release_machine') return { status: 'ok', snapshot };
      throw new Error(`Unexpected fixture operation ${tool}`);
    },
    async close() { events.push('close'); if (failures.close) throw failures.close; },
  }));
  return { events, snapshot };
}

test('release failure preserves the completed capture and still closes the client', async t => {
  const release = new Error('fixture release failed');
  const { events, snapshot } = fixture(t, { computwin_release_machine: release });
  await assert.rejects(captureDefinition(options), error => {
    assert.equal(error, release);
    assert.equal(error.capture.snapshot, snapshot);
    assert.deepEqual(error.capture.details, []);
    assert.equal(error.capture.calls.at(-1).tool, 'computwin_release_machine');
    assert.match(error.capture.cleanup_errors[0].message, /release failed/);
    return true;
  });
  assert.equal(events.at(-1), 'close');
});

test('cleanup failures do not replace the query failure or discard its transcript', async t => {
  const query = new Error('fixture query failed');
  const { events } = fixture(t, { computwin_list_components: query,
    computwin_release_machine: new Error('fixture release failed'), close: new Error('fixture close failed') });
  await assert.rejects(captureDefinition(options), error => {
    assert.equal(error, query);
    assert.deepEqual(error.capture.calls.map(call => call.tool), [
      'computwin_resolve_machine', 'computwin_list_components', 'computwin_release_machine']);
    assert.deepEqual(error.capture.cleanup_errors.map(error => error.stage), ['release', 'close']);
    return true;
  });
  assert.equal(events.at(-1), 'close');
});

test('close failure after release includes the otherwise completed capture', async t => {
  const close = new Error('fixture close failed');
  fixture(t, { close });
  await assert.rejects(captureDefinition(options), error => {
    assert.equal(error, close);
    assert.equal(error.capture.source.uri, 'file:///fixture/machine.yaml');
    assert.equal(error.capture.calls.at(-1).tool, 'computwin_release_machine');
    assert.equal(error.capture.cleanup_errors[0].stage, 'close');
    return true;
  });
});
