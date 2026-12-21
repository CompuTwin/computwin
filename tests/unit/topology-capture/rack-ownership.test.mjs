import test from 'node:test';
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import {TargetSessionClient,machineTools} from '@memdev/core/target-client';
import {validateContract} from '@memdev/contracts';
import {captureDefinition} from '@memdev/core/capture';
const cases=(await Promise.all(['cases','machine-tools'].map(async name=>JSON.parse(await readFile(new URL(`../../../contracts/development/v1/fixtures/${name}.json`,import.meta.url)))))).flat();
const value=id=>structuredClone(cases.find(row=>row.id===id).value);
test('rack capture follows typed membership and exact internal owner despite misleading paths',async t=>{
  const resolved=value('resolve-success'), requests=[];
  const devices=['opaque/host','rack.looks-owned','rack.unknown'];
  const component={kind:'internal_component',owner_path:'opaque/host',component_id:'socket[7]/gpu.dot'};
  const client={capabilities:{limits:{default_page_size:100}},async call(tool,request){
    requests.push({tool,request});
    const response=value(tool==='computwin_resolve_machine'?'resolve-success':`${machineTools[tool]}-response-valid`);
    if(response.snapshot)response.snapshot=resolved.snapshot;
    if(response.source)response.source=resolved.source;
    if(tool==='computwin_list_components'){
      const summary=response.items[0];
      if(request.kinds[0]==='device') response.items=devices.filter(path=>path==='opaque/host').map(path=>({...structuredClone(summary),entity:{kind:'device',path}}));
      else {
        assert.equal(request.owner_path,'opaque/host');
        response.items=[{...summary,entity:component}];
      }
      response.total_count=response.items.length;response.returned_count=response.items.length;response.next_cursor=null;
    }
    if(tool==='computwin_inspect_component'){
      response.detail.entity=request.entity;
      const evidence_index=response.detail.properties.component_kind.evidence_index;
      const known=value=>({state:'known',value,evidence_index});
      response.detail.properties=request.entity.kind==='device'?{node_kind:known('compute'),
        rack_id:request.entity.path==='rack.unknown'?{state:'unknown',reason:'not_modeled'}:known(request.entity.path==='opaque/host'?'rack':'other-rack')}:
        {component_kind:known('gpu_package'),capacity_bytes:{state:'unknown',reason:'not_modeled'}};
    }
    return validateContract(`https://computwin.invalid/contracts/development/v1/${machineTools[tool]}.response.schema.json`,response,{request});
  },async close(){}};
  t.mock.method(TargetSessionClient,'connect',async()=>client);
  const capture=await captureDefinition({executable:'/server',worker:'/worker',root:'/fixture',stdlib:'/stdlib',scratch:'/scratch',machine:'/fixture/model.sqlite',owner:'rack',strategy:'rack',includeComponents:true});
  assert.deepEqual(capture.details.map(detail=>({...detail.entity})),[{kind:'device',path:'opaque/host'}]);
  assert.deepEqual(capture.components.map(detail=>({...detail.entity})),[component]);
  assert.equal(capture.components[0].properties.capacity_bytes.state,'unknown');
  assert.equal(requests.find(row=>row.tool==='computwin_list_components').request.hierarchy_scope, capture.scope.owner);
  assert.equal(requests.at(-1).tool,'computwin_release_machine');
});

test('row capture derives exact rack members from captured ancestry without parsing paths',async t=>{
  const resolved=value('resolve-success'), requests=[];
  const devices=['opaque/host','rack.looks-owned','rack.unknown'];
  const component={kind:'internal_component',owner_path:'opaque/host',component_id:'socket[7]/gpu.dot'};
  const client={capabilities:{limits:{default_page_size:100}},async call(tool,request){
    requests.push({tool,request});
    const response=value(tool==='computwin_resolve_machine'?'resolve-success':`${machineTools[tool]}-response-valid`);
    if(response.snapshot)response.snapshot=resolved.snapshot;
    if(response.source)response.source=resolved.source;
    if(tool==='computwin_list_components'){
      const summary=response.items[0];
      if(request.kinds[0]==='device') response.items=devices.filter(path=>path==='opaque/host').map(path=>({...structuredClone(summary),entity:{kind:'device',path}}));
      else {
        assert.equal(request.owner_path,'opaque/host');
        response.items=[{...summary,entity:component}];
      }
      response.total_count=response.items.length;response.returned_count=response.items.length;response.next_cursor=null;
    }
    if(tool==='computwin_inspect_component'){
      response.detail.entity=request.entity;
      const evidence_index=response.detail.properties.component_kind.evidence_index;
      const known=value=>({state:'known',value,evidence_index});
      response.detail.properties=request.entity.kind==='device'?{node_kind:known('compute'), hierarchy_ancestry:known([{path:request.entity.path,parent_path:request.entity.path==='opaque/host'?'rack':'other-rack',kind:'compute'},{path:request.entity.path==='opaque/host'?'rack':'other-rack',parent_path:request.entity.path==='opaque/host'?'renamed/[row].scope':'foreign-row',kind:'rack'},{path:request.entity.path==='opaque/host'?'renamed/[row].scope':'foreign-row',parent_path:null,kind:'row'}]),
        rack_id:request.entity.path==='rack.unknown'?{state:'unknown',reason:'not_modeled'}:known(request.entity.path==='opaque/host'?'rack':'other-rack')}:
        {component_kind:known('gpu_package'),capacity_bytes:{state:'unknown',reason:'not_modeled'}};
    }
    return validateContract(`https://computwin.invalid/contracts/development/v1/${machineTools[tool]}.response.schema.json`,response,{request});
  },async close(){}};
  t.mock.method(TargetSessionClient,'connect',async()=>client);
  const capture=await captureDefinition({executable:'/server',worker:'/worker',root:'/fixture',stdlib:'/stdlib',scratch:'/scratch',machine:'/fixture/model.sqlite',owner:'renamed/[row].scope',strategy:'rack',includeComponents:true});
  assert.deepEqual(capture.details.map(detail=>({...detail.entity})),[{kind:'device',path:'opaque/host'}]);
  assert.deepEqual(capture.components.map(detail=>({...detail.entity})),[component]);
  assert.deepEqual(capture.scope.members,['rack']);
  assert.equal(capture.components[0].properties.capacity_bytes.state,'unknown');
  assert.equal(requests.find(row=>row.tool==='computwin_list_components').request.hierarchy_scope, capture.scope.owner);
  assert.equal(requests.at(-1).tool,'computwin_release_machine');
});

