import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { extractPython } from '@memdev/python-adapter';
import { mergeIntent } from '@memdev/core';
const fixture = JSON.parse(readFileSync(new URL('./fixtures/metadata.json', import.meta.url),'utf8'));
// Only the established controlled runtime helper harness runs Python. User modules remain inert.
const runtime = JSON.parse(execFileSync(process.env.MEMDEV_HINTS_PYTHON ?? 'python3', ['-B',fileURLToPath(new URL('./emit_metadata.py',import.meta.url))], {
  encoding:'utf8',env:{...process.env,PYTHONDONTWRITEBYTECODE:'1',PYTHONPATH:fileURLToPath(new URL('../src',import.meta.url))},
}));
const py = value => value === null ? 'None' : value === true ? 'True' : value === false ? 'False' : JSON.stringify(value);
const keywords = args => Object.entries(args).map(([key,value])=>`${key}=${py(value)}`).join(',');
const imports = 'from memdev_hints import workload, PreferMemory\nfrom typing import Annotated\n';
const plain=value=>JSON.parse(JSON.stringify(value));
const extract=text=>extractPython({uri:'file:///static-parity.py',text,buffer_origin:'disk',document_version:null});

test('actual static extraction, runtime helper and all 26 independent literal cases agree',async()=>{
  assert.equal(fixture.cases.length,26);
  for(const [index,item] of fixture.cases.entries()){
    const text=imports+(item.form==='workload'
      ? `@workload(${keywords(item.arguments)})\ndef f(): pass\n`
      : `def f(x: Annotated[int, PreferMemory(${keywords(item.arguments)})]): pass\n`);
    const result=await extract(text); assert.equal(result.extraction.state,'supported',item.id);
    if(item.valid){
      assert.equal(result.diagnostics.length,0,item.id);assert.equal(result.declarations.length,1,item.id);
      assert.deepEqual(plain(result.declarations[0].intent),item.intent,item.id);
      assert.deepEqual(plain(result.declarations[0].intent),runtime.cases[index].intent,item.id);
    }else{
      assert.equal(result.declarations.length,0,item.id);assert.ok(result.diagnostics.some(d=>d.code==='UNRESOLVED_ANNOTATION'),item.id);
      assert.equal(runtime.cases[index].error,item.error,item.id);
    }
  }
});

test('all five static duplicate/conflict cases preserve runtime intent and core outcomes',async()=>{
  for(const [index,item] of fixture.duplicates.entries()){
    const result=await extract(imports+item.declarations.map(args=>`@workload(${keywords(args)})\n`).join('')+'def f(): pass\n');
    assert.equal(result.declarations.length,item.declarations.length,item.id);assert.equal(result.diagnostics.length,0,item.id);
    assert.deepEqual(plain(result.declarations.map(d=>d.intent)),runtime.duplicates[index].intents,item.id);
    const merged=mergeIntent({source:result.source,manifest:{uri:'file:///memdev.json',sha256:'sha256:'+'a'.repeat(64)},scope:result.scopes.find(s=>s.kind==='symbol'),declarations:result.declarations});
    assert.deepEqual(plain(merged.effective),item.effective,item.id);
    assert.deepEqual(merged.diagnostics.map(d=>d.field),item.conflicts,item.id);
  }
});
