import assert from 'node:assert/strict';
import { mkdtemp, readFile, writeFile, stat, rm } from 'node:fs/promises';
import { createReadStream } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createHash } from 'node:crypto';
import { constants } from 'node:buffer';
const { writeCapture } = await import('../../../examples/workloads/riscv-life/capture_writer.mjs');
const scratch = await mkdtemp(join(tmpdir(), 'racktwin-writer-test-'));
try {
  const output = join(scratch, 'capture.json');
  const keyed = { toJSON(key) { return {key, unicode:'雪', quote:'"\\\n'}; } };
  const capture = {version:1, details:[keyed, undefined, NaN, , {nested:[false,null]}], components:[], connections:[{id:1}], calls:[{tool:'release',status:'ok'}], omitted:undefined, meta:keyed};
  await writeCapture(output, capture);
  assert.equal(await readFile(output,'utf8'), JSON.stringify(capture));
  assert.deepEqual(JSON.parse(await readFile(output,'utf8')), JSON.parse(JSON.stringify(capture)));
  await assert.rejects(writeCapture(output, {details:[]}), {code:'EEXIST'});
  assert.equal(await readFile(output,'utf8'), JSON.stringify(capture));
  const broken = join(scratch, 'broken.json');
  await assert.rejects(writeCapture(broken, {details:[{payload:'x'.repeat(128 * 1024)}, {toJSON(){throw new Error('bad record');}}]}), /bad record/);
  await assert.rejects(stat(broken), {code:'ENOENT'});
  console.log('PASS bounded bytes/parsed equivalence, exclusive ownership, failed-record partial cleanup');
  if (process.argv.includes('--large')) {
    const largeDirectory = await mkdtemp('/tmp/racktwin-rt520/artifacts/capture-writer-');
    const large = join(largeDirectory, 'capture.json');
    const record = {payload:'x'.repeat(1024 * 1024)};
    const count = 544;
    const details = Array(count).fill(record);
    const prefix = '{"details":[', suffix = '],"calls":[{"tool":"release","status":"ok"}]}';
    const encoded = JSON.stringify(record);
    const expected = createHash('sha256').update(prefix);
    for (let i=0;i<count;i++) expected.update((i?',':'') + encoded);
    expected.update(suffix);
    await writeCapture(large, {details, calls:[{tool:'release',status:'ok'}]});
    const actual = createHash('sha256');
    let bytes=0, tail='';
    for await (const chunk of createReadStream(large)) {actual.update(chunk); bytes+=chunk.length; tail=(tail+chunk.toString()).slice(-suffix.length);}
    assert.equal(bytes, Buffer.byteLength(prefix)+count*Buffer.byteLength(encoded)+count-1+Buffer.byteLength(suffix));
    assert.ok(bytes > constants.MAX_STRING_LENGTH);
    assert.equal(actual.digest('hex'), expected.digest('hex'));
    assert.equal(tail,suffix);
    console.log(JSON.stringify({pass:true,output:large,records:count,bytes,maxStringLength:constants.MAX_STRING_LENGTH,maxRSSKiB:process.resourceUsage().maxRSS,heapLimitMiB:2048}));
  }
} finally { await rm(scratch,{recursive:true,force:true}); }
