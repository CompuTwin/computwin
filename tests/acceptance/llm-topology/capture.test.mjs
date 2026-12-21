import test from 'node:test';
import assert from 'node:assert/strict';
import { TargetSessionClient } from '@memdev/core/target-client';
import { captureDefinition } from '@memdev/core/capture';
const options={executable:'/server',worker:'/worker',root:'/root',stdlib:'/stdlib',scratch:'/scratch',machine:'/root/machine.yaml',owner:'Rack',strategy:'rack'};
function mock(t,call){
 const connect=TargetSessionClient.connect;let closed=false;
 TargetSessionClient.connect=async()=>({capabilities:{limits:{default_page_size:100}},call,close:async()=>{closed=true;}});
 t.after(()=>TargetSessionClient.connect=connect);return()=>closed;
}
const item={entity:{kind:'device',path:'Rack.tray'}};
function base(tool){
 if(tool==='computwin_resolve_machine')return{status:'ok',snapshot:{fingerprint:'fixture'},source:{uri:'fixture'}};
 if(tool==='computwin_list_components')return{status:'ok',items:[item],next_cursor:null};
 if(tool==='computwin_inspect_component')return{status:'ok',detail:{...item,properties:{rack_id:{state:'known',value:'Rack'}}}};
 return{status:'ok'};
}
test('query failure remains the original outcome when release also fails; transport always closes',async t=>{
 const query=new Error('original query failure'),release=new Error('release failure');
 const closed=mock(t,async tool=>{if(tool==='computwin_query_connections')throw query;if(tool==='computwin_release_machine')throw release;return base(tool);});
 await assert.rejects(captureDefinition({...options,connections:true}),error=>error===query);
 assert.equal(closed(),true);assert.equal(query.capture.calls.at(-1).error.message,'release failure');
});
test('connection batching traverses every cursor rather than clipping results',async t=>{
 const closed=mock(t,async(tool,request)=>{
  if(tool==='computwin_query_connections'){assert.equal(request.page_size,100);return{status:'ok',items:(request.cursor?[3,4]:[1,2]).map(id=>({kind:'physical_cable',id:String(id)})),next_cursor:request.cursor?null:'next'};}
  return base(tool);
 });
 const result=await captureDefinition({...options,connections:true});assert.deepEqual(result.connections.map(r=>r.id),['1','2','3','4']);assert.equal(result.calls.at(-1).tool,'computwin_release_machine');assert.equal(closed(),true);
});
test('the existing M3 capture stays independent of connection retrieval',async t=>{
 mock(t,async tool=>{assert.notEqual(tool,'computwin_query_connections');return base(tool);});
 const result=await captureDefinition(options);assert.equal(result.connections,undefined);assert.equal(result.details.length,1);
});
