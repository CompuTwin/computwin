const assert = require("node:assert/strict");
const fs = require("node:fs/promises");
const path = require("node:path");
const { pathToFileURL } = require("node:url");
const crypto = require("node:crypto");
const vscode = require("vscode");
const sha = text => "sha256:" + crypto.createHash("sha256").update(text).digest("hex");
exports.run = async () => {
  const extension = vscode.extensions.getExtension("racktwin.memdev"); assert.ok(extension);
  const root = process.env.MEMDEV_TEST_ROOT ?? path.resolve(extension.extensionPath, "../.."), checks = [], calls = [], frames = [], clients = [], responses = [], rendered = [], readonlyReports = [];
  const { validateContract } = await import(pathToFileURL(path.join(root, "packages/contracts/build/index.js")));
  const implementation = await import(pathToFileURL(path.join(extension.extensionPath, "build/extension.js")));
  let restoreConnect = () => {}; let nextOwner = 0, delayRead, releaseDelayed;
  const instrument = originalConnect => async (options, callOptions) => {
    const owner = ++nextOwner;
    const client = await originalConnect({ ...options, onWireFrame: frame => frames.push({ owner, ...frame }) }, callOptions);
    assert.notEqual(client.capabilities.features.test_fixture, true); assert.equal(client.capabilities.features.native_system_model, true);
    clients.push({ client, get pid() { return client.pid; }, owner, cwd: options.cwd });
    const originalCall = client.call.bind(client);
    client.call = async (tool, request, opts) => { const result = await originalCall(tool, request, opts); calls.push({ pid: client.pid, tool, request, result }); await delayRead?.(tool, request, result); return result; };
    return client;
  };
  let failure;
  try {
    if (process.env.MEMDEV_M2_READONLY_PROBE === "1") assert.equal(process.env.MEMDEV_M2_UI_PROBE, "1", "Read-only probe requires real report UI");
    const targets = await extension.activate(); assert.ok(extension.isActive); checks.push("activation");
    // Instrument the already assembled owner's actual factory. Activation
    // captures its factory before test instrumentation can patch a static API.
    const machines = targets.sourcePublications.machines; assert.ok(machines && typeof machines.connect === "function");
    const originalConnect = machines.connect; machines.connect = instrument(originalConnect);
    restoreConnect = () => { machines.connect = originalConnect; };
    const tool = vscode.lm.tools.find(tool => tool.name === "memdev_get_code_context"); assert.ok(tool); checks.push("tool_discovery");
    const [alpha, beta] = vscode.workspace.workspaceFolders; assert.ok(alpha && beta);
    const wait = async predicate => { for (let i = 0; i < 300; i++) { if (await predicate()) return; await new Promise(done => setTimeout(done, 10)); } assert.fail("Editor state did not settle: " + JSON.stringify({ states: targets.states(), diagnostics: vscode.languages.getDiagnostics().map(([uri, rows]) => ({ uri: uri.toString(), messages: rows.map(row => row.message) })) })); };
    const checkReadonly = async (document, kind) => {
      if (process.env.MEMDEV_M2_READONLY_PROBE !== "1") return;
      assert.equal(vscode.window.activeTextEditor?.document, document);
      const editor = vscode.window.activeTextEditor, beforeText = document.getText();
      assert.ok(beforeText.includes(initial[0].machine.snapshot.fingerprint));
      const editAcknowledged = await editor.edit(edit => edit.insert(document.positionAt(0), "READONLY-PROBE"));
      const afterEdit = document.getText();
      await vscode.commands.executeCommand("workbench.action.focusActiveEditorGroup");
      await vscode.commands.executeCommand("type", { text: "READONLY-PROBE" });
      const afterTyping = document.getText();
      readonlyReports.push({ uri: document.uri.toString(), kind, beforeHash: sha(beforeText), afterEditHash: sha(afterEdit), afterHash: sha(afterTyping), editAcknowledged, typingAttempted: true,
        failureText: beforeText === afterTyping && beforeText === afterEdit ? undefined : { beforeText, afterEdit, afterTyping } });
      assert.equal(afterEdit, beforeText, document.uri.toString());
      assert.equal(afterTyping, beforeText, document.uri.toString());
      assert.equal(document.isDirty, false);
    };
    const resolve = folder => vscode.commands.executeCommand("memdev.resolveMachine", { workspaceUri: folder.uri.toString() });
    for (const [folder, profile] of [[alpha, "primary"], [beta, "secondary"]]) await vscode.commands.executeCommand("memdev.selectTarget", { workspaceUri: folder.uri.toString(), profile });
    const initial = await Promise.all([resolve(alpha), resolve(beta)]);
    assert.notEqual(initial[0].machine.snapshot.session_id, initial[1].machine.snapshot.session_id);
    async function invoke(folder, input = {}, token) {
      const result = await vscode.lm.invokeTool("memdev_get_code_context", { input: { contract_version: 1, source_uri: vscode.Uri.joinPath(folder.uri, "source.c").toString(), ...input } }, token);
      assert.equal(result.content.length, 1); const response = JSON.parse(result.content[0].value);
      validateContract("https://computwin.invalid/contracts/memdev/v1/code-context.response.schema.json", response); responses.push(response); return response;
    }
    async function currentContext(folder) {
      let result;
      await wait(async () => {
        result = await invoke(folder);
        const current = machines.current(folder.uri.toString());
        return result.status === "ok" && current
          && result.context.snapshot.fingerprint === current.machine.snapshot.fingerprint
          && result.context.profile === targets.states().find(state => state.folderUri === folder.uri.toString())?.profile;
      });
      return result;
    }
    for (const [folder, profile, first] of [[alpha, "primary", initial[0]], [beta, "secondary", initial[1]]]) {
      const context = (await invoke(folder)).context; assert.ok(context); assert.equal(context.profile, profile);
      assert.equal(context.snapshot.fingerprint, first.machine.snapshot.fingerprint);
      assert.equal(context.file_context.role_bindings.target_role.entity.path, folder.name + "/host");
      assert.equal(context.coverage.runtime, "not_observed"); assert.equal(context.extraction.state, "unavailable");
    }
    checks.push("independent_roots");
    if (process.env.MEMDEV_M2_UI_PROBE === "1") {
      const commands = await vscode.commands.getCommands(true);
      for (const name of ["memdev.hardware.focus", "list.focusFirst", "list.expand", "list.focusDown", "list.select"]) assert.ok(commands.includes(name), name);
      const command = async name => { await vscode.commands.executeCommand(name); await new Promise(done => setTimeout(done, 100)); };
      await command("memdev.hardware.focus"); await command("list.focusFirst"); await command("list.expand");
      await command("list.focusDown"); await command("list.expand");
      await wait(() => calls.some(call => call.tool === "computwin_list_components" && call.request.kinds?.includes("device")));
      await command("list.focusDown"); await command("list.select");
      await wait(() => vscode.window.activeTextEditor?.document.uri.scheme === "memdev-machine");
      const detail = vscode.window.activeTextEditor.document;
      await wait(() => detail.getText().includes(initial[0].machine.snapshot.fingerprint));
      assert.match(detail.getText(), /alpha\/host/); assert.match(detail.getText(), /Runtime: not_observed/);
      assert.ok(detail.getText().includes(initial[0].machine.snapshot.fingerprint));
      rendered.push({ kind: "device", uri: detail.uri.toString(), text: detail.getText() });
      await checkReadonly(detail, "device");
      await vscode.commands.executeCommand("memdev.openMachineRelations", detail.uri);
      await wait(() => vscode.window.activeTextEditor?.document.uri.scheme === "memdev-relations");
      const relation = vscode.window.activeTextEditor.document;
      await wait(() => relation.getText().includes(initial[0].machine.snapshot.fingerprint));
      assert.match(relation.getText(), /CompuTwin/);
      rendered.push({ kind: "relations", uri: relation.uri.toString(), text: relation.getText() });
      await checkReadonly(relation, "relations");
      await vscode.window.showTextDocument(detail);
      const opening = vscode.commands.executeCommand("memdev.openMachineSource", detail.uri);
      await new Promise(done => setTimeout(done, 150));
      await vscode.commands.executeCommand("workbench.action.acceptSelectedQuickOpenItem");
      const sourceUri = await opening;
      assert.ok(sourceUri, "native evidence source opens");
      const refs = calls.filter(call => call.tool === "computwin_inspect_component" && call.result.status === "ok").flatMap(call => call.result.detail.source_refs);
      const opened = refs.find(ref => ref.uri === sourceUri.toString());
      assert.ok(opened, "opened source is cited by native evidence");
      if (opened.selector.collection.startsWith("term.")) {
        assert.equal(vscode.window.tabGroups.activeTabGroup.activeTab?.input?.uri?.toString(), sourceUri.toString());
        assert.equal(sha(await fs.readFile(sourceUri.fsPath)), opened.sha256);
      } else assert.equal(sha(vscode.window.activeTextEditor.document.getText()), opened.sha256);
      await command("memdev.hardware.focus"); await command("list.focusFirst"); await command("list.collapse"); await command("list.expand");
      await command("list.focusDown"); await command("list.collapse");
      await command("list.focusDown"); await command("list.focusDown"); await command("list.expand");
      await wait(() => calls.some(call => call.tool === "computwin_list_components" && call.request.kinds?.includes("internal_component")));
      await command("list.focusDown"); await command("list.select");
      await wait(() => vscode.window.activeTextEditor?.document.uri.scheme === "memdev-machine"
        && vscode.window.activeTextEditor.document.getText().includes('"internal_component"'));
      await command("memdev.hardware.focus");
      for (let i = 0; i < 8; i++) await command("list.focusDown");
      await command("list.select");
      await wait(() => vscode.window.activeTextEditor?.document.getText().includes('hardware/memory_a'));
      const memory = vscode.window.activeTextEditor.document;
      assert.match(memory.getText(), /"capacity_bytes": unknown \(not_modeled\)/); assert.match(memory.getText(), /memory/);
      rendered.push({ kind: "internal_memory", uri: memory.uri.toString(), text: memory.getText() });
      await checkReadonly(memory, "internal_memory");
      if (process.env.MEMDEV_M2_READONLY_PROBE === "1") assert.equal(readonlyReports.length, 3);
      checks.push("hardware_ui_probe");
    }
    const source = await vscode.workspace.openTextDocument(vscode.Uri.joinPath(alpha.uri, "source.c")); await vscode.window.showTextDocument(source);
    const before = await invoke(alpha);
    const edit = new vscode.WorkspaceEdit(); edit.insert(source.uri, source.positionAt(source.getText().length), "// unsaved editor revision\n"); assert.equal(await vscode.workspace.applyEdit(edit), true);
    const changed = await invoke(alpha); assert.equal(changed.status, "ok"); assert.equal(changed.context.source.buffer_origin, "editor");
    assert.equal(changed.context.source.document_version, source.version); assert.equal(changed.context.source.sha256, sha(source.getText()));
    assert.notEqual(changed.context.source.sha256, before.context.source.sha256); checks.push("unsaved_code");
    if (process.env.MEMDEV_M2_UI_PROBE === "1") {
      await targets.diagnostics.settled();
      let enter; const entered = new Promise(done => { enter = done; });
      const gate = new Promise(done => { releaseDelayed = done; });
      delayRead = async (tool, request) => {
        if (tool === "computwin_inspect_component" && request.entity?.path === "alpha/host") {
          delayRead = undefined; enter(); await gate;
        }
      };
      const obsolete = invoke(alpha); await entered;
      const newerEdit = new vscode.WorkspaceEdit(); newerEdit.insert(source.uri, source.positionAt(source.getText().length), "// newest request wins\n");
      assert.equal(await vscode.workspace.applyEdit(newerEdit), true);
      const latest = await invoke(alpha); assert.equal(latest.status, "ok"); assert.equal(latest.context.source.sha256, sha(source.getText()));
      releaseDelayed(); const old = await obsolete; assert.equal(old.status, "error"); assert.equal(old.context, undefined);
      assert.ok(["CANCELLED", "SOURCE_CHANGED", "STALE_SNAPSHOT"].includes(old.error.code));
      checks.push("delayed_reply");
    }
    const wrong = await invoke(alpha, { expected_source_sha256: before.context.source.sha256 }); assert.equal(wrong.status, "error"); assert.equal(wrong.error.code, "SOURCE_CHANGED"); checks.push("expected_revision");
    const cancellation = new vscode.CancellationTokenSource(); cancellation.cancel();
    try { const cancelled = await invoke(alpha, {}, cancellation.token); assert.equal(cancelled.status, "error"); assert.equal(cancelled.error.code, "CANCELLED"); }
    catch (error) { assert.match(String(error), /cancel/i); } finally { cancellation.dispose(); }
    checks.push("cancelled");
    const settingsUri = vscode.Uri.joinPath(alpha.uri, "memdev.json");
    const manifest = JSON.parse(await fs.readFile(settingsUri.fsPath));
    const modelUri = vscode.Uri.joinPath(alpha.uri, manifest.profiles.primary.machine);
    const sqlite = path.basename(modelUri.fsPath) === "model.sqlite";
    const { nativeModelSeal } = await import(pathToFileURL(path.join(root, "tests/integration/native-model.mjs")));
    const sealPath = nativeModelSeal(modelUri.fsPath);
    const machine = await vscode.workspace.openTextDocument(sqlite ? vscode.Uri.file(sealPath) : modelUri);
    const machineEdit = new vscode.WorkspaceEdit(); machineEdit.insert(machine.uri, machine.positionAt(machine.getText().length), "\n"); assert.equal(await vscode.workspace.applyEdit(machineEdit), true);
    await wait(() => targets.states().some(state => state.folderUri === alpha.uri.toString() && state.status === "unapplied"));
    assert.equal((await invoke(alpha)).status, "error"); assert.equal((await invoke(beta)).status, "ok"); checks.push("unapplied_machine");
    const sealValue = JSON.parse(await fs.readFile(sealPath));
    const expectedHash = sqlite ? sha(await fs.readFile(modelUri.fsPath)) : sha(machine.getText());
    if (!sqlite) await fs.writeFile(sealPath, JSON.stringify({ ...sealValue, sha256: expectedHash.slice(7) }));
    assert.equal(await machine.save(), true);
    await wait(() => targets.states().some(state => state.folderUri === alpha.uri.toString() && state.status === "selected" && state.message.startsWith("Resolved")));
    let refreshed;
    await wait(async () => { refreshed = await invoke(alpha); return refreshed.status === "ok" && refreshed.context.machine_source.sha256 === expectedHash; });
    assert.notEqual(refreshed.context.snapshot.fingerprint, initial[0].machine.snapshot.fingerprint);
    checks.push("saved_refresh");
    // Re-seal incompatible model bytes so refusal proves format admission.
    const currentModel = await fs.readFile(modelUri.fsPath), currentSeal = await fs.readFile(sealPath);
    const rejectedModels = sqlite ? [60, 68].map(offset => {
      assert.equal(currentModel.subarray(0, 16).toString(), "SQLite format 3\0");
      const value = Buffer.from(currentModel);
      // SQLite header user_version (60) and application_id (68).
      value.writeUInt32BE(offset === 60 ? 2 : 0, offset);
      assert.notDeepEqual(value, currentModel);
      return value;
    }) : [["format", "computwin.system-model.v2"], ["fabric.format", "computwin.fabric-def.v2"]].map(([field, other]) => {
      const value = JSON.parse(currentModel);
      if (field === "format") value.format = other;
      else value.fabric.format = other;
      return Buffer.from(JSON.stringify(value) + "\n");
    });
    for (const rejectedModel of rejectedModels) {
      const firstCall = calls.length;
      await fs.writeFile(sealPath, JSON.stringify({ ...JSON.parse(currentSeal), sha256: sha(rejectedModel).slice(7) }));
      await fs.writeFile(modelUri.fsPath, rejectedModel);
      await wait(() => machines.state(alpha.uri.toString())?.status === "error");
      assert.deepEqual(await fs.readFile(modelUri.fsPath), rejectedModel);
      assert.equal(JSON.parse(await fs.readFile(sealPath)).sha256, sha(rejectedModel).slice(7));
      await assert.rejects(resolve(alpha), /DECODE_FAILED/);
      assert.equal(machines.current(alpha.uri.toString()), undefined);
      const rejected = await invoke(alpha); assert.equal(rejected.status, "error"); assert.equal(rejected.context, undefined);
      assert.equal((await invoke(beta)).status, "ok");
      assert.ok(calls.slice(firstCall).some(call => call.tool === "computwin_resolve_machine" && call.result.status === "error" && call.result.error.code === "DECODE_FAILED"));
      await fs.writeFile(sealPath, currentSeal);
      await fs.writeFile(modelUri.fsPath, currentModel);
      await wait(() => machines.state(alpha.uri.toString())?.status === "resolved");
      assert.equal((await currentContext(alpha)).status, "ok");
    }
    checks.push("unsupported_model_format");
    if (process.env.MEMDEV_M2_UI_PROBE === "1") {
      await vscode.commands.executeCommand("memdev.selectTarget", { workspaceUri: alpha.uri.toString(), profile: "secondary" });
      await wait(() => machines.state(alpha.uri.toString())?.status === "resolved");
      const switched = await currentContext(alpha); assert.equal(switched.status, "ok"); assert.equal(switched.context.profile, "secondary");
      assert.equal(switched.context.file_context.role_bindings.target_role.entity.path, "alphaAlt/host");
      assert.notEqual(switched.context.machine_source.uri, initial[0].machine.source.uri);
      assert.equal((await invoke(beta)).context.profile, "secondary");
      if (rendered[0]) assert.match((await vscode.workspace.openTextDocument(vscode.Uri.parse(rendered[0].uri))).getText(), /Unavailable/);
      await vscode.commands.executeCommand("memdev.selectTarget", { workspaceUri: alpha.uri.toString(), profile: "primary" });
      await wait(() => machines.state(alpha.uri.toString())?.status === "resolved"); checks.push("profile_switch");
      await fs.writeFile(modelUri.fsPath, "{invalid model\n");
      await wait(() => machines.state(alpha.uri.toString())?.status === "error");
      assert.equal((await invoke(alpha)).status, "error"); assert.equal((await invoke(beta)).status, "ok");
      assert.ok(calls.some(call => call.tool === "computwin_resolve_machine" && call.result.status === "error"));
      await fs.writeFile(modelUri.fsPath, currentModel);
      await wait(() => machines.state(alpha.uri.toString())?.status === "resolved"); checks.push("invalid_model");
      const settings = vscode.workspace.getConfiguration("memdev.computwin", alpha.uri), executable = settings.get("executable");
      await settings.update("executable", path.join(alpha.uri.fsPath, "absent-computwin"), vscode.ConfigurationTarget.WorkspaceFolder);
      await wait(() => machines.state(alpha.uri.toString())?.status === "error");
      assert.equal((await invoke(alpha)).status, "error"); assert.equal((await invoke(beta)).status, "ok");
      await settings.update("executable", executable, vscode.ConfigurationTarget.WorkspaceFolder);
      await wait(() => machines.state(alpha.uri.toString())?.status === "resolved"); checks.push("missing_binary");
      const beforeRestart = await currentContext(alpha), owned = clients.findLast(entry => entry.cwd === alpha.uri.fsPath && !entry.client.closed);
      assert.ok(owned); process.kill(owned.pid, "SIGKILL");
      await wait(() => owned.client.closed); assert.equal((await invoke(alpha)).status, "error");
      await resolve(alpha); const restarted = await currentContext(alpha); assert.equal(restarted.status, "ok");
      assert.notEqual(restarted.context.snapshot.session_id, beforeRestart.context.snapshot.session_id);
      assert.equal((await invoke(beta)).status, "ok"); checks.push("restart");
    }
    if (process.env.MEMDEV_M2_UI_PROBE === "1") {
      const manifest = await vscode.workspace.openTextDocument(vscode.Uri.joinPath(alpha.uri, "memdev.json")), savedManifest = manifest.getText();
      const value = JSON.parse(savedManifest); value.bindings[0].intent.memory_role = "absent-memory";
      const edit = new vscode.WorkspaceEdit(); edit.replace(manifest.uri, new vscode.Range(manifest.positionAt(0), manifest.positionAt(savedManifest.length)), JSON.stringify(value));
      assert.equal(await vscode.workspace.applyEdit(edit), true); assert.equal(await manifest.save(), true);
      await wait(() => machines.state(alpha.uri.toString())?.status === "resolved");
      await targets.diagnostics.settled();
      await wait(() => vscode.languages.getDiagnostics().some(([, diagnostics]) => diagnostics.some(diagnostic => /absent-memory/.test(diagnostic.message))));
      const [problemUri] = vscode.languages.getDiagnostics().find(([, diagnostics]) => diagnostics.some(diagnostic => /absent-memory/.test(diagnostic.message)));
      const problemReport = await vscode.workspace.openTextDocument(problemUri); await vscode.window.showTextDocument(problemReport);
      assert.match(problemReport.getText(), /absent-memory/);
      const problems = vscode.languages.getDiagnostics().flatMap(([uri, diagnostics]) => diagnostics.map(diagnostic => ({ uri: uri.toString(), message: diagnostic.message, code: diagnostic.code })));
      assert.ok(problems.some(problem => /absent-memory/.test(problem.message))); rendered.push({ kind: "diagnostics", uri: problemReport.uri.toString(), text: problemReport.getText(), problems });
      const repair = new vscode.WorkspaceEdit(); repair.replace(manifest.uri, new vscode.Range(manifest.positionAt(0), manifest.positionAt(manifest.getText().length)), savedManifest);
      assert.equal(await vscode.workspace.applyEdit(repair), true); assert.equal(await manifest.save(), true);
      await wait(() => machines.state(alpha.uri.toString())?.status === "resolved");
      await wait(() => !vscode.languages.getDiagnostics().some(([, diagnostics]) => diagnostics.some(diagnostic => /absent-memory/.test(diagnostic.message)))); checks.push("diagnostics");
      await vscode.commands.executeCommand("memdev.selectTarget", { workspaceUri: alpha.uri.toString(), profile: "dependencies" });
      await wait(() => machines.state(alpha.uri.toString())?.status === "resolved");
      const initialImports = await currentContext(alpha); assert.equal(initialImports.status, "ok");
      const owned = clients.findLast(entry => entry.cwd === alpha.uri.fsPath && !entry.client.closed); assert.ok(owned);
      const dependencies = calls.filter(call => call.pid === owned.pid && call.tool === "computwin_list_dependencies" && call.request.snapshot.fingerprint === initialImports.context.snapshot.fingerprint).flatMap(call => call.result.items ?? []);
      const dependencyManifest = JSON.parse(await fs.readFile(path.join(alpha.uri.fsPath, "memdev.json")));
      const modelPath = path.join(alpha.uri.fsPath, dependencyManifest.profiles.dependencies.machine);
      const helperPath = nativeModelSeal(modelPath);
      const watched = dependencies.filter(item => item.kind === "file").map(item => vscode.Uri.parse(item.uri).fsPath);
      assert.deepEqual([...new Set(watched)].sort(), [modelPath, helperPath].sort(), "exact sealed-model dependency set");
      const bytes = await fs.readFile(helperPath);
      await fs.appendFile(helperPath, "\n");
      await wait(() => { const current = machines.current(alpha.uri.toString()); return current && current.machine.snapshot.fingerprint !== initialImports.context.snapshot.fingerprint; });
      const helperChanged = await currentContext(alpha); assert.equal(helperChanged.status, "ok");
      assert.notEqual(helperChanged.context.snapshot.fingerprint, initialImports.context.snapshot.fingerprint);
      await fs.unlink(helperPath);
      await wait(() => machines.state(alpha.uri.toString())?.status === "error");
      assert.equal((await invoke(alpha)).status, "error"); assert.equal((await invoke(beta)).status, "ok");
      await fs.writeFile(helperPath, bytes);
      await wait(() => machines.state(alpha.uri.toString())?.status === "resolved");
      assert.equal((await currentContext(alpha)).status, "ok");
      const modelBytes = await fs.readFile(modelPath);
      await fs.unlink(modelPath);
      await wait(() => targets.states().some(state => state.folderUri === alpha.uri.toString() && state.status === "error"));
      assert.equal(machines.current(alpha.uri.toString()), undefined);
      assert.equal((await invoke(alpha)).status, "error"); assert.equal((await invoke(beta)).status, "ok");
      await fs.writeFile(modelPath, modelBytes);
      await wait(() => machines.state(alpha.uri.toString())?.status === "resolved");
      assert.equal((await currentContext(alpha)).status, "ok"); assert.equal((await invoke(beta)).status, "ok"); checks.push("dependencies");
    }
    await source.save(); await implementation.deactivate();
    for (const { client, pid } of clients) { assert.equal(client.closed, true); assert.throws(() => process.kill(pid, 0), { code: "ESRCH" }); }
    for (const folder of [alpha, beta]) assert.deepEqual(await fs.readdir(path.join(folder.uri.fsPath, "scratch")), []);
    checks.push("cleanup");
  } catch (error) { failure = error; }
  finally {
    releaseDelayed?.(); restoreConnect(); await extension.exports.sourcePublications.machines.close();
    await implementation.deactivate();
    await fs.writeFile(path.join(path.dirname(process.env.MEMDEV_EXTENSION_REPORT), "wire.jsonl"), frames.map(frame => JSON.stringify(frame)).join("\n") + "\n");
    await fs.writeFile(process.env.MEMDEV_EXTENSION_REPORT, JSON.stringify({ status: failure ? "failed" : "passed", checks, calls, responses, rendered, readonlyReports, vscode: vscode.version, node: process.version,
      processes: clients.map(({ client, pid, owner }) => ({ pid, owner, closed: client.closed })), error: failure ? String(failure.stack) : null,
      scope: "Actual VS Code registration/invocation with production native state; configured architecture, no language parser or measured placement." }, null, 2) + "\n");
  }
  if (failure) throw failure;
};
