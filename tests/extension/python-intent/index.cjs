const assert=require('node:assert/strict');
const fs=require('node:fs/promises');
const path=require('node:path');
const vscode=require('vscode');
exports.run=async()=>{
 const checks=[],payloads=[],hoverResults=[],nativeCalls=[],clients=[];let failure,extension,targets,client;
 const progress=path.join(path.dirname(process.env.MEMDEV_EXTENSION_REPORT),'progress.jsonl');
 const record=event=>require('node:fs').appendFileSync(progress,JSON.stringify({time:new Date().toISOString(),...event})+'\n');
 const add=checks.push.bind(checks);checks.push=(...items)=>{record({checks:items});return add(...items);};
 try{
  extension=vscode.extensions.getExtension('racktwin.memdev');assert.ok(extension);targets=await extension.activate();checks.push('activation');
  const machines=targets.sourcePublications.machines, connect=machines.connect;
  machines.connect=async(...args)=>{const c=await connect(...args);client=c;clients.push({client:c,pid:c.pid});const call=c.call.bind(c);c.call=async(...args)=>{const result=await call(...args);nativeCalls.push({tool:args[0],request:args[1],result});return result;};return c;};
  const folder=vscode.workspace.workspaceFolders[0],sourceUri=vscode.Uri.joinPath(folder.uri,'pipeline.py');
  await vscode.commands.executeCommand('memdev.selectTarget',{workspaceUri:folder.uri.toString(),profile:'numa'});
  await vscode.commands.executeCommand('memdev.resolveMachine',{workspaceUri:folder.uri.toString()});
  const document=await vscode.workspace.openTextDocument(sourceUri);await vscode.window.showTextDocument(document);checks.push('open_annotated_source');
  async function context(){record({operation:'context_start',version:document.version});const result=await vscode.lm.invokeTool('memdev_get_code_context',{input:{contract_version:1,source_uri:sourceUri.toString()}});const response=JSON.parse(result.content[0].value);payloads.push(response);record({operation:'context_return',status:response.status,extraction:response.context?.extraction,error:response.error});assert.equal(response.status,'ok',JSON.stringify(response.error));return response.context;}
  let current=await context();assert.equal(current.extraction.state,'supported');
  let scope=current.scopes.find(s=>s.scope.kind==='parameter'&&s.scope.parameter==='samples');assert.ok(scope);
  assert.equal(scope.role_bindings.target_role.entity.path,'host');assert.equal(scope.role_bindings.memory_role.entity.component_id,'hardware/memory_a');checks.push('static_role_context');
  const offset=document.getText().indexOf('PreferMemory("memory")'),position=document.positionAt(offset+3);
  const hovers=await vscode.commands.executeCommand('vscode.executeHoverProvider',sourceUri,position);hoverResults.push(hovers);await fs.writeFile(path.join(path.dirname(process.env.MEMDEV_EXTENSION_REPORT),'hover-results.json'),JSON.stringify(hovers,null,2));assert.ok(hovers.some(h=>h.contents.some(c=>String(c.value??c).replaceAll('&nbsp;',' ').includes('CompuTwin declared intent'))));checks.push('actual_hover');
  // Navigation is attempted before any hardware tree expansion.
  const detailUri=await vscode.commands.executeCommand('memdev.goToHardware',{source_uri:sourceUri.toString(),offset,document_version:document.version,field:'memory_role'});
  const detail=await vscode.workspace.openTextDocument(detailUri);
  for(let i=0;i<600&&!detail.getText().includes('hardware/memory_a');i++)await new Promise(done=>setTimeout(done,10));
  assert.match(detail.getText(),/memory_a/);checks.push('hardware_without_tree_page');
  const refs=await vscode.commands.executeCommand('memdev.findCodeReferences');assert.ok(refs.some(ref=>ref.uri.toString()===sourceUri.toString()&&document.getText(ref.range).includes('PreferMemory')));checks.push('reverse_exact_annotation_span');
  await vscode.window.showTextDocument(document);
  const priorVersion=document.version,prior=current.source.sha256;
  const edit=new vscode.WorkspaceEdit();const start=document.getText().indexOf('objective="throughput"');edit.replace(sourceUri,new vscode.Range(document.positionAt(start),document.positionAt(start+'objective="throughput"'.length)),'objective="latency"');assert.ok(await vscode.workspace.applyEdit(edit));assert.equal(document.isDirty,true);
  current=await context();assert.notEqual(current.source.sha256,prior);assert.equal(current.source.document_version,document.version);assert.equal(current.scopes.find(s=>s.scope.kind==='symbol'&&s.scope.symbol==='sum_squares').effective.objective,'latency');checks.push('unsaved_context');
  await assert.rejects(vscode.commands.executeCommand('memdev.goToHardware',{source_uri:sourceUri.toString(),offset,document_version:priorVersion,field:'memory_role'}));checks.push('stale_navigation');
  const breaking=new vscode.WorkspaceEdit();breaking.insert(sourceUri,new vscode.Position(0,0),'def broken(:\n');assert.ok(await vscode.workspace.applyEdit(breaking));current=await context();assert.equal(current.extraction.state,'parse_error');assert.deepEqual(current.scopes,[]);assert.ok(current.diagnostics.some(d=>d.code==='SOURCE_PARSE_ERROR'));checks.push('syntax_failure');
  const recover=new vscode.WorkspaceEdit();recover.delete(sourceUri,new vscode.Range(new vscode.Position(0,0),new vscode.Position(1,0)));assert.ok(await vscode.workspace.applyEdit(recover));current=await context();assert.equal(current.extraction.state,'supported');checks.push('syntax_recovery');
  if (process.env.MEMDEV_PYTHON_PROFILES !== 'numa') {
  await vscode.commands.executeCommand('memdev.selectTarget',{workspaceUri:folder.uri.toString(),profile:'nvl72'});await vscode.commands.executeCommand('memdev.resolveMachine',{workspaceUri:folder.uri.toString()});current=await context();
  scope=current.scopes.find(s=>s.scope.kind==='parameter'&&s.scope.parameter==='samples');assert.equal(scope.role_bindings.target_role.entity.path,'DC/HALL/ROW_0/RACK_0/gb200_tray_s0_0');assert.equal(scope.role_bindings.memory_role.state,'unresolved');assert.equal(scope.role_bindings.memory_role.reason,'missing_role');checks.push('profile_rebinding_missing_memory');
  const nvl72Uri=await vscode.commands.executeCommand('memdev.goToHardware',{source_uri:sourceUri.toString(),offset:document.getText().indexOf('PreferMemory("memory")'),document_version:document.version,field:'target_role'});
  const nvl72Detail=await vscode.workspace.openTextDocument(nvl72Uri);
  for(let i=0;i<600&&!nvl72Detail.getText().includes('gb200_tray_s0_0');i++)await new Promise(done=>setTimeout(done,10));
  assert.match(nvl72Detail.getText(),/DC\/HALL\/ROW_0\/RACK_0\/gb200_tray_s0_0/);checks.push('nvl72_hardware_navigation');
  }
  if (process.env.MEMDEV_PYTHON_PROFILES !== 'numa' && process.env.MEMDEV_PYTHON_PROFILES !== 'numa-nvl72') {
  await vscode.commands.executeCommand('memdev.selectTarget',{workspaceUri:folder.uri.toString(),profile:'datacenter'});await vscode.commands.executeCommand('memdev.resolveMachine',{workspaceUri:folder.uri.toString()});current=await context();
  scope=current.scopes.find(s=>s.scope.kind==='parameter'&&s.scope.parameter==='samples');
  assert.equal(scope.role_bindings.target_role.entity.path,'DC/HALL/compute_budget/rows[0]/row/computes[0]/unit/computers[0]/unit');assert.equal(scope.role_bindings.memory_role.state,'unresolved');assert.equal(scope.role_bindings.memory_role.reason,'missing_role');assert.equal(current.coverage.runtime,'not_observed');checks.push('datacenter_profile_context');
  }
 }catch(error){failure=error;}
 finally{
  try{const implementation=await import(require('node:url').pathToFileURL(path.join(extension.extensionPath,'build/extension.js')));await implementation.deactivate();for(const owned of clients){assert.equal(owned.client.closed,true);try{process.kill(owned.pid,0);assert.fail('Native process remained alive');}catch(error){assert.equal(error.code,'ESRCH');}}checks.push('cleanup');}catch(error){failure??=error;}
  await fs.writeFile(process.env.MEMDEV_EXTENSION_REPORT,JSON.stringify({status:failure?'failed':'passed',checks,payloads,hoverResults,nativeCalls,vscode:vscode.version,example:process.env.MEMDEV_PYTHON_EXAMPLE??'annotated_tensor.py',error:failure?{message:failure.message,stack:failure.stack}:null,scope:'Actual local VS Code annotated Python workflow; no application Python executed by extension'},null,2)+'\n');
 }
 if(failure)throw failure;
};
