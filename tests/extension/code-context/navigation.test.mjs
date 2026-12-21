import test from 'node:test';
import assert from 'node:assert/strict';
import { machineEntityKey } from '@memdev/contracts';
import { CodeNavigation } from '../../../packages/extension/build/codeNavigation/controller.js';
import { CodeReferences } from '../../../packages/extension/build/codeNavigation/references.js';
const entity={kind:'device',path:'host'};
const scope={kind:'symbol',symbol:'pipeline',span:{unit:'utf16_code_units',start:0,end:100}};
function context(role={state:'resolved',role:'worker',entity}) {
 const declaration={id:'hint',scope,intent:{target_role:'worker'},origin:{kind:'annotation',adapter:{name:'fixture',version:'1'},location:{uri:'file:///workspace/code.py',sha256:'sha256:'+'a'.repeat(64),span:{unit:'utf16_code_units',start:0,end:20}}}};
 const scoped={scope,declarations:[declaration],effective:{target_role:'worker'},field_sources:{target_role:['hint']},role_bindings:role?{target_role:role}:{},diagnostics:role?[]:[{code:'INTENT_CONFLICT',message:'Conflicting target hints'}]};
 return {workspace_uri:'file:///workspace',profile:'primary',snapshot:{fingerprint:'sha256:'+'b'.repeat(64)},source:{uri:'file:///workspace/code.py'},authority:{evidence_level:'diagnostic_only'},coverage:{runtime:'not_observed'},file_context:{...scoped,scope:{kind:'file'}},scopes:[scoped],diagnostics:[]};
}
function fixture(t,{role,beforeContext,beforeOpen}={}) {
 let invalidation;const calls=[],commands=new Map();let ctx=context(role);
 const uri={toString:()=> 'file:///workspace/code.py'},folderUri={toString:()=> 'file:///workspace'};
 const document={uri,languageId:'python',isClosed:false,version:1,getText:()=> 'x'.repeat(100),offsetAt:p=>p.character,positionAt:offset=>({line:0,character:offset})};
 class MarkdownString {value='';appendText(text){this.value+=text;return this;}appendMarkdown(text){this.value+=text;return this;}}
 class Hover{constructor(contents){this.contents=[contents];}}
 class Position{constructor(line,character){Object.assign(this,{line,character});}}
 class Range{constructor(start,end){Object.assign(this,{start,end});}}
 class Location{constructor(uri,range){Object.assign(this,{uri,range});}}
 const vscode={MarkdownString,Hover,Position,Range,Location,languages:{registerHoverProvider(){return{dispose(){}}}},workspace:{isTrusted:true,textDocuments:[document],getWorkspaceFolder:()=>({uri:folderUri})},window:{activeTextEditor:{document,selection:{active:new Position(0,10)}},showInformationMessage:async message=>calls.push({message})},commands:{registerCommand(name,fn){commands.set(name,fn);return{dispose(){commands.delete(name);}}},executeCommand:async(...args)=>calls.push({command:args})}};
 const lease={machine:{snapshot:ctx.snapshot},target:{selection:{workspace_uri:ctx.workspace_uri,profile:ctx.profile}}};
 const sources={onDidInvalidate(fn){invalidation=fn;return{dispose(){}}}};
 const contexts={async request(request,route,options){await beforeContext?.(document,options);if(options.signal.aborted)throw options.signal.reason;return{status:'ok',context:ctx,page:{next_cursor:null}};}};
 const tree={reference(selection){calls.push({selection});return selection;},selection(node){return node;}};
 const details={async open(node,signal){await beforeOpen?.(document,signal);if(signal.aborted)throw signal.reason;calls.push({open:node});return{toString:()=> 'memdev-machine:/entity'};},selection:()=>({folderUri:folderUri.toString(),lease,entity})};
 const machines={current:()=>lease};const navigation=new CodeNavigation(vscode,contexts,sources,machines,tree,details);t.after(()=>navigation.dispose());
 return{navigation,document,calls,commands,lease,setContext:c=>ctx=c,invalidate:(reason='source')=>invalidation({folderUri:folderUri.toString(),workspaceUri:ctx.workspace_uri,reason}),token:{isCancellationRequested:false,onCancellationRequested:()=>({dispose(){}})}};
}

