import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { numaFacts } from '@memdev/core/capture';

const read = async path => JSON.parse(await readFile(new URL(path,import.meta.url),'utf8'));
test('native membership projection agrees with the portable language input',async()=>{
  const raw=await read('../../../examples/case_studies/fixtures/numa.json');
  const view=await read('../../../examples/portable-stencil/machines/numa.json');
  const projected = numaFacts(raw);
  assert.equal(projected.format, 'computwin-numa-facts-v1');
  assert.equal(view.format, 'computwin-numa-facts-v1');
  assert.deepEqual(projected.domains,view.domains);
});
test('unknown membership and conflicting owners are explicit failures',async()=>{
  const raw=await read('../../../examples/case_studies/fixtures/numa.json');
  const absent=structuredClone(raw);
  absent.details[0].properties.configured_numa_socket_id={state:'unknown',reason:'not_observed'};
  assert.throws(()=>numaFacts(absent),/Unknown/);
  raw.details[0].entity.owner_path='different.owner';
  assert.throws(()=>numaFacts(raw),/owner/);
});

test('known membership values must have usable string identities', async () => {
  const raw = await read('../../../examples/case_studies/fixtures/numa.json');
  for (const key of ['configured_numa_domain_id', 'configured_numa_socket_id']) {
    for (const value of [undefined, null, 0, {}, '']) {
      const invalid = structuredClone(raw);
      const domain = invalid.details[0].properties.configured_numa_domain_id.value;
      for (const detail of invalid.details) {
        if (detail.properties.configured_numa_domain_id?.value === domain) {
          detail.properties[key] = { state: 'known', value };
        }
      }
      assert.throws(() => numaFacts(invalid), /identity|string/, `${key}: ${JSON.stringify(value)}`);
    }
  }
  for (const value of [undefined, 0, '']) {
    const invalid = structuredClone(raw);
    invalid.details[0].entity.component_id = value;
    assert.throws(() => numaFacts(invalid), /identity|string/);
  }
});
