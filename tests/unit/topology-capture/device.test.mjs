import test from 'node:test';
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import {TargetSessionClient,machineTools} from '@memdev/core/target-client';
import {validateContract} from '@memdev/contracts';
import {captureDefinition} from '@memdev/core/capture';

const cases=(await Promise.all(['cases','machine-tools'].map(async name=>JSON.parse(await readFile(new URL(`../../../contracts/development/v1/fixtures/${name}.json`,import.meta.url)))))).flat();
const value=id=>structuredClone(cases.find(row=>row.id===id).value);
const owner='opaque/[host].7';
const options={executable:'/server',worker:'/worker',root:'/fixture',stdlib:'/stdlib',scratch:'/scratch',machine:'/fixture/model.sqlite',owner,strategy:'device',includeComponents:true,connections:true};
function fixture(t, fault) {
  const resolved=value('resolve-success'), requests=[];
  let closed=false;
  const component={kind:'internal_component',owner_path:owner,component_id:'socket[0]/gpu'};
  t.mock.method(TargetSessionClient,'connect',async()=>({
    capabilities:{limits:{default_page_size:100}},
    async call(tool,request) {
      requests.push({tool,request});
      if(tool==='computwin_inspect_component' && fault==='missing') throw new Error('ENTITY_NOT_FOUND exact device');
      const response=value(tool==='computwin_resolve_machine'?'resolve-success':`${machineTools[tool]}-response-valid`);
      if(response.snapshot) response.snapshot=resolved.snapshot;
      if(response.source) response.source=resolved.source;
      if(tool==='computwin_list_components') {
        // A real standalone device has no facility/rack scope to enumerate.
        if(request.hierarchy_scope) throw new Error('ENTITY_NOT_FOUND hierarchy scope');
        assert.deepEqual(request.kinds,['internal_component']);
        assert.equal(request.owner_path,owner);
        response.items=[{...response.items[0],entity:component}];
        response.total_count=1;response.returned_count=1;response.next_cursor=null;
      }
      if(tool==='computwin_inspect_component') {
        response.detail.entity=request.entity;
        const evidence_index=response.detail.properties.component_kind.evidence_index;
        const known=value=>({state:'known',value,evidence_index});
        response.detail.properties=request.entity.kind==='device'?
          {node_kind:known('compute'),configured_gpu_count:known(1),rack_id:{state:'unknown',reason:'not_modeled'},configured_hostname:{state:'unknown',reason:'not_modeled'}}:
          {component_kind:known('gpu_package'),capacity_bytes:{...known('85899345920'),unit:'bytes'}};
        if(request.entity.kind==='device' && fault==='path') response.detail.entity={kind:'device',path:owner+'/child'};
        if(request.entity.kind==='device' && fault==='kind') response.detail.entity=component;
      }
      if(tool==='computwin_query_connections') {
        response.entity=request.entity;
        response.items=[];response.total_count=0;response.returned_count=0;response.next_cursor=null;
      }
      // Corruption controls bypass the client validator deliberately to also
      // exercise the capture boundary's exact selection check.
      return fault==='path'||fault==='kind'?response:validateContract(`https://computwin.invalid/contracts/development/v1/${machineTools[tool]}.response.schema.json`,response,{request});
    },
    async close(){closed=true;},
  }));
  return {requests,closed:()=>closed};
}

test('explicit device captures unknown rack facts and exact internal owner without hierarchy inference',async t=>{
  const {requests,closed}=fixture(t);
  const capture=await captureDefinition(options);
  assert.equal(capture.strategy,'device');assert.deepEqual(capture.scope,{owner});
  assert.deepEqual(capture.details.map(d=>({...d.entity})),[{kind:'device',path:owner}]);
  assert.equal(capture.details[0].properties.rack_id.state,'unknown');
  assert.equal(capture.details[0].properties.configured_hostname.state,'unknown');
  assert.equal(capture.components[0].entity.owner_path,owner);
  assert.deepEqual(capture.connections,[]);
  assert.equal(requests[1].tool,'computwin_inspect_component');
  assert.equal(requests.some(r=>r.request.hierarchy_scope!==undefined),false);
  assert.equal(requests.at(-1).tool,'computwin_release_machine');assert.equal(closed(),true);
});
for(const fault of ['path','kind','missing']) test(`device ${fault} failure releases and closes without a capture`,async t=>{
  const {requests,closed}=fixture(t,fault);
  await assert.rejects(captureDefinition(options),fault==='missing'?/ENTITY_NOT_FOUND exact device/:/exact.*device|device.*identity/i);
  assert.equal(requests.at(-1).tool,'computwin_release_machine');assert.equal(closed(),true);
  assert.equal(requests.some(r=>r.tool==='computwin_list_components'),false);
});
test('device capture omits internal components only when explicitly unrequested',async t=>{
  const {requests}=fixture(t);
  const capture=await captureDefinition({...options,includeComponents:false});
  assert.equal(capture.components,undefined);
  assert.equal(requests.some(r=>r.tool==='computwin_list_components'),false);
});
