import assert from 'node:assert/strict';
import { execFile } from 'node:child_process';
import { promisify } from 'node:util';
import { mkdtemp, mkdir, writeFile, readFile, readdir } from 'node:fs/promises';
import { join } from 'node:path';
import { tmpdir } from 'node:os';
import { fileURLToPath } from 'node:url';
import { findNativeModel } from '../../integration/native-model.mjs';
const root=fileURLToPath(new URL('../../../',import.meta.url)), execute=promisify(execFile);
const out=await mkdtemp(join(tmpdir(),'racktwin-native-llm-'));console.log('M3.1 evidence:',out);
const producer=process.env.COMPUTWIN_CLI_BIN??join(root,'target/release/computwin');
const python=process.env.MEMDEV_PYTHON_EXECUTABLE??'python3';
const env={...process.env,PYTHONDONTWRITEBYTECODE:'1',GLOO_SOCKET_IFNAME:process.env.GLOO_SOCKET_IFNAME??(process.platform==='darwin'?'lo0':'lo')};
async function run(name,program,args,overrides={}){
 let result;try{result=await execute(program,args,{cwd:root,env:{...env,...overrides},timeout:300000,maxBuffer:32*1024*1024});}catch(error){result=error;throw error;}
 finally{await writeFile(join(out,name+'.stdout.log'),result?.stdout??'');await writeFile(join(out,name+'.stderr.log'),result?.stderr??'');}
 return result.stdout;
}
const runs=[];
function knownValue(detail, key) {
  const value = detail.properties?.[key];
  return value && value.state === 'known' ? value.value : null;
}
function placementUnits(capture) {
  const ids=new Set();
  for(const detail of capture.components??[]) {
    if(!['gpu','gpu_package'].includes(knownValue(detail,'component_kind'))) continue;
    const key=JSON.stringify([detail.entity.owner_path,detail.entity.component_id]);
    assert(!ids.has(key),'duplicate exact GPU identity');ids.add(key);
  }
  return ids.size;
}
function automaticTp(model, domainSizes) {
  const largest = domainSizes.length ? Math.max(...domainSizes) : 0;
  const fields = ['heads', 'kv_heads', 'hidden', 'ffn', 'vocab'];
  let degree = 1;
  for (let size = 1; size <= Math.min(model.kv_heads, largest); size++) {
    if (fields.every(field => model[field] % size === 0)) degree = size;
  }
  return degree;
}
await run('planner-tests',python,['-m','unittest','discover','-s','tests/acceptance/llm-topology','-v']);
for(const [mode,machine,owner] of [['training','nvl72-two-racks','DC/HALL/ROW_0'],['inference','nvl72-one-rack','DC/HALL/ROW_0/RACK_0']]){
 const captured=join(out,mode+'-topology.json'),planned=join(out,mode+'-plan.json'),scratch=join(out,mode+'-scratch');
 const graph=join(out,mode+'.graph');
 await run(mode+'-build',producer,['build',join(root,'examples/designs',machine,'design.v'),'-o',graph]);
 const model = await findNativeModel(graph);
 await run(mode+'-capture',process.execPath,['examples/llm-topology/capture.mjs','--executable',producer,
 '--root',graph,'--machine',model,
 '--owner',owner,'--scratch',scratch,'--out',captured],{COMPUTWIN_YOSYS:join(out,'disabled-yosys')});
 const capture=JSON.parse(await readFile(captured));assert.equal(capture.calls.at(-1).tool,'computwin_release_machine');assert.equal(capture.calls.at(-1).response.status,'ok');assert.deepEqual(await readdir(scratch),[]);
 const text=await run(mode+'-plan',python,['-B','examples/llm-topology/planner.py',captured,'--mode',mode]);await writeFile(planned,text);
 const plan=JSON.parse(text);assert.equal(plan.status,'planned',plan.reason);
 assert.equal(placementUnits(capture),mode==='training'?144:72);
 assert.deepEqual(plan.nvlink_domains_gpu_counts,mode==='training'?[72,72]:[72]);
 assert(plan.rank_assignment.every(gpu=>gpu.capacity_bytes===null && gpu.hostname===null && gpu.cuda_device===null));
 assert.equal(plan.rank_assignment.length + plan.unused_devices.length, placementUnits(capture));
 assert.equal(plan.mesh.tp, automaticTp(plan.model, plan.nvlink_domains_gpu_counts));
 assert.equal(plan.rank_assignment.length, plan.mesh.tp * plan.tensor_parallel_groups.length);
 assert.equal(plan.communication.cross_domain_dp, mode==='training' && new Set(plan.tensor_parallel_groups.map(group => group.domain)).size > 1);
 assert.deepEqual(plan.snapshot,capture.snapshot);
 const stdout=await run(mode+'-execution',python,['-m','torch.distributed.run','--standalone','--nnodes=1','--nproc-per-node=4','examples/llm-topology/run.py',mode,'--plan',planned]);
 const runtime=JSON.parse(stdout.slice(stdout.indexOf('{')));assert.equal(runtime.status,'passed');assert.deepEqual(runtime.source_snapshot,plan.snapshot);
 assert.equal(new Set(runtime.projected_assignment.map(device=>device.rack_id)).size,mode==='training'?2:1);
 await writeFile(join(out,mode+'-runtime.json'),JSON.stringify(runtime,null,2)+'\n');
 runs.push({mode,mesh:plan.mesh,domains:plan.nvlink_domains_gpu_counts,memory:plan.memory,snapshot:plan.snapshot,verified:runtime.verified});
}
await writeFile(join(out,'checkpoint.json'),JSON.stringify({status:'passed',milestone:'M3.1',runs,
 scope:'Topology-informed configured large-model plans and actual local tiny-decoder TP/DP execution; no target training/inference or throughput claim'},null,2)+'\n');
console.log('PASS: M3.1 training and inference, native capture/release, topology plans and actual distributed PyTorch references');
