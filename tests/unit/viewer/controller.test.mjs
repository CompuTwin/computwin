import assert from 'node:assert/strict';
import {mkdtemp, mkdir, realpath, writeFile, rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import test from 'node:test';
import {WorkspaceTargets} from '../../../packages/extension/build/configuration.js';
import {MachineViewers} from '../../../packages/extension/build/machineViewer/controller.js';
import {dependencyFixture} from '../freshness/dependency-fixture.mjs';
import {host, Uri} from '../freshness/editor-host.mjs';

const until = async predicate => {
  for (let i=0; i<300; i++) {if (predicate()) return; await new Promise(resolve=>setTimeout(resolve,5));}
  assert.fail('viewer update did not settle');
};
async function setup(t, launcher) {
  const path = await realpath(await mkdtemp(join(tmpdir(),'racktwin-viewer-tests-')));
  const folder = {uri: Uri.file(path), name:'Machine design', index:0};
  await writeFile(join(path,'memdev.json'), JSON.stringify({version:1, default_profile:'one', profiles:{one:{machine:'one.yaml',roles:{}},two:{machine:'two.yaml',roles:{}}}}));
  for (const name of ['one','two']) await writeFile(join(path,name+'.yaml'),'type: example\n');
  const h = host([folder]);
  h.vscode.commands.executeCommand = async command => {
    assert.equal(command, 'memdev.resolveMachine');
  };
  const targets = new WorkspaceTargets(h.vscode,h.context);
  const launches=[], updates=[];
  let closeCount=0, exit;
  const exited = new Promise(resolve=>{exit=resolve;});
  const viewers = new MachineViewers(h.vscode, targets, launcher ?? (async args => {
    launches.push(args); return {publish:async update=>{updates.push(update);},exited,
      close:async()=>{closeCount++;exit();}};
  }));
  const select = profile=>targets.select({workspaceUri:folder.uri.toString(),profile});
  t.after(async()=>{await viewers.close();targets.dispose();await targets.settled();await targets.publications.close();await rm(path,{recursive:true,force:true});});
  await select('one');
  return {...h,path,folder,targets,viewers,select,launches,updates,closed:()=>closeCount};
}

test('one viewer follows saved edits, dirty state and profile changes for the selected root',async t=>{
  const h=await setup(t);
  await h.viewers.open(); await h.viewers.open();
  assert.equal(h.launches.length,1);
  assert.equal(h.launches[0].executable,'computwin');
  const manifest=JSON.parse(await (await import('node:fs/promises')).readFile(new URL('../../../packages/extension/package.json',import.meta.url),'utf8'));
  assert.equal(manifest.contributes.configuration.properties['memdev.viewer.executable'].default,'computwin');
  assert.equal(h.updates.at(-1).source,join(h.path,'one.yaml'));
  const document=h.document(join(h.path,'one.yaml'));
  h.change(document,true);
  await until(()=>h.updates.at(-1)?.status==='waiting' && /unsaved/i.test(h.updates.at(-1).message));
  const previous=h.updates.at(-1).generation;
  await writeFile(join(h.path,'one.yaml'),'type: changed\n');
  h.save(document);
  await until(()=>h.updates.at(-1)?.status==='ready');
  assert.ok(h.updates.at(-1).generation>previous);
  await h.select('two');
  await until(()=>h.updates.at(-1)?.source===join(h.path,'two.yaml'));
  assert.equal(h.launches.length,1,'profile changes keep the existing desktop');
  h.folders([],[h.folder]);
  await until(()=>h.closed()===1);
});

test('unrelated edits do not reload the machine and failed settings/targets are explicit',async t=>{
  const h=await setup(t);
  await h.viewers.open();
  const count=h.updates.length;
  const document=h.document(join(h.path,'unrelated.py'));
  h.change(document,true);h.save(document);
  await new Promise(resolve=>setTimeout(resolve,150));
  assert.equal(h.updates.length,count);
  await writeFile(join(h.path,'memdev.json'),'{bad');
  h.file('change',join(h.path,'memdev.json'));
  await until(()=>h.updates.at(-1)?.status==='error');
  await h.viewers.close();
  assert.equal(h.closed(),1);
});

test('closing during launch owns the eventual child and cannot publish ready afterward',async t=>{
  let started, finish, didClose=false;
  const began=new Promise(resolve=>{started=resolve;});
  const delayed=new Promise(resolve=>{finish=resolve;});
  const h=await setup(t,async()=>{started();await delayed;return {
    publish:async()=>assert.fail('closed viewer published ready'),
    exited:Promise.resolve(),close:async()=>{didClose=true;},
  };});
  const opening=h.viewers.open();await began;
  const closing=h.viewers.close();finish();await Promise.all([opening,closing]);
  assert.equal(didClose,true);
});


test('opening the viewer discovers dependencies before publishing its ready state',async t=>{
  const h=await setup(t);
  await mkdir(join(h.path,'catalog'));
  await writeFile(join(h.path,'catalog/a.yaml'),'consumed');
  await writeFile(join(h.path,'catalog/b.yaml'),'member');
  let resolutions=0;
  h.vscode.commands.executeCommand=async(command,request)=>{
    assert.equal(command,'memdev.resolveMachine');
    assert.equal(request.workspaceUri,h.folder.uri.toString());
    resolutions++;
    const target=h.targets.selected(request.workspaceUri);
    const fixture=dependencyFixture(request.workspaceUri);
    fixture.input.machine.source.uri=target.machineUri;
    fixture.records.at(-1).uri=target.machineUri;
    await h.targets.trackMachineDependencies(request.workspaceUri,target,fixture.input);
  };
  await h.viewers.open();
  assert.equal(resolutions,1,'Viewer must discover consumed machine inputs');
  const before=h.updates.at(-1).generation;
  h.file('change',join(h.path,'catalog/a.yaml'));
  await until(()=>h.updates.at(-1)?.status==='ready' && h.updates.at(-1).generation>before);
});

test('failed machine resolution prevents launching a viewer without dependency watches',async t=>{
  const h=await setup(t);
  h.vscode.commands.executeCommand=async()=>{throw new Error('native resolver unavailable');};
  await assert.rejects(h.viewers.open(),/native resolver unavailable/);
  assert.equal(h.launches.length,0);
});

test('controller #remove deletes rejected closing work from #closing so viewers.close() settles', async t => {
  let failClose = true;
  const h = await setup(t, async () => ({
    publish: async () => {},
    exited: new Promise(() => {}),
    close: async () => { if (failClose) throw new Error('close failed'); },
  }));
  await h.viewers.open();
  h.folders([], [h.folder]);
  await until(() => h.errors.some(msg => msg.includes('close failed')));
  failClose = false;
  await h.viewers.close();
});
