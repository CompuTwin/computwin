import test from 'node:test';
import assert from 'node:assert/strict';
import { mkdtemp,writeFile,rm } from 'node:fs/promises';
import { join } from 'node:path';
import { tmpdir } from 'node:os';
import { pathToFileURL } from 'node:url';
import { capturePythonSource } from '@memdev/python-adapter';
import { loadManifest,normalizeBindings,mergeIntent } from '@memdev/core';
import { extractSourceAnnotations } from '../../../packages/extension/build/codeContext/python.js';
const controller=()=>new AbortController();
const text='from memdev_hints import workload, PreferMemory\nfrom typing import Annotated\n@workload(target="cpu",access="random")\ndef pipeline(x: Annotated[int, PreferMemory("mem")]):\n    return x\n';
const captured=(text,uri='file:///pipeline.py',version=1)=>({text,source:capturePythonSource({uri,text,buffer_origin:'editor',document_version:version}).source});
const plain=value=>JSON.parse(JSON.stringify(value));

test('production editor adapter returns exact buffer revision and schema-valid normalized intent',async t=>{
 const dir=await mkdtemp(join(tmpdir(),'memdev-python-context-'));t.after(()=>rm(dir,{recursive:true}));
 const uri=pathToFileURL(join(dir,'pipeline.py')).href;
 await writeFile(join(dir,'pipeline.py'),text);
 await writeFile(join(dir,'memdev.json'),JSON.stringify({version:1,default_profile:'primary',profiles:{primary:{machine:'machine.yaml',roles:{}}},bindings:[{id:'file',source:{file:'pipeline.py'},intent:{target_role:'generic',access:'sequential'}}]}));
 const configuration=await loadManifest({workspaceRoot:dir});
 const capture=captured(text,uri,4),extraction=await extractSourceAnnotations(capture,controller().signal);
 const bindings=await normalizeBindings({configuration,source:capture.source,extraction});
 const parameter=bindings.scopes.find(s=>s.kind==='parameter');
 const merged=mergeIntent({source:capture.source,manifest:configuration.manifest.revision,scope:parameter,declarations:bindings.declarations});
 assert.deepEqual(plain(merged.effective),{target_role:'cpu',access:'random',memory_role:'mem'});
 assert.equal(extraction.source.document_version,4);
 const edited=captured(text.replace('"cpu"','"gpu"'),uri,5);
 const next=await extractSourceAnnotations(edited,controller().signal);
 assert.notEqual(next.source.sha256,extraction.source.sha256);assert.equal(next.source.document_version,5);
 assert.equal(next.declarations[0].intent.target_role,'gpu');
 // The disk source remains untouched while the current buffer changes.
 assert.equal(capture.source.buffer_origin,'editor');
});

test('production Python adapter clears failed syntax and recovers with current text',async()=>{
 const good=await extractSourceAnnotations(captured(text),controller().signal);
 assert.equal(good.declarations.length,2);
 const bad=await extractSourceAnnotations(captured('def broken(:\n','file:///pipeline.py',2),controller().signal);
 assert.equal(bad.extraction.state,'parse_error');assert.equal(bad.declarations.length,0);assert.equal(bad.scopes.length,0);
 assert.equal(bad.diagnostics[0].code,'SOURCE_PARSE_ERROR');
 const recovered=await extractSourceAnnotations(captured(text,'file:///pipeline.py',3),controller().signal);
 assert.equal(recovered.extraction.state,'supported');assert.equal(recovered.source.document_version,3);
});

test('plain-language file context remains independent of the Python parser',async()=>{
 const source={...captured('int x;').source,language:'c'};
 const result=await extractSourceAnnotations({source,text:'int x;'},controller().signal);
 assert.equal(result.source,source);assert.equal(result.extraction.state,'unavailable');assert.deepEqual(result.declarations,[]);
});

test('production Python adapter propagates cancellation without stale annotations',async()=>{
 const c=controller();c.abort(new Error('cancelled'));
 await assert.rejects(extractSourceAnnotations(captured(text),c.signal),/cancelled/);
});

test('alternative-suite annotations and exact manifest bindings reach coding context together',async t=>{
 const dir=await mkdtemp(join(tmpdir(),'memdev-python-branch-context-'));t.after(()=>rm(dir,{recursive:true}));
 const source='from memdev_hints import workload, PreferMemory\nfrom typing import Annotated\n'
  +'if cpu_available:\n    def cpu(values): pass\nelse:\n'
  +'    @workload(target="gpu")\n    def fallback(values: Annotated[int, PreferMemory("hbm")]): pass\n';
 const uri=pathToFileURL(join(dir,'pipeline.py')).href;
 await writeFile(join(dir,'pipeline.py'),source);
 await writeFile(join(dir,'memdev.json'),JSON.stringify({version:1,default_profile:'primary',profiles:{primary:{machine:'machine.yaml',roles:{}}},bindings:[
  {id:'file',source:{file:'pipeline.py'},intent:{access:'sequential'}},
  {id:'fallback',source:{file:'pipeline.py',language:'python',symbol:'fallback'},intent:{objective:'throughput'}},
 ]}));
 const configuration=await loadManifest({workspaceRoot:dir}),capture=captured(source,uri,4);
 const extraction=await extractSourceAnnotations(capture,controller().signal);
 const bindings=await normalizeBindings({configuration,source:capture.source,extraction});
 const parameter=bindings.scopes.find(s=>s.kind==='parameter'&&s.symbol==='fallback');
 assert.ok(parameter,'the alternative implementation must be included in current source context');
 assert.deepEqual(bindings.diagnostics,[]);
 const merged=mergeIntent({source:capture.source,manifest:configuration.manifest.revision,scope:parameter,declarations:bindings.declarations});
 assert.deepEqual(plain(merged.effective),{target_role:'gpu',memory_role:'hbm',access:'sequential',objective:'throughput'});
 assert.deepEqual(plain(merged.field_sources.objective),['manifest:fallback']);
});
