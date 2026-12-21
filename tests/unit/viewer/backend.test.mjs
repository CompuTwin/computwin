import assert from 'node:assert/strict';
import {access,chmod,mkdtemp,readFile,rm,writeFile} from 'node:fs/promises';
import {dirname,join} from 'node:path';
import {tmpdir} from 'node:os';
import test from 'node:test';
import {createServer} from 'node:http';
import {queryBackend,startBackend} from '../../../packages/extension/build/machineViewer/backend.js';

test('closing during backend launch settles without creating a listener',async()=>{
 const backend=startBackend({executable:'/missing/racktwin',source:'/input.yaml',cwd:'/',environment:{}});
 await backend.close();
 await assert.rejects(backend.ready,/closed/);
});
test('missing backend executable reports an actionable failure and closes',async()=>{
 const backend=startBackend({executable:'/missing/racktwin',source:'/input.yaml',cwd:'/',environment:{}});
 await assert.rejects(backend.ready,/ENOENT/);
 await backend.close();
});

async function fakeEngine(t,version){
 const directory=await mkdtemp(join(tmpdir(),'computwin-backend-test-'));
 t.after(()=>rm(directory,{recursive:true,force:true}));
 const executable=join(directory,'engine.mjs');
 const receipt=`{version:${version},api_url:'http://127.0.0.1:43210'}`;
 await writeFile(executable,`#!/usr/bin/env node\nimport {writeFileSync} from 'node:fs';\nwriteFileSync(process.argv[process.argv.indexOf('--session-file')+1],JSON.stringify(${receipt}));\nsetInterval(()=>{},1000);\n`);
 await chmod(executable,0o755);
 return startBackend({executable,source:'/input.yaml',cwd:directory,environment:{}});
}
test('backend receipt version 1 is read and any other version is rejected with the common message',async t=>{
 const current=await fakeEngine(t,1);
 assert.equal(await current.ready,'http://127.0.0.1:43210');
 await current.close();
 for(const version of [0,2]){
  const other=await fakeEngine(t,version);
  await assert.rejects(other.ready,new Error(`unsupported backend receipt format: found ${version}, accepted 1`));
  await other.close();
 }
});

test('packed cable requests negotiate binary or JSON and preserve image bytes', async t => {
  const data = Buffer.from([82, 84, 67, 66, 0, 255]);
  const server = createServer((req, res) => {
    if (req.url === '/assets/device.png' || req.headers.accept === 'application/octet-stream') {
      res.end(data);
    } else {
      res.setHeader('Content-Type', 'application/json');
      res.end('{"cables":[]}');
    }
  });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  t.after(() => new Promise(resolve => server.close(resolve)));
  const base = 'http://127.0.0.1:' + server.address().port;
  const signal = new AbortController().signal;
  for (const path of ['/api/packed/cables?scope=rack', '/assets/device.png']) {
    assert.deepEqual(await queryBackend(base, path, null, true, signal), { ok: true, data: data.toString('base64') });
  }
  assert.deepEqual(await queryBackend(base, '/api/packed/cables', null, false, signal), { ok: true, data: {cables: []} });
});

test('startBackend tolerates partial ready.json SyntaxError and cleans up child and tempdir on startup failure', async t => {
  const directory = await mkdtemp(join(tmpdir(), 'computwin-backend-partial-'));
  t.after(() => rm(directory, { recursive: true, force: true }));

  const partialExe = join(directory, 'partial.mjs');
  await writeFile(partialExe, `#!/usr/bin/env node
    import { writeFileSync } from 'node:fs';
    const receipt = process.argv[process.argv.indexOf('--session-file') + 1];
    writeFileSync(receipt, '{"version":1,');
    setTimeout(() => writeFileSync(receipt, JSON.stringify({ version: 1, api_url: 'http://127.0.0.1:43211' })), 120);
    setInterval(() => {}, 1000);
  `);
  await chmod(partialExe, 0o755);
  const okBackend = startBackend({ executable: partialExe, source: '/input.yaml', cwd: directory, environment: {} });
  t.after(() => okBackend.close());
  assert.equal(await okBackend.ready, 'http://127.0.0.1:43211');
  await okBackend.close();

  const badExe = join(directory, 'bad.mjs');
  const metaPath = join(directory, 'bad-meta.json');
  await writeFile(badExe, `#!/usr/bin/env node
    import { writeFileSync } from 'node:fs';
    const receipt = process.argv[process.argv.indexOf('--session-file') + 1];
    writeFileSync(${JSON.stringify(metaPath)}, JSON.stringify({ pid: process.pid, receipt }));
    writeFileSync(receipt, JSON.stringify({ version: 2, api_url: 'http://127.0.0.1:43212' }));
    process.on('SIGTERM', () => {});
    setInterval(() => {}, 1000);
  `);
  await chmod(badExe, 0o755);
  const badBackend = startBackend({ executable: badExe, source: '/input.yaml', cwd: directory, environment: {} }, { killGraceMs: 100 });
  await assert.rejects(badBackend.ready, /unsupported backend receipt format/);
  const meta = JSON.parse(await readFile(metaPath, 'utf8'));
  assert.throws(() => process.kill(meta.pid, 0), { code: 'ESRCH' });
  await assert.rejects(access(dirname(meta.receipt)), { code: 'ENOENT' });
  await badBackend.close();
});
