const assert = require("node:assert/strict");
const { createHash } = require("node:crypto");
const fs = require("node:fs/promises");
const path = require("node:path");
const vscode = require("vscode");

// Invoked by the real VS Code extension test runner, never by a mock API.
exports.run = async () => {
  const root = process.env.MEMDEV_C_DEMO_RUNS, reportPath = process.env.MEMDEV_EXTENSION_REPORT;
  assert.ok(root && path.isAbsolute(root), "MEMDEV_C_DEMO_RUNS must identify completed native runner evidence");
  assert.ok(reportPath && path.isAbsolute(reportPath), "MEMDEV_EXTENSION_REPORT is required");
  const extension = vscode.extensions.getExtension("racktwin.memdev");
  assert.ok(extension, "development extension discovered");
  await extension.activate();
  assert.ok(extension.isActive);
  assert.ok((await vscode.commands.getCommands(true)).includes("memdev.openObservationHistory"));
  const reports = [];
  for (const [name, sequence, expected] of [
    ["baseline", "1", "4 | 4 | count (u32) | ?? ?? ?? ?? | unavailable"],
    ["baseline", "2", "4 | 4 | count (u32) | 78 56 34 12 | 305419896"],
    ["reordered", "2", "6 | 1 | tag (u8) | a5 | 165"],
    ["header-edit", "2", "8 | 4 | delta (i32) | 2e fb ff ff | -1234"],
    ["unbound", "2", "Hardware binding: unbound"],
  ]) {
    const directory = path.join(root, name), receipt = JSON.parse(await fs.readFile(path.join(directory, "run.json"), "utf8"));
    const bytes = await fs.readFile(path.join(directory, "observations.jsonl"));
    assert.equal(receipt.observations_sha256, "sha256:" + createHash("sha256").update(bytes).digest("hex"));
    const uri = await vscode.commands.executeCommand("memdev.openObservationHistory", {
      file: vscode.Uri.file(path.join(directory, "observations.jsonl")),
      runId: receipt.run_id, sourceUri: receipt.source.uri, sequence,
    });
    assert.equal(uri.scheme, "memdev-observation");
    const document = await vscode.workspace.openTextDocument(uri);
    const text = document.getText();
    assert.ok(text.includes(expected), expected);
    assert.ok(text.includes("Historical capture — current source, build and machine are not verified."));
    assert.ok(text.includes(receipt.build_fingerprint));
    assert.ok(text.includes(receipt.source.sha256));
    assert.equal(vscode.window.activeTextEditor.document.uri.toString(), uri.toString());
    const apiEdit = await vscode.window.activeTextEditor.edit(edit => edit.insert(new vscode.Position(0, 0), "changed"));
    await fs.writeFile(path.join(path.dirname(reportPath), "readonly-api-probe.json"), JSON.stringify({apiEdit, before_sha256:createHash("sha256").update(text).digest("hex"),after_sha256:createHash("sha256").update(document.getText()).digest("hex"),sameText:document.getText()===text,uri:uri.toString(),vscode:vscode.version},null,2)+"\n");
    // A successful edit acknowledgement is not proof that read-only text changed.
    // Verify both the programmatic attempt and a real user typing command by bytes.
    assert.equal(document.getText(), text, "programmatic edit must not alter provider text");
    await vscode.commands.executeCommand("type", { text: "changed" });
    assert.equal(document.getText(), text);
    reports.push({ name, sequence, api_edit_acknowledged: apiEdit, read_only_text_unchanged: document.getText() === text, uri: uri.toString(), source: receipt.source, build: receipt.build_fingerprint,
      report_sha256: "sha256:" + createHash("sha256").update(text).digest("hex") });
  }
  const first = await vscode.workspace.openTextDocument(vscode.Uri.parse(reports[0].uri));
  assert.equal("sha256:" + createHash("sha256").update(first.getText()).digest("hex"), reports[0].report_sha256);
  await fs.writeFile(reportPath, JSON.stringify({ status: "passed", vscode: vscode.version, node: process.version,
    extension: extension.id, extensionPath: extension.extensionPath, reports }, null, 2) + "\n");
};
