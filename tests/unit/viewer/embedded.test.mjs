import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import test from 'node:test';
test('embedded and native entry points are both exposed',()=>{
 const manifest=JSON.parse(readFileSync(new URL('../../../packages/extension/package.json',import.meta.url)));
 const commands=manifest.contributes.commands.map(item=>item.command);
 assert.ok(commands.includes('memdev.openMachineViewer'));
 assert.ok(commands.includes('memdev.openDetachedMachineViewer'));
});

const {EmbeddedSession}=await import('../../../packages/extension/build/machineViewer/embeddedSession.js');
const deferred=()=>{let resolve,reject;const promise=new Promise((a,b)=>{resolve=a;reject=b;});return{promise,resolve,reject};};
const launch={executable:'racktwin',source:'/machine.yaml',cwd:'/',environment:{}};
test('replacing a preparing machine closes it immediately and cannot publish its stale result',async()=>{
 const events=[],backends=[];
 const session=new EmbeddedSession(state=>events.push(state),()=>{
  const ready=deferred(),exited=deferred();
  const backend={ready:ready.promise,exited:exited.promise,closed:0,close:async()=>{backend.closed++;ready.reject(new Error('closed'));exited.resolve();}};
  backends.push({backend,ready,exited});return backend;
 });
 await session.update(launch,'');
 await session.update({...launch,source:'/second.yaml'},'');
 assert.equal(backends[0].backend.closed,1);
 backends[1].ready.resolve('http://127.0.0.1:1234');
 await new Promise(resolve=>setImmediate(resolve));
 assert.equal(session.state.source,'/second.yaml');
 assert.equal(session.state.status,'ready');
 await session.update(undefined,'Unsaved edits');
 assert.equal(session.state.status,'waiting');
 assert.equal(backends[1].backend.closed,1);
 await session.close();
 assert.equal(events.filter(state=>state.status==='ready').length,1);
});

test('old or unavailable API requests do not query an engine',async()=>{
 const session=new EmbeddedSession(()=>{});
 assert.equal((await session.request(0,'/api/layout',null,false)).ok,false);
 await session.close();
});

test('EmbeddedSession preserves ready failure message if exited settles afterward', async () => {
 const events = [];
 const ready = deferred(), exited = deferred();
 const backend = { ready: ready.promise, exited: exited.promise, close: async () => {} };
 const session = new EmbeddedSession(state => events.push(state), () => backend);
 await session.update(launch, '');
 ready.reject(new Error('unsupported backend receipt format: found 2, accepted 1'));
 await new Promise(resolve => setImmediate(resolve));
 exited.resolve();
 await new Promise(resolve => setImmediate(resolve));
 assert.equal(session.state.status, 'error');
 assert.match(session.state.message, /unsupported backend receipt format/);
 await session.close();
});

test('EmbeddedViewers #remove deletes rejected closing work from #closing', async t => {
 const { mkdtemp, mkdir, realpath, rm, writeFile } = await import('node:fs/promises');
 const { tmpdir } = await import('node:os');
 const { join } = await import('node:path');
 const { WorkspaceTargets } = await import('../../../packages/extension/build/configuration.js');
 const { EmbeddedViewers } = await import('../../../packages/extension/build/machineViewer/embedded.js');
 const { host, Uri } = await import('../freshness/editor-host.mjs');
 const dir = await realpath(await mkdtemp(join(tmpdir(), 'computwin-embedded-remove-')));
 t.after(() => rm(dir, { recursive: true, force: true }));
 const extDir = join(dir, 'ext');
 await mkdir(join(extDir, 'build', 'viewer'), { recursive: true });
 await writeFile(join(extDir, 'build', 'viewer', 'viewer.wasm'), 'wasm');
 const wsDir = join(dir, 'ws');
 await mkdir(wsDir);
 await writeFile(join(wsDir, 'memdev.json'), JSON.stringify({ version: 1, default_profile: 'one', profiles: { one: { machine: 'one.yaml', roles: {} } } }));
 await writeFile(join(wsDir, 'one.yaml'), 'type: example\n');
 const folder = { uri: Uri.file(wsDir), name: 'ws', index: 0 };
 const h = host([folder]);
 h.vscode.Uri.joinPath = (base, ...segs) => Uri.file(join(base.fsPath, ...segs));
 h.vscode.ViewColumn = { Beside: 2 };
 h.vscode.window.createWebviewPanel = () => ({
  webview: { html: '', cspSource: 'vscode-webview:', asWebviewUri: u => u, postMessage: async () => true, onDidReceiveMessage: () => ({ dispose() {} }) },
  onDidDispose: () => ({ dispose() {} }),
  reveal() {},
  dispose() {},
 });
 h.vscode.commands.executeCommand = async () => {};
 const targets = new WorkspaceTargets(h.vscode, h.context);
 t.after(async () => { targets.dispose(); await targets.settled(); await targets.publications.close(); });
 await targets.select({ workspaceUri: folder.uri.toString(), profile: 'one' });
 const viewers = new EmbeddedViewers(h.vscode, targets, Uri.file(extDir));
 t.mock.method(EmbeddedSession.prototype, 'update', async () => {});
 t.mock.method(EmbeddedSession.prototype, 'close', async () => { throw new Error('embedded close failed'); });
 await viewers.open({ workspaceUri: folder.uri.toString() });
 h.folders([], [folder]);
 await new Promise(resolve => setTimeout(resolve, 20));
 assert.ok(h.errors.some(msg => msg.includes('embedded close failed')));
 await viewers.close();
});
