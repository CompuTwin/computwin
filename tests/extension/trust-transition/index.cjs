const assert = require("node:assert/strict");
const fs = require("node:fs/promises");
const path = require("node:path");
const { pathToFileURL } = require("node:url");
const { execFileSync } = require("node:child_process");
const vscode = require("vscode");

exports.run = async () => {
  const checks = [], clients = [], responses = [], frames = [];
  const report = process.env.MEMDEV_EXTENSION_REPORT, beforePath = report + ".before.json";
  const revoke = process.env.MEMDEV_M2_TRUST_REVOKE === "1";
  let failure, implementation, restore = () => {}, eventObserved = false, before, trusted;
  const wait = async predicate => { for (let i = 0; i < 3000; i++) { if (await predicate()) return; await new Promise(done => setTimeout(done, 10)); } assert.fail("Trust transition did not settle"); };
  const gone = pid => { try { process.kill(pid, 0); return false; } catch (error) { if (error.code !== "ESRCH") throw error; return true; } };
  const workspaceChildren = folders => execFileSync("/bin/ps", ["-axo", "command"], { encoding: "utf8" }).split("\n")
    .map(line => line.trimStart())
    .filter(command => command.startsWith(process.env.COMPUTWIN_BINARY + " target session ") && folders.some(folder => command.includes(folder)));
  const finishRevocation = async () => {
    assert.equal(trusted.isTrusted, true); assert.ok(trusted.processes.length > 0);
    checks.splice(0, checks.length, ...trusted.checks);
    await wait(() => !vscode.workspace.isTrusted); checks.push("trust_revoked");
    await wait(() => !vscode.extensions.getExtension("racktwin.memdev") && !vscode.lm.tools.some(tool => tool.name === "memdev_get_code_context"));
    checks.push("disabled_after_revocation");
    await wait(() => trusted.processes.every(entry => gone(entry.pid)));
    const processes = workspaceChildren(before.folders);
    assert.deepEqual(processes, []);
    for (const folder of vscode.workspace.workspaceFolders) assert.deepEqual(await fs.readdir(path.join(folder.uri.fsPath, "scratch")), []);
    checks.push("cleanup");
  };
  try {
    try { before = JSON.parse(await fs.readFile(beforePath)); } catch (error) { if (error.code !== "ENOENT") throw error; }
    if (revoke) try { trusted = JSON.parse(await fs.readFile(report + ".trusted.json")); } catch (error) { if (error.code !== "ENOENT") throw error; }
    if (trusted) {
      // Revocation may restart the extension host. Resume from real host
      // receipts, without regranting trust or creating replacement sessions.
      await finishRevocation();
    } else {
    if (!before) {
      assert.equal(vscode.workspace.isTrusted, false);
      assert.equal(vscode.extensions.getExtension("racktwin.memdev"), undefined);
      assert.equal(vscode.lm.tools.some(tool => tool.name === "memdev_get_code_context"), false);
      const folders = vscode.workspace.workspaceFolders.map(folder => folder.uri.fsPath);
      const processes = workspaceChildren(folders);
      assert.deepEqual(processes, []);
      before = { isTrusted: false, pid: process.pid, folders, nativeProcesses: processes, productExcluded: true, toolExcluded: true };
      await fs.writeFile(beforePath, JSON.stringify(before, null, 2) + "\n");
      const listener = vscode.workspace.onDidGrantWorkspaceTrust(() => { eventObserved = true; });
      try {
        await vscode.commands.executeCommand("workbench.trust.manage");
        await fs.writeFile(report + ".ready.json", JSON.stringify({ phase: "awaiting_normal_trust_button", beforePath }) + "\n");
        await wait(() => vscode.workspace.isTrusted);
      } finally { listener.dispose(); }
    }
    assert.equal(before.isTrusted, false); checks.push("restricted_before");
    assert.equal(vscode.workspace.isTrusted, true); checks.push("trust_granted");
    await wait(() => !!vscode.extensions.getExtension("racktwin.memdev"));
    const extension = vscode.extensions.getExtension("racktwin.memdev");
    implementation = await import(pathToFileURL(path.join(extension.extensionPath, "build/extension.js")));
    const targets = await extension.activate(); assert.ok(extension.isActive);
    // Trust enablement and tool metadata propagate through separate host IPC
    // updates. Activation alone does not prove tool discovery has settled.
    await wait(() => vscode.lm.tools.some(tool => tool.name === "memdev_get_code_context")); checks.push("activation_after");
    const machines = targets.sourcePublications.machines, connect = machines.connect;
    machines.connect = async (options, callOptions) => {
      const client = await connect({ ...options, onWireFrame: frame => frames.push(frame) }, callOptions);
      assert.notEqual(client.capabilities.features.test_fixture, true); clients.push({ client, get pid() { return client.pid; } }); return client;
    };
    restore = () => { machines.connect = connect; };
    const folder = vscode.workspace.workspaceFolders[0];
    await vscode.commands.executeCommand("memdev.selectTarget", { workspaceUri: folder.uri.toString(), profile: "primary" });
    const resolved = await vscode.commands.executeCommand("memdev.resolveMachine", { workspaceUri: folder.uri.toString() });
    assert.equal(resolved.machine.status, "ok"); assert.ok(clients.at(-1)?.pid > 0); responses.push(resolved); checks.push("resolve_after");
    const cancellation = new vscode.CancellationTokenSource();
    try {
      const result = await vscode.lm.invokeTool("memdev_get_code_context", { input: { contract_version: 1, source_uri: vscode.Uri.joinPath(folder.uri, "source.c").toString(), profile: "primary" } }, cancellation.token);
      const value = JSON.parse(result.content.map(part => part.value).join("")); assert.equal(value.status, "ok");
      assert.equal(value.context.snapshot.session_id, resolved.machine.snapshot.session_id); responses.push(value);
    } finally { cancellation.dispose(); }
    checks.push("ai_context_after");
    if (revoke) {
      trusted = { isTrusted: true, checks: [...checks], pid: process.pid, eventObserved, responses, processes: clients.map(({ pid }) => ({ pid })) };
      await fs.writeFile(report + ".trusted.json", JSON.stringify(trusted, null, 2) + "\n");
      await fs.writeFile(report + ".trusted.wire.jsonl", frames.map(frame => JSON.stringify(frame)).join("\n") + "\n");
      await vscode.commands.executeCommand("workbench.trust.manage");
      await fs.writeFile(report + ".revoke-ready.json", JSON.stringify({ phase: "awaiting_normal_trusted_path_deletion" }) + "\n");
      // The platform must disable the product and close its owned process.
      // Do not force deactivation before these assertions.
      await finishRevocation();
    } else {
    await implementation.deactivate();
    for (const { client, pid } of clients) { assert.equal(client.closed, true); assert.throws(() => process.kill(pid, 0), { code: "ESRCH" }); }
    for (const folder of vscode.workspace.workspaceFolders) assert.deepEqual(await fs.readdir(path.join(folder.uri.fsPath, "scratch")), []);
    checks.push("cleanup");
    }
    }
  } catch (error) { failure = error; }
  finally {
    restore(); await implementation?.deactivate();
    await fs.writeFile(report + ".wire.jsonl", frames.map(frame => JSON.stringify(frame)).join("\n") + "\n");
    await fs.writeFile(report, JSON.stringify({ status: failure ? "failed" : "passed", checks, before, isTrusted: vscode.workspace.isTrusted, eventObserved,
      hostRestarted: before?.pid !== process.pid, pid: process.pid, vscode: vscode.version, responses, processes: clients.map(({ client, pid }) => ({ pid, closed: client.closed })), error: failure ? String(failure.stack) : null }, null, 2) + "\n");
    if (trusted) await fs.writeFile(report + ".revocation.json", JSON.stringify({ trusted, isTrusted: vscode.workspace.isTrusted, hostRestartedOnRevoke: trusted.pid !== process.pid,
      previouslyOwnedProcessesReaped: trusted.processes.map(entry => ({ pid: entry.pid, reaped: gone(entry.pid) })), forcedDeactivationBeforeAssertions: false }, null, 2) + "\n");
  }
  if (failure) throw failure;
};