test('row capture rejects conflicting parent facts instead of using display ancestry',async t=>{
  const resolved=value('resolve-success'), requests=[];
  const devices=['opaque/host','rack.looks-owned','rack.unknown'];
  const component={kind:'internal_component',owner_path:'opaque/host',component_id:'socket[7]/gpu.dot'};
  const client={capabilities:{limits:{default_page_size:100}},async call(tool,request){
    requests.push({tool,request});
    const response=value(tool==='computwin_resolve_machine'?'resolve-success':`${machineTools[tool]}-response-valid`);
    if(response.snapshot)response.snapshot=resolved.snapshot;
    if(response.source)response.source=resolved.source;
    if(tool==='computwin_list_components'){
      const summary=response.items[0];
      if(request.kinds[0]==='device') response.items=devices.map(path=>({...structuredClone(summary),entity:{kind:'device',path}}));
      else {
        assert.equal(request.owner_path,'opaque/host');
        response.items=[{...summary,entity:component}];
      }
      response.total_count=response.items.length;response.returned_count=response.items.length;response.next_cursor=null;
    }
    if(tool==='computwin_inspect_component'){
      response.detail.entity=request.entity;
      const evidence_index=response.detail.properties.component_kind.evidence_index;
      const known=value=>({state:'known',value,evidence_index});
      response.detail.properties=request.entity.kind==='device'?{node_kind:known('compute'), hierarchy_ancestry:known([{path:request.entity.path,parent_path:request.entity.path==='opaque/host'?'rack':'other-rack',kind:'compute'},{path:request.entity.path==='opaque/host'?'rack':'other-rack',parent_path:request.entity.path==='opaque/host'?'forged-parent':'foreign-row',kind:'rack'},{path:request.entity.path==='opaque/host'?'renamed/[row].scope':'foreign-row',parent_path:null,kind:'row'}]),
        rack_id:request.entity.path==='rack.unknown'?{state:'unknown',reason:'not_modeled'}:known(request.entity.path==='opaque/host'?'rack':'other-rack')}:
        {component_kind:known('gpu_package'),capacity_bytes:{state:'unknown',reason:'not_modeled'}};
    }
    return validateContract(`https://computwin.invalid/contracts/development/v1/${machineTools[tool]}.response.schema.json`,response,{request});
  },async close(){}};
  t.mock.method(TargetSessionClient,'connect',async()=>client);
  await assert.rejects(captureDefinition({executable:'/server',worker:'/worker',root:'/fixture',stdlib:'/stdlib',scratch:'/scratch',machine:'/fixture/model.sqlite',owner:'renamed/[row].scope',strategy:'rack',includeComponents:true}), /hierarchy/);
});

for (const fault of ['foreign_scope','wrong_rack','missing_rack']) {
  test(`scoped inventory rejects ${fault} despite unchanged device count`,async t=>{
    const resolved=value('resolve-success');
    const client={capabilities:{limits:{default_page_size:100,max_page_size:500}},async call(tool,request){
      const response=value(tool==='computwin_resolve_machine'?'resolve-success':`${machineTools[tool]}-response-valid`);
      if(response.snapshot)response.snapshot=resolved.snapshot;
      if(response.source)response.source=resolved.source;
      if(tool==='computwin_list_components'){
        assert.equal(request.hierarchy_scope,'selected-row');
        response.items=[{...response.items[0],entity:{kind:'device',path:'opaque-host'}}];
        response.total_count=1;response.returned_count=1;response.next_cursor=null;
      }
      if(tool==='computwin_inspect_component'){
        response.detail.entity=request.entity;
        const evidence_index=response.detail.properties.component_kind.evidence_index;
        const known=value=>({state:'known',value,evidence_index});
        const parent=fault==='foreign_scope'?'foreign-row':'selected-row';
        response.detail.properties={node_kind:known('compute'),rack_id:fault==='missing_rack'?{state:'unknown',reason:'not_modeled'}:known(fault==='wrong_rack'?'foreign-rack':'real-rack'),hierarchy_ancestry:known([
          {path:'opaque-host',parent_path:'real-rack',kind:'compute'},
          {path:'real-rack',parent_path:parent,kind:'rack'},
          {path:parent,parent_path:null,kind:'row'}])};
      }
      return validateContract(`https://computwin.invalid/contracts/development/v1/${machineTools[tool]}.response.schema.json`,response,{request});
    },async close(){}};
    t.mock.method(TargetSessionClient,'connect',async()=>client);
    await assert.rejects(captureDefinition({executable:'/server',worker:'/worker',root:'/fixture',stdlib:'/stdlib',scratch:'/scratch',machine:'/fixture/model.sqlite',owner:'selected-row',strategy:'rack'}),error=>{
      assert.match(error.message,/hierarchy|rack/);
      assert.equal(error.capture.calls.at(-1).tool,'computwin_release_machine');return true;
    });
  });
}
