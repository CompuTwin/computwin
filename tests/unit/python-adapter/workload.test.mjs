import test from 'node:test';
import assert from 'node:assert/strict';
import { extractPython } from '../../../packages/python-adapter/build/index.js';
const extract=text=>extractPython({uri:'file:///workload.py',text,buffer_origin:'disk',document_version:null});
const imports='from memdev_hints import workload as task\n';
test('literal strings preserve exact role whitespace, escapes and omitted values',async()=>{
 const r=await extract(imports+'@task(target=" mémoire \\U0001f600 ")\ndef f(): pass\n');
 assert.deepEqual(r.declarations.map(d=>({...d.intent})),[{target_role:' mémoire 😀 '}]);
});
test('stacked duplicates and conflicts remain independent source-backed declarations',async()=>{
 const source=imports+'@task(target="cpu")\n@task(target="cpu")\n@task(target="gpu")\ndef f(): pass\n';
 const r=await extract(source);assert.deepEqual(r.declarations.map(d=>d.intent.target_role),['cpu','cpu','gpu']);
 assert.equal(new Set(r.declarations.map(d=>d.id)).size,3);
 for(const d of r.declarations)assert.match(source.slice(d.origin.location.span.start,d.origin.location.span.end),/^@task/);
});
test('invalid literal vocabulary, dynamic expressions and unknown keywords stay unresolved',async()=>{
 for(const expression of ['target=None','target=True','target=" "','access="streaming"','objective="speed"','target=choose()','target="a" "b"','target="cpu", extra="x"']){
  const r=await extract(imports+`@task(${expression})\ndef f(): pass\n`);assert.deepEqual(r.declarations,[],expression);assert.ok(r.diagnostics.some(d=>d.code==='UNRESOLVED_ANNOTATION'),expression);
 }
});
