import assert from 'node:assert/strict';
import {mkdtemp, mkdir, readFile, writeFile, rm, access} from 'node:fs/promises';
import {dirname, join} from 'node:path';
import {tmpdir} from 'node:os';
import test from 'node:test';
import {openViewer} from '../../../packages/extension/build/machineViewer/session.js';

async function until(read) {
  for (let i=0; i<300; i++) {
    try { const value=await read(); if(value) return value; } catch {}
    await new Promise(resolve=>setTimeout(resolve,10));
  }
  assert.fail('viewer child did not settle');
}

test('real child receives literal arguments, serialized state, and closes before scratch removal', {skip: process.platform==='win32'}, async t=>{
  const directory=await mkdtemp(join(tmpdir(),'viewer adapter '));
  t.after(()=>rm(directory,{recursive:true,force:true}));
  const executable=join(directory,'fake racktwin');
  const record=join(directory,'record.json');
  const source=join(directory,'machine $(literal).yaml');
  await writeFile(executable, '#!'+process.execPath+'\n'+`
    const fs=require('node:fs');
    const args=process.argv.slice(2), feed=args[3];
    let last;
    setInterval(()=>{
      const state=JSON.parse(fs.readFileSync(feed,'utf8'));
      if(state.generation!==last) {
        last=state.generation;
        fs.writeFileSync(process.env.VIEWER_RECORD,JSON.stringify({args,state,cwd:process.cwd()}));
      }
      if(state.status==='closed') process.exit(0);
    },10);
  `, {mode:0o755});
  const session=await openViewer({executable,source,cwd:directory,environment:{VIEWER_RECORD:record}});
  t.after(()=>session.close());
  const initial=await until(async()=>JSON.parse(await readFile(record,'utf8')));
  assert.deepEqual(initial.args.slice(0,3),['view',source,'--editor-session']);
  assert.equal(initial.state.status,'waiting');
  const feed=initial.args[3];
  await Promise.all([session.publish({version:1,generation:1,status:'waiting',source,message:'dirty'}),
    session.publish({version:1,generation:2,status:'ready',source,message:'saved'})]);
  const saved=await until(async()=>{const item=JSON.parse(await readFile(record,'utf8'));return item.state.generation===2&&item;});
  assert.equal(saved.state.status,'ready');
  await Promise.all([session.close(),session.close()]);
  await session.exited;
  assert.equal(JSON.parse(await readFile(record,'utf8')).state.status,'closed');
  await assert.rejects(access(feed),{code:'ENOENT'});
});

test('missing CLI reports the spawn failure',async()=>{
  await assert.rejects(openViewer({executable:'/missing/racktwin-viewer-test',source:'/machine.yaml',cwd:tmpdir(),environment:{}}),{code:'ENOENT'});
});

test('openViewer recovers tail after publish failure and kills unresponsive children on close', {skip: process.platform==='win32', timeout: 2000}, async t => {
  const directory = await mkdtemp(join(tmpdir(), 'viewer-recover-'));
  t.after(() => rm(directory, { recursive: true, force: true }));
  const executable = join(directory, 'stubborn');
  const feedRecord = join(directory, 'feed-path.txt');
  await writeFile(executable, '#!' + process.execPath + '\n' + `
    const fs = require('node:fs');
    const feed = process.argv[5];
    fs.writeFileSync(${JSON.stringify(feedRecord)}, JSON.stringify({ pid: process.pid, feed }));
    process.on('SIGTERM', () => {});
    setInterval(() => {}, 100);
  `, { mode: 0o755 });
  const session = await openViewer({ executable, source: '/machine.yaml', cwd: directory, environment: {} }, { closeTimeoutMs: 50, killTimeoutMs: 50 });
  const { pid, feed } = await until(async () => JSON.parse(await readFile(feedRecord, 'utf8')));
  t.after(() => { try { process.kill(pid, 'SIGKILL'); } catch {} });
  await mkdir(feed + '.next');
  await assert.rejects(session.publish({ version: 1, generation: 1, status: 'ready', source: '/machine.yaml', message: 'fail' }));
  await rm(feed + '.next', { recursive: true, force: true });
  await session.publish({ version: 1, generation: 2, status: 'ready', source: '/machine.yaml', message: 'recovered' });
  const written = JSON.parse(await readFile(feed, 'utf8'));
  assert.equal(written.generation, 2);
  await session.close();
  assert.throws(() => process.kill(pid, 0), { code: 'ESRCH' });
  await assert.rejects(access(dirname(feed)), { code: 'ENOENT' });
});
