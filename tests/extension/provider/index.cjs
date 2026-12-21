const assert = require("node:assert/strict");
const fs = require("node:fs/promises");
const path = require("node:path");
const { pathToFileURL } = require("node:url");
const { execFileSync } = require("node:child_process");
const vscode = require("vscode");

exports.run = async () => {
  const checks = [], clients = [], frames = [], responses = [];
  const extension = vscode.extensions.getExtension("racktwin.memdev");
  let failure, implementation, independent, restore = () => {};
  const receive = frame => JSON.parse(Buffer.from(frame.dataBase64, "base64").toString("utf8"));
  const children = () => execFileSync("/bin/ps", ["-axo", "pid,ppid,command"], { encoding: "utf8" }).split("\n").flatMap(line => {
    const match = /^\s*(\d+)\s+(\d+)\s+(.+)$/.exec(line);
    return match && match[3].startsWith(process.env.COMPUTWIN_BINARY + " target session ")
      ? [{ pid: Number(match[1]), parent: Number(match[2]), command: match[3] }] : [];
  });
  try {
    assert.ok(extension);
    implementation = await import(pathToFileURL(path.join(extension.extensionPath, "build/extension.js")));
    const { TargetSessionClient } = await import(pathToFileURL(path.join(extension.extensionPath, "build/targetClient.js")));
    const targets = await extension.activate(); assert.ok(extension.isActive); checks.push("activation");
    const machines = targets.sourcePublications.machines, connect = machines.connect;
    machines.connect = async (options, callOptions) => {
      const client = await connect({ ...options, onWireFrame: frame => frames.push(frame) }, callOptions);
      clients.push(client); return client;
    };
    restore = () => { machines.connect = connect; };
    const [alpha, beta] = vscode.workspace.workspaceFolders;
    const select = async folder => {
      await vscode.commands.executeCommand("memdev.selectTarget", { workspaceUri: folder.uri.toString(), profile: "primary" });
      const resolved = await vscode.commands.executeCommand("memdev.resolveMachine", { workspaceUri: folder.uri.toString() });
      assert.equal(resolved.machine.status, "ok"); responses.push(resolved);
      assert.ok(clients.at(-1).pid > 0);
      const child = children().find(item => item.pid === clients.at(-1).pid);
      assert.equal(child?.parent, process.pid);
      assert.ok(child.command.includes(folder.uri.fsPath));
      return resolved.machine;
    };
    const checked = await select(alpha), checkedClient = clients.at(-1);
    checks.push("cli_launch");
    assert.equal(checked.authority.evidence_level, "diagnostic_only");
    await targets.diagnostics.settled();
    const publication = await targets.diagnostics.refreshMachine(alpha.uri.toString());
    assert.equal(publication.status, "published", JSON.stringify(publication));
    const document = await vscode.workspace.openTextDocument(vscode.Uri.parse(publication.reportUri));
    assert.match(document.getText(), /Native validation: valid; policy diagnostic_review; evidence checked;/);
    assert.doesNotMatch(document.getText(), /VALIDATION_UNAVAILABLE/);
    const nativeFrames = frames.filter(frame => frame.pid === checkedClient.pid);
    const requests = nativeFrames.filter(frame => frame.direction === "send").map(receive);
    const replies = nativeFrames.filter(frame => frame.direction === "receive").map(receive);
    const validation = requests.filter(request => request.operation === "validate").at(-1);
    assert.ok(validation); assert.equal(validation.arguments.snapshot.session_id, checked.snapshot.session_id);
    const report = replies.find(reply => reply.id === validation.id);
    assert.equal(report?.status, "ok"); assert.equal(report.result.status, "ok");
    assert.equal(report.result.authority.evidence_level, "checked");
    assert.equal(report.result.snapshot.session_id, checked.snapshot.session_id);
    responses.push(report.result); checks.push("checked_validation");

    const owner = await select(beta), ownedPid = clients.at(-1).pid;
    independent = await TargetSessionClient.connect({
      command: process.env.COMPUTWIN_BINARY, cwd: beta.uri.fsPath, roots: [beta.uri.fsPath], onWireFrame: frame => frames.push(frame),
    });
    const mirror = await independent.call("computwin_resolve_machine", {
      contract_version: 1, source_uri: owner.source.uri, expected_source_sha256: owner.source.sha256,
    });
    assert.equal(mirror.status, "ok");
    assert.equal(mirror.snapshot.fingerprint, owner.snapshot.fingerprint);
    assert.notEqual(mirror.snapshot.session_id, owner.snapshot.session_id);
    assert.deepEqual({ ...mirror.engine }, { ...owner.engine });
    const foreign = await independent.call("computwin_list_components", { contract_version: 1, snapshot: owner.snapshot, page_size: 1 });
    assert.equal(foreign.status, "error"); assert.equal(foreign.error.code, "SNAPSHOT_EXPIRED");
    assert.equal((await independent.call("computwin_list_components", { contract_version: 1, snapshot: mirror.snapshot, page_size: 1 })).status, "ok");
    assert.notEqual(independent.pid, ownedPid); responses.push(mirror); checks.push("independent_sessions");

    const independentPid = independent.pid;
    await independent.close(); assert.throws(() => process.kill(independentPid, 0), { code: "ESRCH" });
    assert.equal(clients.at(-1).closed, false); process.kill(ownedPid, 0);
    const cancellation = new vscode.CancellationTokenSource();
    try {
      const result = await vscode.lm.invokeTool("memdev_get_code_context", { input: {
        contract_version: 1, source_uri: vscode.Uri.joinPath(beta.uri, "source.c").toString(), profile: "primary",
      } }, cancellation.token);
      const context = JSON.parse(result.content.map(part => part.value).join(""));
      assert.equal(context.status, "ok");
      assert.equal(context.context.snapshot.session_id, owner.snapshot.session_id); responses.push(context);
    } finally { cancellation.dispose(); }
    checks.push("independent_stop");
    await implementation.deactivate();
    for (const client of clients) {
      assert.equal(client.closed, true); assert.ok(client.pid > 0);
      assert.throws(() => process.kill(client.pid, 0), { code: "ESRCH" });
    }
    for (const folder of [alpha, beta]) assert.deepEqual(await fs.readdir(path.join(folder.uri.fsPath, "scratch")), []);
    checks.push("cleanup");
  } catch (error) { failure = error; }
  finally {
    restore(); await independent?.close(); await implementation?.deactivate();
    await fs.writeFile(process.env.MEMDEV_EXTENSION_REPORT + ".wire.jsonl", frames.map(frame => JSON.stringify(frame)).join("\n") + "\n");
    await fs.writeFile(process.env.MEMDEV_EXTENSION_REPORT, JSON.stringify({
      status: failure ? "failed" : "passed", checks, responses, vscode: vscode.version,
      clients: clients.map(client => ({ pid: client.pid, closed: client.closed })), error: failure ? String(failure.stack) : null,
    }, null, 2) + "\n");
  }
  if (failure) throw failure;
};
