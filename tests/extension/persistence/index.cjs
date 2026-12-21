const assert = require("node:assert/strict");
const fs = require("node:fs/promises");
const path = require("node:path");
const { pathToFileURL } = require("node:url");
const vscode = require("vscode");

exports.run = async () => {
  const checks = [], sessions = [], frames = [], clients = [], pickers = [];
  const phase = process.env.MEMDEV_M2_PERSISTENCE_PHASE;
  const extension = vscode.extensions.getExtension("racktwin.memdev");
  let implementation, targets, failure, restore = () => {};
  try {
    assert.ok(extension); assert.ok(["seed", "reopen"].includes(phase));
    implementation = await import(pathToFileURL(path.join(extension.extensionPath, "build/extension.js")));
    if (process.env.MEMDEV_M2_AUTO_ACTIVATION_PROBE === "1") {
      // Observe host-driven workspaceContains activation before the harness
      // requests activation. Never substitute a successful manual activation.
      for (let i = 0; i < 1000 && !extension.isActive; i++) await new Promise(done => setTimeout(done, 10));
      assert.equal(extension.isActive, true, "VS Code must activate the installed product from memdev.json");
      await fs.writeFile(process.env.MEMDEV_EXTENSION_REPORT + ".automatic-activation.json", JSON.stringify({
        status: "passed", phase, automaticManifestActivation: true, harnessActivateCalledBeforeAssertion: false,
        vscode: vscode.version, pid: process.pid,
      }, null, 2) + "\n");
    }
    targets = await extension.activate(); assert.ok(extension.isActive); checks.push("activation");
    const machines = targets.sourcePublications.machines, connect = machines.connect;
    machines.connect = async (options, callOptions) => {
      const client = await connect({ ...options, onWireFrame: frame => frames.push(frame) }, callOptions);
      assert.notEqual(client.capabilities.features.test_fixture, true);
      clients.push({ client, get pid() { return client.pid; } }); return client;
    };
    restore = () => { machines.connect = connect; };
    const folders = vscode.workspace.workspaceFolders; assert.equal(folders.length, 2);
    const profiles = ["secondary", "primary"];
    await targets.settled();
    if (phase === "seed") {
      const pickerProbe = process.env.MEMDEV_M2_PICKER_PROBE === "1";
      if (pickerProbe) {
        // Each extension receives its own vscode API object. Observe the
        // product's real API instance; never supply a picker result ourselves.
        const productWindow = targets.vscode.window;
        const show = productWindow.showQuickPick, previousRestore = restore;
        productWindow.showQuickPick = async function(items, options, token) {
          const entry = { title: options.title, labels: items.map(item => item.label) }; pickers.push(entry);
          const result = await show.call(this, items, options, token); entry.result = result?.label ?? null; return result;
        };
        restore = () => { productWindow.showQuickPick = show; previousRestore(); };
        const waitPicker = async count => {
          for (let i = 0; i < 300; i++) {
            if (pickers.length === count) { await new Promise(done => setTimeout(done, 100)); return; }
            await new Promise(done => setTimeout(done, 10));
          }
          assert.fail("Actual target picker did not open");
        };
        const commands = await vscode.commands.getCommands(true);
        for (const command of ["workbench.action.acceptSelectedQuickOpenItem", "workbench.action.quickOpenSelectNext", "workbench.action.closeQuickOpen"]) assert.ok(commands.includes(command));
        const select = vscode.commands.executeCommand("memdev.selectTarget");
        await waitPicker(1); assert.deepEqual(pickers[0].labels, ["alpha", "beta"]);
        await vscode.commands.executeCommand("workbench.action.acceptSelectedQuickOpenItem");
        await waitPicker(2); assert.deepEqual(pickers[1].labels, ["primary", "secondary", "dependencies"]);
        await vscode.commands.executeCommand("workbench.action.quickOpenSelectNext");
        await vscode.commands.executeCommand("workbench.action.acceptSelectedQuickOpenItem");
        const selected = await select; assert.equal(selected.profile, "secondary"); assert.equal(selected.folderUri, folders[0].uri.toString());
        assert.equal(pickers[0].result, "alpha"); assert.equal(pickers[1].result, "secondary"); checks.push("picker_selection");
      }
      for (let i = pickerProbe ? 1 : 0; i < folders.length; i++) {
        const selected = await vscode.commands.executeCommand("memdev.selectTarget", { workspaceUri: folders[i].uri.toString(), profile: profiles[i] });
        assert.equal(selected.profile, profiles[i]);
      }
      if (pickerProbe) {
        const before = targets.states().map(state => state.profile);
        const cancelledRoot = vscode.commands.executeCommand("memdev.selectTarget");
        for (let i = 0; i < 300 && pickers.length < 3; i++) await new Promise(done => setTimeout(done, 10));
        assert.equal(pickers.length, 3); await new Promise(done => setTimeout(done, 100));
        await vscode.commands.executeCommand("workbench.action.closeQuickOpen"); assert.equal(await cancelledRoot, undefined);
        assert.deepEqual(targets.states().map(state => state.profile), before); assert.equal(pickers[2].result, null);
        const cancelledProfile = vscode.commands.executeCommand("memdev.selectTarget");
        for (let i = 0; i < 300 && pickers.length < 4; i++) await new Promise(done => setTimeout(done, 10));
        assert.equal(pickers.length, 4); await new Promise(done => setTimeout(done, 100));
        await vscode.commands.executeCommand("workbench.action.acceptSelectedQuickOpenItem");
        for (let i = 0; i < 300 && pickers.length < 5; i++) await new Promise(done => setTimeout(done, 10));
        assert.equal(pickers.length, 5); await new Promise(done => setTimeout(done, 100));
        await vscode.commands.executeCommand("workbench.action.closeQuickOpen"); assert.equal(await cancelledProfile, undefined);
        assert.deepEqual(targets.states().map(state => state.profile), before); assert.equal(pickers[4].result, null); checks.push("picker_cancel");
      }
      checks.push("seed_selections");
    } else {
      // No selection command is allowed before these assertions. Defaults for
      // both fixtures are primary, so alpha proves persisted non-default state.
      assert.deepEqual(targets.states().map(state => state.profile), profiles);
      assert.ok(targets.states().every(state => state.status === "selected"));
      checks.push("restored_selections");
    }
    assert.deepEqual(targets.states().map(state => state.profile), profiles);
    const previous = phase === "reopen" ? JSON.parse(await fs.readFile(process.env.MEMDEV_PERSISTENCE_SEED_REPORT)) : undefined;
    for (let i = 0; i < folders.length; i++) {
      const folder = folders[i], resolved = await vscode.commands.executeCommand("memdev.resolveMachine", { workspaceUri: folder.uri.toString() });
      assert.equal(resolved.machine.status, "ok");
      const cancellation = new vscode.CancellationTokenSource();
      let invoked;
      try {
        invoked = await vscode.lm.invokeTool("memdev_get_code_context", { input: { contract_version: 1, source_uri: vscode.Uri.joinPath(folder.uri, "source.c").toString(), profile: profiles[i] } }, cancellation.token);
      } finally { cancellation.dispose(); }
      const result = JSON.parse(invoked.content.map(part => part.value).join("")); assert.equal(result.status, "ok");
      assert.equal(result.context.snapshot.session_id, resolved.machine.snapshot.session_id);
      const session = { folder: folder.uri.toString(), profile: profiles[i], snapshot: resolved.machine.snapshot };
      if (previous) {
        assert.equal(session.folder, previous.sessions[i].folder); assert.equal(session.profile, previous.sessions[i].profile);
        assert.equal(session.snapshot.fingerprint, previous.sessions[i].snapshot.fingerprint);
        assert.notEqual(session.snapshot.session_id, previous.sessions[i].snapshot.session_id);
      }
      sessions.push(session);
    }
    assert.notEqual(sessions[0].snapshot.session_id, sessions[1].snapshot.session_id);
    checks.push("independent_roots", "ai_context");
    if (previous) checks.push("fresh_sessions_stable_fingerprints");
    await implementation.deactivate();
    for (const { client, pid } of clients) { assert.equal(client.closed, true); assert.ok(pid > 0); assert.throws(() => process.kill(pid, 0), { code: "ESRCH" }); }
    for (const folder of folders) assert.deepEqual(await fs.readdir(path.join(folder.uri.fsPath, "scratch")), []);
    checks.push("cleanup");
  } catch (error) { failure = error; }
  finally {
    restore(); await implementation?.deactivate();
    await fs.writeFile(process.env.MEMDEV_EXTENSION_REPORT + ".wire.jsonl", frames.map(frame => JSON.stringify(frame)).join("\n") + "\n");
    await fs.writeFile(process.env.MEMDEV_EXTENSION_REPORT, JSON.stringify({ status: failure ? "failed" : "passed", phase, checks, sessions, pickers, vscode: vscode.version,
      extensionPath: extension?.extensionPath, processes: clients.map(({ client, pid }) => ({ pid, closed: client.closed })), error: failure ? String(failure.stack) : null }, null, 2) + "\n");
  }
  if (failure) throw failure;
};
