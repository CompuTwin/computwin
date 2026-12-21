const assert = require('node:assert/strict');
const fs = require('node:fs/promises');
const path = require('node:path');
const vscode = require('vscode');

exports.run = async () => {
  const { nativeScenarios } = await import(require('node:url').pathToFileURL(path.join(__dirname, '../../integration/native-scenarios.mjs')));
  const checks = [], payloads = [], nativeCalls = [], clients = [];
  let extension, failure;
  const out = path.dirname(process.env.MEMDEV_EXTENSION_REPORT);
  const progress = event => require('node:fs').appendFileSync(path.join(out, 'progress.jsonl'), JSON.stringify({time:new Date().toISOString(), ...event})+'\n');
  try {
    extension = vscode.extensions.getExtension('racktwin.memdev');
    assert.ok(extension);
    const targets = await extension.activate();
    const machines = targets.sourcePublications.machines, originalConnect = machines.connect;
    machines.connect = async (...args) => {
      const client = await originalConnect(...args);
      clients.push({client, pid:client.pid});
      const call = client.call.bind(client);
      client.call = async (...parameters) => {
        const result = await call(...parameters);
        nativeCalls.push({tool:parameters[0], request:parameters[1], result});
        return result;
      };
      return client;
    };
    const folder = vscode.workspace.workspaceFolders[0];
    for (const [profile, file, expected] of [
      ['numa', 'fused_norm.py', nativeScenarios['dual-epyc-9654-nps4'].target],
      ['nvl72', 'cached_inference.py', nativeScenarios['gb200-nvl72-single-rack'].target],
      ['datacenter', 'rack_aggregation.py', nativeScenarios['datacenter-200mw'].target],
    ]) {
      progress({profile, operation:'resolve'});
      await vscode.commands.executeCommand('memdev.selectTarget', {workspaceUri:folder.uri.toString(), profile});
      await vscode.commands.executeCommand('memdev.resolveMachine', {workspaceUri:folder.uri.toString()});
      const uri = vscode.Uri.joinPath(folder.uri, file);
      const document = await vscode.workspace.openTextDocument(uri);
      await vscode.window.showTextDocument(document);
      const result = await vscode.lm.invokeTool('memdev_get_code_context', {input:{contract_version:1,source_uri:uri.toString()}});
      const response = JSON.parse(result.content[0].value);
      payloads.push(response);
      assert.equal(response.status, 'ok', JSON.stringify(response.error));
      assert.equal(response.context.profile, profile);
      assert.equal(response.context.file_context.role_bindings.target_role.state, 'resolved');
      assert.equal(response.context.file_context.role_bindings.target_role.entity.path, expected);
      assert.equal(response.context.coverage.runtime, 'not_observed');
      const resolution = nativeCalls.find(call=>call.tool==='computwin_resolve_machine' && call.result.snapshot.fingerprint===response.context.snapshot.fingerprint);
      assert.ok(resolution);
      // Compare wire data: strict native decoding uses null-prototype records,
      // while the language-model tool returns ordinary JSON objects.
      assert.deepEqual(response.context.snapshot, JSON.parse(JSON.stringify(resolution.result.snapshot)));
      assert.deepEqual(response.context.machine_source, JSON.parse(JSON.stringify(resolution.result.source)));
      checks.push(profile+'_actual_code_context');
      progress({profile, status:'passed'});
    }
  } catch (error) { failure = error; }
  finally {
    try {
      const implementation = await import(require('node:url').pathToFileURL(path.join(extension.extensionPath,'build/extension.js')));
      await implementation.deactivate();
      for (const owned of clients) {
        assert.equal(owned.client.closed, true);
        try { process.kill(owned.pid,0); assert.fail('Owned native process remained alive'); }
        catch (error) { assert.equal(error.code,'ESRCH'); }
      }
      checks.push('owned_cleanup');
    } catch (error) { failure ??= error; }
    await fs.writeFile(process.env.MEMDEV_EXTENSION_REPORT, JSON.stringify({status:failure?'failed':'passed', checks, payloads,nativeCalls,
      vscode:vscode.version,error:failure?{message:failure.message,stack:failure.stack}:null,
      scope:'Actual VS Code source bindings and native context for the three case-study profiles; no application Python imported by the extension'},null,2)+'\n');
  }
  if (failure) throw failure;
};