test('hover reports declared evidence and offers only the registered hardware command',async t=>{
 const h=fixture(t);const hover=await h.navigation.hover(h.document,{character:10},h.token);const text=hover.contents[0];
 assert.match(text.value,/CompuTwin declared intent/);assert.match(text.value,/runtime: not_observed/);assert.match(text.value,/memdev.goToHardware/);assert.deepEqual(text.isTrusted,{enabledCommands:['memdev.goToHardware']});
});
test('navigation uses exact resolved identity without loading any tree page',async t=>{
 const h=fixture(t);await h.navigation.navigate({source_uri:h.document.uri.toString(),offset:10,document_version:1});
 assert.deepEqual(h.calls.find(c=>c.selection).selection.entity,entity);assert.equal(h.calls.find(c=>c.selection).selection.lease,h.lease);
});
test('missing role and conflicting declarations cannot navigate to invented hardware',async t=>{
 for(const role of [{state:'unresolved',role:'absent',reason:'missing_role'},null]){
  const h=fixture(t,{role});await h.navigation.navigate({source_uri:h.document.uri.toString(),offset:10,document_version:1});assert.equal(h.calls.some(c=>c.open),false);assert.ok(h.calls.some(c=>c.message));
 }
});
test('changed version before or during context cannot navigate stale annotations',async t=>{
 const h=fixture(t,{beforeContext:document=>document.version++});
 await assert.rejects(h.navigation.navigate({source_uri:h.document.uri.toString(),offset:10,document_version:0}),/source changed/);
 await assert.rejects(h.navigation.navigate({source_uri:h.document.uri.toString(),offset:10,document_version:1}),/source changed/);assert.equal(h.calls.some(c=>c.open),false);
});
test('invalidation during detail opening cancels the owned navigation operation',async t=>{
 let h;h=fixture(t,{beforeOpen:()=>h.invalidate()});
 await assert.rejects(h.navigation.navigate({source_uri:h.document.uri.toString(),offset:10,document_version:1}),/inputs changed/);assert.equal(h.calls.some(c=>c.open),false);
});
test('reverse references point to exact annotation spans and clear on invalidation',async t=>{
 const h=fixture(t);const refs=await h.navigation.reverse();assert.equal(refs.length,1);assert.equal(refs[0].range.start.character,0);assert.equal(refs[0].range.end.character,20);
 h.invalidate();assert.deepEqual(h.navigation.references.forEntity('file:///workspace','primary',machineEntityKey(entity)),[]);
});
test('reference model keeps duplicate qualified symbols distinct by source spans and isolates profiles',()=>{
 const index=new CodeReferences(),one=context();const two=structuredClone(one.scopes[0]);two.scope={...two.scope,symbol:'pipeline@200'};two.declarations[0].id='second';two.field_sources.target_role=['second'];two.declarations[0].origin.location.span={unit:'utf16_code_units',start:200,end:220};one.scopes.push(two);index.update(one);
 const key=machineEntityKey(entity);
 assert.equal(index.forEntity('file:///workspace','primary',key).length,2);
 // Use the contract's actual key through a populated entry rather than label lookup.
 assert.equal(index.forEntity('file:///workspace','other',key).length,0);
 index.invalidate('file:///workspace');assert.equal(index.forEntity('file:///workspace','primary',key).length,0);
});
test('closed source before or during navigation cannot open hardware',async t=>{
 const closed=fixture(t);closed.document.isClosed=true;
 await assert.rejects(closed.navigation.navigate({source_uri:closed.document.uri.toString(),offset:10,document_version:1}),/Open the current source/);
 const closing=fixture(t,{beforeContext:document=>document.isClosed=true});
 await assert.rejects(closing.navigation.navigate({source_uri:closing.document.uri.toString(),offset:10,document_version:1}),/source changed/);
 assert.equal(closing.calls.some(c=>c.open),false);
});
test('workspace removal revokes both pending navigation and indexed references',async t=>{
 let h;h=fixture(t,{beforeContext:()=>h.invalidate('workspace')});
 h.navigation.references.update(context());
 await assert.rejects(h.navigation.navigate({source_uri:h.document.uri.toString(),offset:10,document_version:1}),/inputs changed/);
 assert.deepEqual(h.navigation.references.forEntity('file:///workspace','primary',machineEntityKey(entity)),[]);
 assert.equal(h.calls.some(c=>c.open),false);
});
