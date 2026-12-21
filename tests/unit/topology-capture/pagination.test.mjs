import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { TargetSessionClient, machineTools } from '@memdev/core/target-client';
import { validateContract } from '@memdev/contracts';
import { captureDefinition } from '@memdev/core/capture';

const cases = (await Promise.all(['cases','machine-tools'].map(async name =>
  JSON.parse(await readFile(new URL(`../../../contracts/development/v1/fixtures/${name}.json`,import.meta.url),'utf8'))))).flat();
const value = id => structuredClone(cases.find(row => row.id === id).value);
const owner = 'Lab.A.machine.host';
const options = { executable:'/fixture/server',root:'/fixture',stdlib:'/fixture/stdlib',worker:'/fixture/worker',
  scratch:'/fixture/scratch',machine:'/fixture/machine.yaml',strategy:'numa',owner };

function fixture(t, target, fault) {
  const events=[], requests=[], resolved=value('resolve-success');
  const source=resolved.source, snapshot=resolved.snapshot;
  const client={capabilities:{limits:{default_page_size:100,max_page_size:500}},async call(tool,request) {
    events.push(tool); requests.push(request);
    let response=value(tool==='computwin_resolve_machine'?'resolve-success':`${machineTools[tool]}-response-valid`);
    if(response.snapshot) response.snapshot=snapshot;
    if(response.source) response.source=source;
    if(tool==='computwin_list_components' || tool==='computwin_query_connections') {
      const page=request.cursor===undefined?0:Number(request.cursor.slice('page-'.length));
      assert.ok(page>=0&&page<3,'fixture receives only its three enumerated pages');
      const affected=tool===target;
      const index=affected&&fault==='overlap'&&page===1?0:page;
      if(tool==='computwin_list_components') {
        const item=response.items[0];
        item.entity={kind:'internal_component',owner_path:owner,component_id:`memory_${index}`};
      } else {
        response.entity=request.entity;
        response.items[0].id=`link_${index}`;
        response.items[0].to.component_id=request.entity.component_id;
      }
      response.total_count=3;response.returned_count=1;response.next_cursor=page<2?`page-${page+1}`:null;
      if(affected&&fault==='missing'&&page===1) response.next_cursor=null;
      if(affected&&fault==='total'&&page===1) response.total_count=4;
      if(affected&&fault==='source'&&page===1) response.source={...source,sha256:`sha256:${'f'.repeat(64)}`};
      if(fault==='unknown') delete response.total_count;
      if(fault==='late'&&page!==1) delete response.total_count;
      // Additive output fields may vary without changing frozen v1 identity.
      response.source={...response.source,future_page:page};
    }
    if(tool==='computwin_inspect_component') response.detail.entity=request.entity;
    // Every mocked reply is independently valid under the actual request-bound
    // decoder; the missing validation is between replies, not within one page.
    return validateContract(`https://computwin.invalid/contracts/development/v1/${machineTools[tool]}.response.schema.json`,response,{request});
  },async close(){events.push('close');}};
  t.mock.method(TargetSessionClient,'connect',async()=>client);
  return {events,requests};
}

for(const target of ['computwin_list_components','computwin_query_connections']) {
  for(const fault of ['overlap','missing','total','source']) {
    test(`capture rejects ${fault} across individually valid ${target} pages and cleans up`,async t=>{
      const {events}=fixture(t,target,fault);
      await assert.rejects(captureDefinition({...options,connections:target==='computwin_query_connections'}),error=>{
        assert.equal(error.code,'PROTOCOL');
        assert.match(error.message,/capture page/i);
        assert.equal(error.capture.calls.at(-1).tool,'computwin_release_machine');
        return true;
      });
      assert.deepEqual(events.slice(-2),['computwin_release_machine','close']);
    });
  }
}
for(const mode of ['complete','unknown','late']) {
  test(`capture preserves complete component and per-subject connection walks with ${mode} totals`,async t=>{
    const {events,requests}=fixture(t,'computwin_list_components',mode);
    const captured=await captureDefinition({...options,connections:true});
    assert.deepEqual(captured.details.map(item=>item.entity.component_id),['memory_0','memory_1','memory_2']);
    assert.deepEqual(captured.connections.map(item=>item.id),Array.from({length:3},()=>['link_0','link_1','link_2']).flat());
    assert.equal(requests.filter(request=>request.cursor==='page-2').length,4);
    assert.deepEqual(events.slice(-2),['computwin_release_machine','close']);
  });
}

for (const [override,expected] of [[undefined,100],[7,7],[1000,500]]) {
  test(`connection page request uses advertised limits with override ${override}`, async t=>{
    const {requests}=fixture(t,'computwin_query_connections','complete');
    const capture=await captureDefinition({...options,connections:true,...(override===undefined?{}:{connectionPageSize:override})});
    const connectionRequests=requests.filter(request=>request.direction==='both');
    assert(connectionRequests.length>0);
    assert(connectionRequests.every(request=>request.page_size===expected));
    assert.deepEqual(capture.connections.map(item=>item.id),Array.from({length:3},()=>['link_0','link_1','link_2']).flat());
  });
}

for (const connectionPageSize of [0,-1,1.5,Infinity]) {
  test(`invalid connection page size ${connectionPageSize} fails and releases`, async t=>{
    const {events}=fixture(t,'computwin_query_connections','complete');
    await assert.rejects(captureDefinition({...options,connections:true,connectionPageSize}),/positive safe integer/);
    assert.deepEqual(events.slice(-2),['computwin_release_machine','close']);
  });
}
