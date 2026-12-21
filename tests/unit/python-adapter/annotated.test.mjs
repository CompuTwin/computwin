import test from 'node:test';
import assert from 'node:assert/strict';
import { extractPython } from '../../../packages/python-adapter/build/index.js';
const extract=text=>extractPython({uri:'file:///annotated.py',text,buffer_origin:'disk',document_version:null});
const imports='from typing import Annotated as A\nfrom memdev_hints import PreferMemory as M\n';
test('memory intent is attached to its exact parameter, preserving unrelated inert metadata',async()=>{
 const source=imports+'def f(x: A[int, other_call(), M("ram")], y: A[int, M(role="remote")]): pass\n';
 const r=await extract(source);assert.deepEqual(r.declarations.map(d=>[d.scope.parameter,{...d.intent}]),[['x',{memory_role:'ram'}],['y',{memory_role:'remote'}]]);
 for(const d of r.declarations){assert.equal(source.slice(d.scope.span.start,d.scope.span.start+1),d.scope.parameter);assert.match(source.slice(d.origin.location.span.start,d.origin.location.span.end),/^M\(/);}
});
test('multiple preferences preserve conflicts without choosing a memory role',async()=>{
 const r=await extract(imports+'def f(x: A[int, M("local"), M("remote")]): pass\n');
 assert.deepEqual(r.declarations.map(d=>({...d.intent})),[{memory_role:'local'},{memory_role:'remote'}]);
});
test('computed, quoted and shadowed memory metadata never execute or fabricate preferences',async()=>{
 for(const source of [imports+'def f(x: A[int, M(choose())]): pass\n',imports+'def f(x: "A[int, M(\'ram\')]"): pass\n',imports+'M = fake\ndef f(x: A[int, M("ram")]): pass\n']){
  const r=await extract(source);assert.deepEqual(r.declarations,[]);assert.ok(r.diagnostics.some(d=>d.code==='UNRESOLVED_ANNOTATION'));
 }
});
