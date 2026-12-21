import assert from 'node:assert/strict';
import {spawn,execFile} from 'node:child_process';
import {promisify} from 'node:util';
import {tmpdir} from 'node:os';
import {prepareCaseStudyExtension} from './extension.mjs';
import {nativeScenarios} from '../../integration/native-scenarios.mjs';
import {mkdtemp,mkdir,cp,writeFile,readFile} from 'node:fs/promises';
import {join} from 'node:path';
import {fileURLToPath} from 'node:url';
const root=fileURLToPath(new URL('../../../',import.meta.url));
const parent=join(tmpdir(),'racktwin-case-study-editor');await mkdir(parent,{recursive:true});
const out=await mkdtemp(join(parent,'run-')), workspace=join(out,'workspace'), scratch=join(workspace,'scratch');
await mkdir(workspace);await mkdir(scratch,{mode:0o700});await mkdir(join(workspace,'.vscode'));
const product=await prepareCaseStudyExtension(root,out,process.env.MEMDEV_EXTENSION_PATH);
const producer=process.env.COMPUTWIN_CLI_BIN??join(root,'target/release/computwin');
for(const name of ['fused_norm.py','cached_inference.py','rack_aggregation.py','hpcg_placement.py','ring_reduce.py','ring_runtime.py','transpose.py','block_spmv.py','kernels'])
  await cp(join(root,'examples/case_studies',name),join(workspace,name),{recursive:true});
const manifest=JSON.parse(await readFile(join(root,'examples/case_studies/memdev.json'),'utf8'));
const scenarios={numa:nativeScenarios['dual-epyc-9654-nps4'],nvl72:nativeScenarios['gb200-nvl72-single-rack'],datacenter:nativeScenarios['datacenter-200mw']};
await mkdir(join(workspace,'machines'));
for(const [profile,scenario] of Object.entries(scenarios)) {
 const graph=join(workspace,'machines',profile+'.graph');
 const command=[ 'build',join(root,'examples/designs',scenario.design,'design.v'),'-o',graph ];
 await writeFile(join(out,profile+'-build.command.json'),JSON.stringify({producer,command},null,2));
 let result;try{result=await promisify(execFile)(producer,command,{cwd:root,timeout:900000,maxBuffer:16*1024*1024});}
 catch(error){result=error;throw error;}finally{await writeFile(join(out,profile+'-build.stdout.log'),result?.stdout??'');await writeFile(join(out,profile+'-build.stderr.log'),result?.stderr??'');}
 const configured=manifest.profiles[profile];
 configured.roles.worker={kind:'device',path:scenario.target};
 if(profile==='numa') configured.roles.memory={kind:'internal_component',owner_path:scenario.target,component_id:'hardware/memory_a'};
 if(profile==='datacenter') configured.roles.kv_peer={kind:'device',path:scenario.target.replace('computers[0]','computers[1]')};
}
await writeFile(join(workspace,'memdev.json'),JSON.stringify(manifest,null,2)+'\n');
await writeFile(join(workspace,'.vscode/settings.json'),JSON.stringify({'memdev.computwin.executable':producer}));
const userData=await mkdtemp(join(tmpdir(),'memdev-case-study-code-')),extensions=join(out,'extensions');
await mkdir(join(userData,'User'),{recursive:true});await mkdir(extensions);
await writeFile(join(userData,'User/settings.json'),JSON.stringify({'telemetry.telemetryLevel':'off','update.mode':'none','extensions.autoUpdate':false,'extensions.autoCheckUpdates':false,'workbench.startupEditor':'none'}));
await cp(product,join(extensions,'racktwin.memdev-0.1.0'),{recursive:true});
const host=join(out,'test-host');await mkdir(host);
await writeFile(join(host,'package.json'),JSON.stringify({name:'memdev-case-study-host',publisher:'racktwin-tests',version:'0.0.1',engines:{vscode:'^1.102.0'},main:'index.cjs'}));
await writeFile(join(host,'index.cjs'),'exports.activate=()=>{};\n');
const executable=process.env.MEMDEV_VSCODE_EXECUTABLE??'/Applications/Visual Studio Code.app/Contents/MacOS/Code';
const args=['--new-window','--disable-workspace-trust','--skip-welcome','--skip-release-notes','--user-data-dir='+userData,
 '--extensions-dir='+extensions,'--extensionDevelopmentPath='+host,'--extensionTestsPath='+join(root,'tests/extension/case-studies/index.cjs'),workspace];
const env={...process.env,MEMDEV_EXTENSION_REPORT:join(out,'report.json')};delete env.ELECTRON_RUN_AS_NODE;delete env.VSCODE_IPC_HOOK_CLI;
await writeFile(join(out,'launch.json'),JSON.stringify({executable,args,product,producer,userData,workspace},null,2)+'\n');
console.log('Case-study editor evidence:',out);
const child=spawn(executable,args,{cwd:root,env,detached:true,stdio:['ignore','pipe','pipe']}),stdout=[],stderr=[];
child.stdout.on('data',part=>stdout.push(part));child.stderr.on('data',part=>stderr.push(part));
const result=await new Promise((done,reject)=>{child.once('error',reject);child.once('close',(code,signal)=>done({code,signal}));});
await writeFile(join(out,'stdout.log'),Buffer.concat(stdout));await writeFile(join(out,'stderr.log'),Buffer.concat(stderr));
const report=JSON.parse(await readFile(join(out,'report.json'),'utf8'));
console.log(JSON.stringify({result,status:report.status,checks:report.checks,error:report.error},null,2));
assert.equal(report.status,'passed');assert.equal(result.code,0);
