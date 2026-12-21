import { test } from 'node:test';
import assert from 'node:assert/strict';
import { machineTools } from '@memdev/core/target-client';
import { developmentContractVersion } from '@memdev/contracts';

test('target client operations use the v1 machine contracts', () => {
  assert.equal(developmentContractVersion, 1);
  assert.deepEqual(Object.values(machineTools).sort(), [
    'capabilities', 'connections', 'inspect', 'list-components', 'list-dependencies',
    'release', 'resolve', 'validate',
  ]);
});
