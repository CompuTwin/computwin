import assert from 'node:assert/strict';
import {spawn, execFile} from 'node:child_process';
import {createHash} from 'node:crypto';
import {mkdtemp, mkdir, cp, readFile, writeFile} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join, relative} from 'node:path';
import {fileURLToPath} from 'node:url';
import {promisify} from 'node:util';
import {machineEntityKey} from '@memdev/contracts';
import {nativeScenarios} from '../../integration/native-scenarios.mjs';
import {findNativeModel} from '../../integration/native-model.mjs';
import {prepareCaseStudyExtension} from '../case-studies/extension.mjs';

const root = fileURLToPath(new URL('../../../', import.meta.url));
const parent = join(tmpdir(), 'computwin-python-intent');
await mkdir(parent, {recursive:true});
const out = await mkdtemp(join(parent, 'run-')), workspace = join(out, 'workspace'), scratch = join(workspace, 'scratch');
await mkdir(workspace); await mkdir(scratch, {mode:0o700}); await mkdir(join(workspace, '.vscode')); await mkdir(join(workspace, 'machines'));
const product = await prepareCaseStudyExtension(root, out, process.env.MEMDEV_EXTENSION_PATH);
const producer = process.env.COMPUTWIN_CLI_BIN ?? join(root, 'target/release/computwin');
const selected = process.env.MEMDEV_PYTHON_PROFILES ?? 'all';
assert.ok(['all', 'numa', 'numa-nvl72'].includes(selected), 'MEMDEV_PYTHON_PROFILES must be all, numa or numa-nvl72');
const scenarios = {numa:nativeScenarios['dual-epyc-9654-nps4'],nvl72:nativeScenarios['gb200-nvl72-single-rack'],datacenter:nativeScenarios['datacenter-200mw']};
const profiles = {};
for (const [name, scenario] of Object.entries(scenarios)) {
  if (selected === 'numa' && name !== 'numa') continue;
  if (selected === 'numa-nvl72' && name === 'datacenter') continue;
  const graph = join(workspace, 'machines', name + '.graph');
  const command = ['build', join(root, 'examples/designs', scenario.design, 'design.v'), '-o', graph];
  await writeFile(join(out, name + '-build.command.json'), JSON.stringify({producer,command},null,2));
  let result;
  try { result = await promisify(execFile)(producer, command, {cwd:root,timeout:900000,maxBuffer:16*1024*1024}); }
  catch (error) { result=error; throw error; }
  finally { await writeFile(join(out,name+'-build.stdout.log'),result?.stdout??''); await writeFile(join(out,name+'-build.stderr.log'),result?.stderr??''); }
  const roles = {worker:{kind:'device',path:scenario.target}};
  if (name === 'numa') roles.memory = {kind:'internal_component',owner_path:scenario.target,component_id:'hardware/memory_a'};
  profiles[name] = {machine:relative(workspace, await findNativeModel(graph)),roles};
}
await writeFile(join(workspace,'memdev.json'),JSON.stringify({version:1,default_profile:'numa',profiles,bindings:[]},null,2)+'\n');
await cp(join(root,'examples/python-intent/annotated_compute.py'),join(workspace,'pipeline.py'));
await writeFile(join(workspace,'.vscode/settings.json'),JSON.stringify({'memdev.computwin.executable':producer}));
const userData = await mkdtemp(join(tmpdir(),'memdev-python-code-')), extensions = join(out,'extensions');
await mkdir(join(userData,'User'),{recursive:true}); await mkdir(extensions);
await writeFile(join(userData,'User/settings.json'),JSON.stringify({'telemetry.telemetryLevel':'off','update.mode':'none','extensions.autoUpdate':false,'extensions.autoCheckUpdates':false,'workbench.startupEditor':'none'}));
await cp(product,join(extensions,'racktwin.memdev-0.1.0'),{recursive:true});
const host=join(out,'test-host'); await mkdir(host);
await writeFile(join(host,'package.json'),JSON.stringify({name:'memdev-python-intent-host',publisher:'racktwin-tests',version:'0.0.1',engines:{vscode:'^1.102.0'},main:'index.cjs'}));
await writeFile(join(host,'index.cjs'),'exports.activate=()=>{};\n');
const executable=process.env.MEMDEV_VSCODE_EXECUTABLE??'/Applications/Visual Studio Code.app/Contents/MacOS/Code';
const args=['--new-window','--disable-workspace-trust','--skip-welcome','--skip-release-notes','--user-data-dir='+userData,'--extensions-dir='+extensions,'--extensionDevelopmentPath='+host,'--extensionTestsPath='+join(root,'tests/extension/python-intent/index.cjs'),workspace];
const env={...process.env,MEMDEV_EXTENSION_REPORT:join(out,'report.json'),MEMDEV_PYTHON_EXAMPLE:'annotated_compute.py'}; delete env.ELECTRON_RUN_AS_NODE; delete env.VSCODE_IPC_HOOK_CLI;
await writeFile(join(out,'launch.json'),JSON.stringify({executable,args,product,producer,userData,workspace,selected},null,2)+'\n');
console.log('Python intent editor evidence:',out);
const child=spawn(executable,args,{cwd:root,env,detached:process.platform !== 'win32',stdio:['ignore','pipe','pipe']}),stdout=[],stderr=[];
let hostTimedOut=false, hostForce;
const stopHost = signal => { try { process.platform === 'win32' ? child.kill(signal) : process.kill(-child.pid, signal); } catch (error) { if (error.code !== 'ESRCH') throw error; } };
const hostTimer=setTimeout(()=>{hostTimedOut=true;stopHost('SIGTERM');hostForce=setTimeout(()=>stopHost('SIGKILL'),2000);},120000);
child.stdout.on('data',part=>stdout.push(part)); child.stderr.on('data',part=>stderr.push(part));
let result;
try { result=await new Promise((done,reject)=>{child.once('error',reject);child.once('close',(code,signal)=>done({code,signal}));}); }
finally {clearTimeout(hostTimer);clearTimeout(hostForce);}
await writeFile(join(out,'stdout.log'),Buffer.concat(stdout)); await writeFile(join(out,'stderr.log'),Buffer.concat(stderr));
await writeFile(join(out,'host-exit.json'),JSON.stringify({...result,timedOut:hostTimedOut},null,2)+'\n');
assert.equal(hostTimedOut,false,'VS Code host timed out; see preserved logs');
assert.equal(result.code,0,'VS Code host failed; see preserved logs');
const report=JSON.parse(await readFile(join(out,'report.json'),'utf8'));
console.log(JSON.stringify({result,status:report.status,checks:report.checks,error:report.error,profiles:selected},null,2));
assert.equal(report.status,'passed');
const expectedChecks = ['activation','open_annotated_source','static_role_context','actual_hover',
  'hardware_without_tree_page','reverse_exact_annotation_span','unsaved_context','stale_navigation',
  'syntax_failure','syntax_recovery',...(selected !== 'numa' ? ['profile_rebinding_missing_memory',
    'nvl72_hardware_navigation'] : []),...(selected === 'all' ? ['datacenter_profile_context'] : []),'cleanup'];
