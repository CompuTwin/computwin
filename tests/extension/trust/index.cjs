const assert = require('node:assert/strict');
const fs = require('node:fs/promises');
const { execFileSync } = require('node:child_process');
const vscode = require('vscode');
exports.run = async () => {
  const checks = []; let failure; let processes = [];
  const extension = vscode.extensions.getExtension('racktwin.memdev');
  try {
    assert.equal(vscode.workspace.isTrusted, false, 'Must exercise actual Restricted Mode');
    checks.push('restricted_workspace');
    const manifest = JSON.parse(await fs.readFile(process.env.MEMDEV_INSTALLED_EXTENSION_PATH + '/package.json'));
    assert.equal(manifest.capabilities.untrustedWorkspaces.supported, false);
    // Allow workspaceContains activation to settle, without forcing a disabled extension to activate.
    await new Promise(done => setTimeout(done, 1500));
    assert.equal(extension, undefined, "Restricted extension must be excluded from the extension host");
    assert.equal(vscode.lm.tools.some(tool => tool.name === "memdev_get_code_context"), false); checks.push('disabled_extension');
    const folders = vscode.workspace.workspaceFolders.map(folder => folder.uri.fsPath);
    const table = execFileSync('/bin/ps', ['-axo', 'pid,ppid,command'], { encoding: 'utf8' });
    processes = table.split('\n').filter(line => /computwin\s+target\s+session\s/.test(line) && folders.some(folder => line.includes(folder)));
    assert.deepEqual(processes, []); checks.push('no_native_processes');
  } catch (error) { failure = error; }
  await fs.writeFile(process.env.MEMDEV_EXTENSION_REPORT, JSON.stringify({ status: failure ? 'failed' : 'passed', checks, vscode: vscode.version,
    isTrusted: vscode.workspace.isTrusted, extensionPath: process.env.MEMDEV_INSTALLED_EXTENSION_PATH, isActive: extension?.isActive,
    folders: vscode.workspace.workspaceFolders?.map(folder => folder.uri.toString()), processes, error: failure ? String(failure.stack) : null }, null, 2) + '\n');
  if (failure) throw failure;
};
