const assert = require('node:assert/strict');
const fs = require('node:fs/promises');
const path = require('node:path');
const { pathToFileURL } = require('node:url');
const { execFileSync } = require('node:child_process');
const crypto = require('node:crypto');
const vscode = require('vscode');
const sha = text => 'sha256:' + crypto.createHash('sha256').update(text).digest('hex');
exports.run = async () => {
  const fixture = JSON.parse(process.env.MEMDEV_SCENARIO_CONFIG), checks = [], responses = [], rendered = [], clients = [], calls = [];
  const extension = vscode.extensions.getExtension('racktwin.memdev'); assert.ok(extension);
  const implementation = await import(pathToFileURL(path.join(extension.extensionPath, 'build/extension.js')));
  const { validateContract } = await import(pathToFileURL(path.join(process.env.MEMDEV_TEST_ROOT, 'packages/contracts/build/index.js')));
  const { MachineTree } = await import(pathToFileURL(path.join(extension.extensionPath, 'build/machineTree/tree.js')));
  const originalChildren = MachineTree.prototype.getChildren; const loadedPages = []; const entityCommands = []; let observedTree;
  MachineTree.prototype.getChildren = async function(node) { observedTree=this; const result = await originalChildren.call(this,node); loadedPages.push({node,result}); for (const child of result) { const item = this.getTreeItem(child); if (item.command?.command === "memdev.openMachineDetails") entityCommands.push(item.command); } return result; };
  const progress = async stage => fs.writeFile(path.join(path.dirname(process.env.MEMDEV_EXTENSION_REPORT),"progress.json"),JSON.stringify({stage,timestamp_utc:new Date().toISOString(),checks,native_calls:calls.length,complete:false},null,2)+"\n");
  let failure;
  try {
    const targets = await extension.activate(); checks.push('activation');
    const machines = targets.sourcePublications.machines, connect = machines.connect;
    machines.connect = async (...args) => { const client = await connect(...args); clients.push({client,pid:client.pid}); const call = client.call.bind(client); client.call = async (...args) => { const result = await call(...args); calls.push({tool:args[0],request:args[1],result});return result; }; return client; };
    const folder = vscode.workspace.workspaceFolders[0];
    await vscode.commands.executeCommand('memdev.selectTarget', {workspaceUri:folder.uri.toString(),profile:'primary'});
    const resolved = await vscode.commands.executeCommand('memdev.resolveMachine', {workspaceUri:folder.uri.toString()});
    const modelUri = vscode.Uri.joinPath(folder.uri, fixture.model_path);
    assert.equal(resolved.machine.source.uri, modelUri.toString());
    assert.equal(resolved.machine.source.sha256, 'sha256:' + fixture.model_sha256);
    assert.equal(resolved.machine.coverage.runtime, 'not_observed'); checks.push('resolve');
    async function invoke() {
      const result = await vscode.lm.invokeTool('memdev_get_code_context', {input:{contract_version:1,source_uri:vscode.Uri.joinPath(folder.uri,'source.c').toString()}});
      const response=JSON.parse(result.content[0].value);validateContract('https://computwin.invalid/contracts/memdev/v1/code-context.response.schema.json',response);
      assert.equal(response.status,'ok');responses.push(response);return response.context;
    }
    const context = await invoke();assert.equal(context.file_context.role_bindings.target_role.entity.path,fixture.target);
    assert.equal(context.snapshot.fingerprint,resolved.machine.snapshot.fingerprint);assert.equal(context.coverage.runtime,'not_observed');checks.push('ai_context');
    const wait = async predicate => {for(let i=0;i<600;i++){if(await predicate())return;await new Promise(done=>setTimeout(done,10));}assert.fail('Editor did not settle');};
    const command = async name => {await vscode.commands.executeCommand(name);await new Promise(done=>setTimeout(done,100));};
    await command('memdev.hardware.focus');await command('list.focusFirst');await command('list.expand');await command('list.focusDown');await command('list.expand');
    await wait(()=>entityCommands.length > 0);
    // Use the command and opaque arguments supplied by the actual TreeItem.
    await vscode.commands.executeCommand(entityCommands[0].command,...entityCommands[0].arguments);
    await wait(()=>vscode.window.activeTextEditor?.document.uri.scheme==='memdev-machine' && vscode.window.activeTextEditor.document.getText().includes(context.snapshot.fingerprint));
    const details=vscode.window.activeTextEditor.document;assert.match(details.getText(),/Runtime: not_observed/);rendered.push({kind:'details',uri:details.uri.toString(),text:details.getText()});checks.push('hardware_details');
    await vscode.commands.executeCommand('memdev.openMachineRelations',details.uri);
    await wait(()=>vscode.window.activeTextEditor?.document.uri.scheme==='memdev-relations' && vscode.window.activeTextEditor.document.getText().includes(context.snapshot.fingerprint));
    rendered.push({kind:'relations',text:vscode.window.activeTextEditor.document.getText()});checks.push('relations');
    await vscode.window.showTextDocument(details);const opening=vscode.commands.executeCommand('memdev.openMachineSource',details.uri);
    await new Promise(done=>setTimeout(done,150));await vscode.commands.executeCommand('workbench.action.acceptSelectedQuickOpenItem');
    const uri=await opening;assert.ok(uri,'The referenced source must open');
    const refs = calls.filter(call=>call.tool==='computwin_inspect_component' && call.result.status==='ok').flatMap(call=>call.result.detail.source_refs);
    const openedReference = refs.find(ref=>ref.uri===uri.toString());assert.ok(openedReference,'Opened file must be identified by actual native evidence');
    const active=vscode.window.activeTextEditor?.document;
    const isNativeStore = uri.toString() === modelUri.toString() && fixture.model_path.endsWith('/model.sqlite');
    if (isNativeStore) assert.match(openedReference.selector.collection, /^term\./);
    const synchronized=!isNativeStore && active?.uri.toString()===uri.toString();
    let verifiedMaterialization;
    if(synchronized)verifiedMaterialization=active.getText();
    else {
      const input=vscode.window.tabGroups.activeTabGroup.activeTab?.input;
      assert.equal(input?.uri?.toString(),uri.toString(),'VS Code opens the exact saved source');
      if (!isNativeStore) assert.ok(input instanceof vscode.TabInputText);
      verifiedMaterialization=await fs.readFile(uri.fsPath,isNativeStore ? undefined : 'utf8');
    }
    // Matching provenance describes this unchanged fixture, not admission.
    assert.equal(sha(verifiedMaterialization),openedReference.sha256);
    rendered.push({kind:'verified_source',uri:uri.toString(),sha256:openedReference.sha256,utf8_bytes:Buffer.byteLength(verifiedMaterialization),extension_text_synchronized:synchronized,displayed_tab:true});checks.push('verified_source');
    if (fixture.scenario.id === 'gb200-nvl72-single-rack' && process.env.MEMDEV_M2_NVL72_WALKTHROUGH === '1') {
      const rootNode=loadedPages.find(page=>!page.node).result[0];
      const groups=await observedTree.getChildren(rootNode);
      const devices=groups.find(node=>observedTree.getTreeItem(node).label==='Devices');assert.ok(devices);
      let page=await observedTree.getChildren(devices); const nodes=[]; let pages=0;
      while(true){
        assert.ok(++pages<=4,'Device pages must make bounded progress');
        const items=page.map(node=>({node,item:observedTree.getTreeItem(node)}));
        nodes.push(...items.filter(({item})=>item.command?.command==='memdev.openMachineDetails'));
        const next=items.find(({item})=>String(item.label).startsWith('Next page'));
        if(!next)break;page=await observedTree.getChildren(next.node);
      }
      assert.equal(nodes.length,83);assert.equal(pages,2);
      const classifications=[];
      for(const {item} of nodes){
        const entity=JSON.parse(item.description);
        await vscode.commands.executeCommand(item.command.command,...item.command.arguments);
        await wait(()=>vscode.window.activeTextEditor?.document.uri.scheme==='memdev-machine'
          && vscode.window.activeTextEditor.document.getText().includes(context.snapshot.fingerprint)
          && vscode.window.activeTextEditor.document.getText().includes('"path":"'+entity.path+'"'));
        const document=vscode.window.activeTextEditor.document,text=document.getText();assert.match(text,/Runtime: not_observed/);
        const inspected=calls.findLast(call=>call.tool==='computwin_inspect_component' && call.request.entity.path===entity.path);
        assert.equal(inspected.result.status,'ok');const properties=inspected.result.detail.properties;
        assert.equal(properties.node_kind.state,'known');assert.equal(properties.rack_id.state,'known');
        assert.ok(text.includes('"node_kind": "'+properties.node_kind.value+'"'));
        assert.ok(text.includes('"rack_id": "'+properties.rack_id.value+'"'));
        classifications.push({path:entity.path,kind:properties.node_kind.value,rack:properties.rack_id.value});
        rendered.push({kind:'nvl72_device',uri:document.uri.toString(),text});
        await vscode.commands.executeCommand('workbench.action.closeActiveEditor');
      }
      for(const [kind,count] of [['compute',18],['nv_switch',9]]){
        const members=classifications.filter(item=>item.kind===kind);assert.equal(members.length,count);
        assert.deepEqual([...new Set(members.map(item=>item.rack))],['DC/HALL/ROW_0/RACK_0']);
      }
      assert.ok(classifications.some(item=>item.rack!=='DC/HALL/ROW_0/RACK_0'));
      assert.ok(verifiedMaterialization);
      const authored=await vscode.workspace.openTextDocument(vscode.Uri.joinPath(folder.uri,'machine.graph/model.sqlite'));
      await vscode.window.showTextDocument(authored);assert.equal(sha(authored.getText()),resolved.machine.source.sha256);
      const output=path.dirname(process.env.MEMDEV_EXTENSION_REPORT),authoredPath=path.join(output,'displayed-model.sqlite'),materializedPath=path.join(output,'displayed-materialized.json');
      await fs.writeFile(authoredPath,authored.getText());await fs.writeFile(materializedPath,verifiedMaterialization);
      const facts=JSON.parse(execFileSync('python3',[path.join(process.env.MEMDEV_TEST_ROOT,'tests/acceptance/workspace/audit_nvl72_snapshot.py'),authoredPath,materializedPath,context.snapshot.fingerprint,resolved.machine.engine.build_id],{encoding:'utf8'}));
      rendered.push({kind:'nvl72_population_audit',facts,classifications,authored_sha256:sha(authored.getText()),materialized_sha256:sha(verifiedMaterialization)});
      checks.push('nvl72_population_and_fabric');
    }
    if (fixture.scenario.id === 'dual-epyc-9654-nps4' && process.env.MEMDEV_M2_NUMA_WALKTHROUGH === '1') {
      // Retrieve the public tree provider's actual category/page. These are real
      // opaque nodes, with unchanged native reads and final publication checks.
      const rootNode=loadedPages.find(page=>!page.node).result[0];
      const groups=await observedTree.getChildren(rootNode);
      const internal=groups.find(node=>observedTree.getTreeItem(node).label==='Internal components');assert.ok(internal);
      const components=await observedTree.getChildren(internal);assert.equal(components.length,17);
      const displayed=new Map();
      for(const node of components){
        const item=observedTree.getTreeItem(node);assert.equal(item.command.command,'memdev.openMachineDetails');
        await vscode.commands.executeCommand(item.command.command,...item.command.arguments);
        await wait(()=>vscode.window.activeTextEditor?.document.uri.scheme==='memdev-machine'
          && vscode.window.activeTextEditor.document.getText().includes(context.snapshot.fingerprint)
          && vscode.window.activeTextEditor.document.getText().includes('"component_id":"'+item.label+'"'));
        const document=vscode.window.activeTextEditor.document,text=document.getText();
        assert.match(text,/Runtime: not_observed/);assert.match(text,/"capacity_bytes": unknown \(not_modeled\)/);
        displayed.set(item.label,text);rendered.push({kind:'numa_component',component:item.label,uri:document.uri.toString(),text});
      }
      for(const [index,letter] of [...'abcdefgh'].entries()){
        for(const kind of ['cpu','memory']){
          const text=displayed.get('hardware/'+kind+'_'+letter);assert.ok(text);
          assert.ok(text.includes('"configured_numa_domain_id": "domain_'+letter+'"'));
          assert.ok(text.includes('"configured_numa_socket_id": "socket_'+(index<4?'a':'b')+'"'));
          assert.match(text,/Evidence: derived; method: "computwin.native-materialization.v1"/);
        }
      }
      const nic=displayed.get('hardware/nic');assert.ok(nic);assert.match(nic,/"configured_numa_domain_id": unknown \(not_modeled\)/);
      assert.match(nic,/"configured_numa_socket_id": unknown \(not_modeled\)/);
      checks.push('configured_numa_membership');
    }
    const source=await vscode.workspace.openTextDocument(vscode.Uri.joinPath(folder.uri,'source.c'));await vscode.window.showTextDocument(source);
    const edit=new vscode.WorkspaceEdit();edit.insert(source.uri,source.positionAt(source.getText().length),'// configured target: '+fixture.target+'; placement remains unobserved\n');assert.equal(await vscode.workspace.applyEdit(edit),true);
    const changed=await invoke();assert.equal(changed.source.sha256,sha(source.getText()));assert.equal(changed.source.document_version,source.version);assert.equal(changed.source.buffer_origin,'editor');checks.push('unsaved_code');
    if (fixture.scenario.id === 'datacenter-200mw' && process.env.MEMDEV_M2_DATACENTER_WALKTHROUGH === '1') {
      await progress("start_datacenter_endpoint_search");
      assert.equal(resolved.machine.summary.devices,1721);
      const rootNode=loadedPages.find(page=>!page.node).result[0];
      const groups=await observedTree.getChildren(rootNode),devices=groups.find(node=>observedTree.getTreeItem(node).label==='Devices');
      let page=await observedTree.getChildren(devices),selected,pages=0;
      while(!selected){
        assert.ok(++pages<=16,'Endpoint search must make bounded progress');
        const items=page.map(node=>({node,item:observedTree.getTreeItem(node)}));
        selected=items.find(({item})=>item.command?.command==='memdev.openMachineDetails' && JSON.parse(item.description).path===fixture.target);
        if(selected)break;await progress('datacenter_endpoint_search_page_'+pages);const next=items.find(({item})=>String(item.label).startsWith('Next page'));assert.ok(next,'Configured endpoint must be in tree');page=await observedTree.getChildren(next.node);
      }
      await progress("open_datacenter_endpoint");
      await vscode.commands.executeCommand(selected.item.command.command,...selected.item.command.arguments);
      await wait(()=>vscode.window.activeTextEditor?.document.uri.scheme==='memdev-machine' && vscode.window.activeTextEditor.document.getText().includes(context.snapshot.fingerprint) && vscode.window.activeTextEditor.document.getText().includes('"path":"'+fixture.target+'"'));
      const endpoint=vscode.window.activeTextEditor.document;assert.match(endpoint.getText(),/"node_kind": "compute"/);assert.ok(endpoint.getText().includes('"rack_id": "DC/HALL/compute_budget/rows[0]/row/computes[0]/unit"'));
      rendered.push({kind:'datacenter_endpoint',text:endpoint.getText(),pages});
      await vscode.commands.executeCommand('memdev.openMachineRelations',endpoint.uri);
      await wait(()=>vscode.window.activeTextEditor?.document.uri.scheme==='memdev-relations' && vscode.window.activeTextEditor.document.getText().includes(context.snapshot.fingerprint) && vscode.window.activeTextEditor.document.getText().includes(fixture.target));
      const connections=calls.findLast(call=>call.tool==='computwin_query_connections' && call.request.entity.path===fixture.target);assert.ok(connections);assert.equal(connections.result.status,'ok');assert.ok(connections.result.items.length>0);
      rendered.push({kind:'datacenter_endpoint_relations',text:vscode.window.activeTextEditor.document.getText(),page:connections.result});
      const authoredUri=vscode.Uri.joinPath(folder.uri,'machine.graph/model.sqlite');
      // VS Code displays large files but does not synchronize >50MB documents
      // to extensions. Assert the actual file tab, then hash its saved bytes.
      await vscode.commands.executeCommand('vscode.open',authoredUri);
      await wait(()=>{const input=vscode.window.tabGroups.activeTabGroup.activeTab?.input;
        return input instanceof vscode.TabInputText && input.uri.toString()===authoredUri.toString();});
      const authoredText=await fs.readFile(authoredUri.fsPath,'utf8');
      assert.equal(sha(authoredText),resolved.machine.source.sha256);
      const native = JSON.parse(authoredText);
      const budget = native.power_budgets.assessments.find(item=>item.scope==='DC/HALL/compute_budget');
      assert.ok(budget);assert.equal(budget.basis,'configured');
      assert.equal(budget.effective_cap_milliwatts,200000000000);
      assert.equal(budget.used_milliwatts,199100000000);assert.equal(budget.members.reduce((sum,item)=>sum+item.count,0),181);
      for(const member of budget.members)assert.equal(member.power_milliwatts,1100000000);
      assert.equal(budget.members.reduce((sum,item)=>sum+item.count*item.power_milliwatts,0),budget.used_milliwatts);
      assert.equal(native.fabric.device_hardware_facts[fixture.target].configured_gpu_count,8);
      assert.equal(native.fabric.device_hardware_facts[fixture.target].inventory_complete,false);
      assert.equal(Object.keys(native.components).filter(id=>id.startsWith(fixture.target+'/gpus[')&&id.endsWith('/chip')).length,8);
      rendered.push({kind:'datacenter_authored_budget',uri:authoredUri.toString(),displayed_tab:true,sha256:sha(authoredText),text:authoredText,meaning:'Authored endpoint budget and eight-GPU abstraction, not measured facility load'});checks.push('datacenter_scoped_connectivity');
      await progress('await_datacenter_diagnostics');
      await targets.diagnostics.settled();
      await progress('inspect_datacenter_diagnostics');
      const validation=calls.filter(call=>call.tool==='computwin_validate_machine');assert.ok(validation.length>0);
      const start=validation.findLastIndex(call=>call.request.cursor===undefined);assert.ok(start>=0);
      const walk=validation.slice(start);const rows=walk.flatMap(call=>call.result.items);
      for(const call of walk){assert.equal(call.result.status,'ok');assert.equal(call.result.snapshot.fingerprint,context.snapshot.fingerprint);assert.equal(call.result.coverage.runtime,'not_observed');}
      assert.equal(walk.at(-1).result.next_cursor,null,'Complete traversal reaches its terminal cursor');
      assert.equal(rows.length,walk[0].result.total_count);
      rows.forEach((row,index)=>assert.equal(row.sequence,index));
      const occurrences=rows.reduce((sum,row)=>sum+BigInt(row.occurrences),0n);
      assert.equal(occurrences,BigInt(walk[0].result.totals.total));
      // Native validation reports aggregate graph checks rather than one legacy
      // finding per authored port. Keep an independent check-name/outcome oracle.
      assert.equal(occurrences,6n);
      assert.deepEqual(rows.map(row=>[row.check_name,row.passed]),[
        ['graph.full_mesh_reachability',true],['graph.fabric_only_reachability',true],
        ['graph.no_partitions',false],['graph.no_bridges',false],
        ['graph.uniform_degree',true],['verify.CableLengthFeasibility',false]]);
      const failed=rows.filter(row=>!row.passed),expected=new Map();
      for(const row of failed){const summary='['+row.severity+'] '+JSON.stringify(row.check_name)+': '+JSON.stringify(row.message);expected.set(summary,(expected.get(summary)||0)+1);}
      const reports=vscode.languages.getDiagnostics().filter(([uri])=>uri.scheme==='memdev-diagnostics');let report;
      for(const [uri,diagnostics] of reports){const candidate=await vscode.workspace.openTextDocument(uri);
        if(candidate.getText().includes(rows.length+' rows, '+occurrences+' occurrences.')){report=candidate;assert.ok(!diagnostics.some(item=>item.code==='VALIDATION_UNAVAILABLE'));break;}}
      assert.ok(report,'Complete datacenter validation has a displayed diagnostic report');
      await vscode.window.showTextDocument(report);const text=report.getText(),actual=new Map();
      for(const line of text.split('\n'))if(line.startsWith('['))actual.set(line,(actual.get(line)||0)+1);
      assert.deepEqual(actual,expected,'Every failed finding is rendered with its full multiplicity');
      rendered.push({kind:'datacenter_complete_validation',uri:report.uri.toString(),text,native_page_count:walk.length,rows:rows.length,failed_findings:failed.length,totals:walk[0].result.totals,policy:walk[0].result.authority});checks.push('datacenter_validation_outcome');
    }
    await implementation.deactivate();for(const {client,pid} of clients){assert.equal(client.closed,true);assert.throws(()=>process.kill(pid,0),{code:'ESRCH'});}assert.deepEqual(await fs.readdir(fixture.scratch),[]);checks.push('cleanup');
  }catch(error){failure=error;}finally{
    MachineTree.prototype.getChildren = originalChildren;await implementation.deactivate();await fs.writeFile(process.env.MEMDEV_EXTENSION_REPORT,JSON.stringify({status:failure?'failed':'passed',checks,scenario:fixture.scenario,fixture,responses,rendered,calls,processes:clients.map(({client,pid})=>({pid,closed:client.closed})),vscode:vscode.version,error:failure?String(failure.stack):null,scope:'Configured architecture editor workflow; edited sample comment is a test action, not agent-generated implementation or measured placement'},null,2)+'\n');
  }
  if(failure)throw failure;
};
