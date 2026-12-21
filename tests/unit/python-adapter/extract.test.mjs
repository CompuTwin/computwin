import test from 'node:test';
import assert from 'node:assert/strict';
import { extractPython } from '../../../packages/python-adapter/build/index.js';
const extract = (text, version = 1) => extractPython({ uri: 'file:///source.py', text, buffer_origin: 'editor', document_version: version });
const imports = 'from memdev_hints import workload, PreferMemory\nfrom typing import Annotated\n';

test('actual parser inventories unannotated, async, nested, methods and every parameter', async () => {
  const text = 'def ordinary(x, /, y=1, *, z: int=2, **kw):\n    async def nested(a):\n        pass\nclass C:\n    def method(self, *args):\n        pass\n';
  const result = await extract(text);
  assert.equal(result.extraction.state, 'supported');
  assert.deepEqual(result.scopes.filter(s => s.kind === 'symbol').map(s => s.symbol), ['ordinary','ordinary.nested','C.method']);
  assert.deepEqual(result.scopes.filter(s => s.kind === 'parameter').map(s => s.parameter), ['x','y','z','kw','a','self','args']);
  for (const scope of result.scopes) assert.ok(text.slice(scope.span.start, scope.span.end).length > 0);
});

test('direct/module aliases extract exact strings, parameter intent and stacked conflicts', async () => {
  const text = 'import memdev_hints as mh\nimport typing as t\nfrom memdev_hints import workload as task\n@task(target="cpu")\n@mh.workload(target="gpu",access="sequential")\nasync def f(x: t.Annotated[int, mh.PreferMemory(role=" mémoire 😀 "), "other metadata"]):\n    return x\n';
  const result = await extract(text);
  assert.equal(result.diagnostics.length,0);
  assert.deepEqual(result.declarations.map(d => ({...d.intent})), [{target_role:'cpu'},{target_role:'gpu',access:'sequential'},{memory_role:' mémoire 😀 '}]);
  assert.equal(result.declarations[2].scope.parameter,'x');
  assert.match(text.slice(result.declarations[0].origin.location.span.start,result.declarations[0].origin.location.span.end), /^@task/);
});

test('module rebinding, nested parameters, star imports and conditional imports never guess hints', async () => {
  const texts = [
    imports+'workload = fake\n@workload(target="cpu")\ndef f(): pass\n',
    imports+'def outer(workload):\n    @workload(target="cpu")\n    def nested(): pass\n',
    imports+'from hostile import *\n@workload(target="cpu")\ndef f(): pass\n',
    'if choose:\n    from memdev_hints import workload as task\n@task(target="cpu")\ndef f(): pass\n',
  ];
  for (const text of texts) {
    const result = await extract(text); assert.equal(result.declarations.length,0);
    assert.ok(result.diagnostics.some(d => d.code==='UNRESOLVED_ANNOTATION'), text);
  }
});

test('function-local import shadows apply only to nested annotations, not own parameters', async () => {
  const text=imports+'def outer(PreferMemory, x: Annotated[int, PreferMemory("mem")]):\n    def nested(y: Annotated[int, PreferMemory("fake")]): pass\n';
  const r=await extract(text);assert.deepEqual(r.declarations.map(d=>({...d.intent})),[{memory_role:'mem'}]);assert.equal(r.diagnostics.length,1);
});

test('class imports do not become a lexical closure for nested functions inside methods', async () => {
  const text='class C:\n    from memdev_hints import workload as task\n    @task(target="cpu")\n    def method(self):\n        @task(target="fake")\n        def nested(): pass\n';
  const r=await extract(text);assert.deepEqual(r.declarations.map(d=>({...d.intent})),[{target_role:'cpu'}]);
});

test('computed strings, unknown keywords, duplicate keywords and quoted annotations remain unsupported', async () => {
  for (const decorator of ['@workload(target=choose())','@workload(target=f"{role}")','@workload(target="c"+"pu")','@workload(target="cpu", target="gpu")','@workload(hard_requirement=True)','@workload']) {
    const r=await extract(imports+decorator+'\ndef f(): pass\n');assert.equal(r.declarations.length,0);assert.ok(r.diagnostics.length>0, decorator);
  }
  const r=await extract(imports+'def f(x: "Annotated[int, PreferMemory(\'mem\')]"): pass\n');assert.equal(r.declarations.length,0);assert.equal(r.diagnostics.length,1);
});

test('malformed edit clears scopes/declarations; recovery and same-text versions remain current', async () => {
  const good=imports+'@workload(target="cpu")\ndef f(): pass\n';
  const first=await extract(good,1), second=await extract(good,2);
  assert.equal(first.source.sha256,second.source.sha256);assert.equal(second.source.document_version,2);
  const bad=await extract(imports+'@workload(target="gpu")\ndef f(:\n',3);
  assert.equal(bad.extraction.state,'parse_error');assert.deepEqual(bad.scopes,[]);assert.deepEqual(bad.declarations,[]);assert.equal(bad.diagnostics[0].code,'SOURCE_PARSE_ERROR');
  assert.equal((await extract(good,4)).declarations.length,1);
});

test('hostile imports and top-level effects stay inert text', async () => {
  const text='import hostile_package_that_must_not_run\nraise RuntimeError("must not execute")\n'+imports+'@workload(target="cpu")\ndef f(): pass\n';
  const r=await extract(text);assert.equal(r.declarations.length,1);assert.equal(r.extraction.state,'supported');
});

test('multiple memory metadata declarations and escapes preserve every intent', async () => {
  const r=await extract(imports+'def f(x: Annotated[int, PreferMemory("mem\\u00e9"), PreferMemory(r"mem\\path")]): pass\n');
  assert.deepEqual(r.declarations.map(d=>({...d.intent})),[{memory_role:'memé'},{memory_role:'mem\\path'}]);
});

test('duplicate qualified symbols have distinct exact-source identities', async () => {
  const r=await extract('def f(x): pass\ndef f(y): pass\n');
  const scopes=r.scopes.filter(s=>s.kind==='symbol');assert.equal(scopes.length,2);assert.notEqual(scopes[0].symbol,scopes[1].symbol);
  for(const scope of scopes)assert.match(scope.symbol,/^f@\d+$/);
});


test('dynamic namespace writes and module member setters cannot resolve rebound aliases', async () => {
  for (const text of [
    imports+"globals()['workload'] = fake\n@workload(target=\"cpu\")\ndef f(): pass\n",
    'import memdev_hints as h\nsetattr(h, "workload", fake)\n@h.workload(target="cpu")\ndef f(): pass\n',
  ]) {
    const r=await extract(text);assert.equal(r.declarations.length,0);assert.ok(r.diagnostics.length>0);
  }
});