assert.deepEqual(report.checks,expectedChecks,'VS Code host did not complete the required assertions');
const diskHash='sha256:'+createHash('sha256').update(await readFile(join(workspace,'pipeline.py'))).digest('hex');
assert.equal(report.payloads[0].context.source.sha256,diskHash);
const associations=[];
for(const payload of report.payloads){
  assert.equal(payload.status,'ok'); const context=payload.context;
  const resolve=report.nativeCalls.find(call=>call.tool==='computwin_resolve_machine'&&call.result.snapshot?.fingerprint===context.snapshot.fingerprint);
  assert.ok(resolve,'Context must identify an actual captured native resolution');
  assert.deepEqual(context.snapshot,resolve.result.snapshot); assert.deepEqual(context.machine_source,resolve.result.source);
  for(const scope of [context.file_context,...context.scopes]){
    for(const declaration of scope.declarations) if(declaration.origin.kind==='annotation'){
      assert.equal(declaration.origin.location.sha256,context.source.sha256); assert.equal(declaration.origin.location.uri,context.source.uri);
    }
    for(const binding of Object.values(scope.role_bindings)) if(binding.state==='resolved'){
      const inspect=report.nativeCalls.find(call=>call.tool==='computwin_inspect_component'&&call.result.snapshot?.fingerprint===context.snapshot.fingerprint&&machineEntityKey(call.result.detail.entity)===machineEntityKey(binding.entity));
      assert.ok(inspect,'Resolved role must have a matching actual native inspection');
    }
  }
  associations.push({profile:context.profile,source:context.source,machine_source:context.machine_source,snapshot:context.snapshot});
}
await writeFile(join(out,'associations.json'),JSON.stringify({status:'passed',profiles:selected,initial_disk_sha256:diskHash,contexts:associations},null,2)+'\n');
const runtime=spawn(process.env.MEMDEV_PYTHON_EXECUTABLE??'python3',['-B',join(workspace,'pipeline.py')],{cwd:workspace,env:{...process.env,PYTHONPATH:join(root,'python/memdev_hints/src'),PYTHONDONTWRITEBYTECODE:'1'},stdio:['ignore','pipe','pipe']}),runtimeOut=[],runtimeErr=[];
runtime.stdout.on('data',part=>runtimeOut.push(part)); runtime.stderr.on('data',part=>runtimeErr.push(part));
let runtimeTimedOut=false, runtimeForce;
const runtimeTimer=setTimeout(()=>{runtimeTimedOut=true;runtime.kill('SIGTERM');runtimeForce=setTimeout(()=>runtime.kill('SIGKILL'),2000);},60000);
let runtimeExit;
try {runtimeExit=await new Promise((done,reject)=>{runtime.once('error',reject);runtime.once('close',code=>done(code));});}
finally {clearTimeout(runtimeTimer);clearTimeout(runtimeForce);}
await writeFile(join(out,'runtime-stdout.log'),Buffer.concat(runtimeOut)); await writeFile(join(out,'runtime-stderr.log'),Buffer.concat(runtimeErr));
await writeFile(join(out,'runtime-exit.json'),JSON.stringify({exit_code:runtimeExit,timedOut:runtimeTimedOut},null,2)+'\n');
assert.equal(runtimeTimedOut,false,'Example runtime timed out; see preserved stderr'); assert.equal(runtimeExit,0,'Example runtime failed; see preserved stderr'); assert.equal(Number(Buffer.concat(runtimeOut).toString().trim()),335839505);
console.log(selected === 'all' ? 'PASS: all Python intent profiles and explicit runtime' : `PASS: ${selected} Python intent and explicit runtime (partial qualification)`);
