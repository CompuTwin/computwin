const assert = require("node:assert/strict");
const fs = require("node:fs/promises");
const path = require("node:path");
const vscode = require("vscode");

exports.run = async () => {
  const report = process.env.MEMDEV_EXTENSION_REPORT;
  assert.ok(report && path.isAbsolute(report));
  const extension = vscode.extensions.getExtension("racktwin.memdev"); assert.ok(extension);
  const targets = await extension.activate(), checks = [], states = [];
  assert.ok(extension.isActive); assert.ok((await vscode.commands.getCommands(true)).includes("memdev.selectTarget"));
  checks.push("activation");
  const folders = vscode.workspace.workspaceFolders; assert.equal(folders.length, 2);
  const [alpha, beta] = folders;
  for (const [folder, profile] of [[alpha, "primary"], [beta, "secondary"]]) {
    const selected = await vscode.commands.executeCommand("memdev.selectTarget", { workspaceUri: folder.uri.toString(), profile });
    assert.equal(selected.profile, profile); assert.equal(selected.status, "selected"); states.push(selected);
  }
  assert.deepEqual(targets.states().map(state => state.profile), ["primary", "secondary"]); checks.push("independent_roots");
  const state = folder => targets.states().find(item => item.folderUri === folder.uri.toString());
  async function waitStatus(folder, status) {
    for (let i = 0; i < 200; i++) {
      if (state(folder)?.status === status) return;
      await new Promise(done => setTimeout(done, 10));
    }
    assert.fail(`Expected ${folder.name} state ${status}; got ${JSON.stringify(state(folder))}`);
  }
  async function replace(document, text) {
    const edit = new vscode.WorkspaceEdit();
    edit.replace(document.uri, new vscode.Range(document.positionAt(0), document.positionAt(document.getText().length)), text);
    assert.equal(await vscode.workspace.applyEdit(edit), true);
  }
  const source = await vscode.workspace.openTextDocument(vscode.Uri.joinPath(alpha.uri, "source.c"));
  await vscode.window.showTextDocument(source); await replace(source, source.getText() + "// unsaved source hint\n");
  assert.equal(source.isDirty, true); assert.equal(state(alpha).status, "selected"); assert.equal(state(beta).status, "selected");
  checks.push("unsaved_source");
  const manifest = await vscode.workspace.openTextDocument(vscode.Uri.joinPath(alpha.uri, "memdev.json"));
  const modelUri = vscode.Uri.joinPath(alpha.uri, JSON.parse(manifest.getText()).profiles.primary.machine);
  // Configuration is an editable machine input when the selected artifact is binary.
  const sqlite = path.basename(modelUri.fsPath) === "model.sqlite";
  const machine = sqlite ? manifest : await vscode.workspace.openTextDocument(modelUri);
  await vscode.window.showTextDocument(machine); await replace(machine, machine.getText() + "\n");
  await waitStatus(alpha, "unapplied"); assert.equal(targets.selected(alpha.uri.toString()), undefined);
  assert.equal(state(beta).status, "selected"); checks.push("unapplied_machine"); states.push(state(alpha));
  assert.equal(await machine.save(), true); await waitStatus(alpha, "selected"); checks.push("save_recovery");
  if (sqlite) {
    const bytes = await fs.readFile(modelUri.fsPath);
    await fs.unlink(modelUri.fsPath);
    await waitStatus(alpha, "error"); assert.equal(state(beta).status, "selected");
    await fs.writeFile(modelUri.fsPath, bytes);
    await waitStatus(alpha, "selected");
  }
  const original = manifest.getText();
  await replace(manifest, "{invalid"); assert.equal(await manifest.save(), true); await waitStatus(alpha, "error");
  assert.equal(targets.selected(alpha.uri.toString()), undefined); states.push(state(alpha));
  await replace(manifest, original); assert.equal(await manifest.save(), true); await waitStatus(alpha, "selected");
  assert.equal(state(alpha).profile, "primary"); assert.equal(state(beta).profile, "secondary"); checks.push("manifest_repair");
  assert.equal(await source.save(), true);
  await fs.writeFile(report, JSON.stringify({ status: "passed", checks, states, vscode: vscode.version, node: process.version,
    extension: extension.id, extensionPath: extension.extensionPath, scope: "Actual editor target selection, document events and input file watchers; no native server was started." }, null, 2) + "\n");
};
