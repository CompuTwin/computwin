// Run only implemented suites against an explicitly supplied installed VS Code.
import { spawn, execFile } from "node:child_process";
import { mkdtemp, mkdir, writeFile, readFile, cp } from "node:fs/promises";
import { isAbsolute, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";
import { nativeTestPaths } from "./native_test_paths.mjs";

import { buildNativeModel, findNativeModel } from "../tests/integration/native-model.mjs";
const root = fileURLToPath(new URL("..", import.meta.url));
const [suite, ...extra] = process.argv.slice(2);
if (["activation", "machine-view", "diagnostics", "code-context"].includes(suite) && !extra.length) {
  // Preserve the M2 workflow and include M3 annotation/navigation behavior for
  // the code-context entry point. Reuse the actual host assertion suites.
  const runners = ["tests/acceptance/workspace/run.mjs", ];
  for (const runner of runners) {
    const child = spawn(process.execPath, [resolve(root, runner)], {
      cwd: root, stdio: "inherit", env: { ...process.env, MEMDEV_M2_UI_PROBE: "1" },
    });
    const code = await new Promise((done, reject) => { child.once("error", reject); child.once("close", done); });
    if (code !== 0) process.exit(code ?? 1);
  }
  process.exit(0);
}
if (!["observations", "targets", "viewer"].includes(suite) || extra.length) throw new Error("Choose extension suite: observations, targets, viewer, activation, machine-view, diagnostics, code-context");
const executable = process.env.MEMDEV_VSCODE_EXECUTABLE;
if (!executable || !isAbsolute(executable)) throw new Error("Set MEMDEV_VSCODE_EXECUTABLE to an installed VS Code executable");
const native = process.env.MEMDEV_C_DEMO_RUNS;
if (suite === "observations" && (!native || !isAbsolute(native))) throw new Error("Set MEMDEV_C_DEMO_RUNS to completed real native runner evidence");
const parent = resolve(root, "build/extension-host");
await mkdir(parent, { recursive: true });
const output = await mkdtemp(join(parent, suite + "-"));
// Keep Darwin IPC socket paths short while preserving evidence under output.
const userData = await mkdtemp("/private/tmp/memdev-vscode-"), workspace = join(output, "workspace"), extensions = join(output, "extensions");
for (const directory of [join(userData, "User"), workspace, extensions]) await mkdir(directory, { recursive: true });
await writeFile(join(userData, "User/settings.json"), JSON.stringify({
  "telemetry.telemetryLevel": "off", "update.mode": "none", "extensions.autoUpdate": false,
  "extensions.autoCheckUpdates": false, "workbench.startupEditor": "none",
}));
let workspacePath = workspace;
if (suite === "targets") {
  const { binary } = nativeTestPaths(root);
  const config = { COMPUTWIN_BINARY: binary, COMPUTWIN_NATIVE_ROOT: root };
  for (const name of ["alpha", "beta"]) {
    const folder = join(workspace, name); await mkdir(folder);
    const primary = await buildNativeModel(config, folder, "numa", { scope: name, outputName: "machine" });
    const secondary = await buildNativeModel(config, folder, "numa", { scope: name + "Alt", outputName: "other" });
    await writeFile(join(folder, "memdev.json"), JSON.stringify({ version: 1, default_profile: "primary", profiles: {
      primary: { machine: relative(folder, primary), roles: {} }, secondary: { machine: relative(folder, secondary), roles: {} },
    } }));
    await writeFile(join(folder, "source.c"), "int main(void) { return 0; }\n");
  }
  workspacePath = join(workspace, "targets.code-workspace");
  await writeFile(workspacePath, JSON.stringify({ folders: [{ path: "alpha" }, { path: "beta" }] }));
}
let viewerDebugPort;
if (suite === "viewer") {
  const { createServer } = await import("node:net");
  const listener = createServer();
  await new Promise(resolve => listener.listen(0, "127.0.0.1", resolve));
  viewerDebugPort = listener.address().port;
  await new Promise(resolve => listener.close(resolve));
  const { binary } = nativeTestPaths(root);
  await mkdir(join(workspace, ".vscode"));
  await writeFile(join(workspace, ".vscode/settings.json"), JSON.stringify({
    "memdev.viewer.executable": binary, "memdev.computwin.executable": binary
  }));
  await cp(resolve(root, "examples/designs/minimal-leaf-spine"), join(workspace, "examples/designs/minimal-leaf-spine"), {recursive:true});
  await cp(resolve(root, "libraries"), join(workspace, "libraries"), {recursive:true});
  await cp(resolve(root, "specifications"), join(workspace, "specifications"), {recursive:true});
  const design = join(workspace,"examples/designs/minimal-leaf-spine/design.v");
  const original = await readFile(design,"utf8");
  const build = output => promisify(execFile)(binary,["build",design,"-o",join(workspace,output)],{timeout:60000});
  await build("original.graph");
  const smaller=original.replace('wire [7:0] servers, leaf_uplinks;', 'wire [3:0] servers, leaf_uplinks;')
    .replace('    rt_leaf16 leaf_b(.p(leaf1));\n', '')
    .replace('{leaf1[11:8],leaf0[11:8]}', 'leaf0[11:8]')
    .replace('i<8', 'i<4').replace('.LEAVES(2)', '.LEAVES(1)')
    .replace('spine_ports[7:0]', 'spine_ports[3:0]');
  await writeFile(design,smaller);await build("smaller.graph");await writeFile(design,original);
  await cp(join(workspace,"original.graph"),join(workspace,"machine.graph"),{recursive:true});
  const model = await findNativeModel(join(workspace, "machine.graph"));
  await writeFile(join(workspace, "memdev.json"), JSON.stringify({version:1,default_profile:"test",profiles:{test:{machine:relative(workspace, model),roles:{}}}}));
}
const report = join(output, "report.json");
const args = ["--new-window", "--disable-extensions", "--disable-workspace-trust", "--skip-welcome", "--skip-release-notes",
  "--user-data-dir=" + userData, "--extensions-dir=" + extensions,
  "--extensionDevelopmentPath=" + (process.env.MEMDEV_EXTENSION_PATH ?? resolve(root, "packages/extension")),
  "--extensionTestsPath=" + resolve(root, `tests/extension/${suite}/index.cjs`), workspacePath];
if (viewerDebugPort) args.push("--remote-debugging-port=" + viewerDebugPort);
const env = { ...process.env, MEMDEV_EXTENSION_REPORT: report,
  ...(viewerDebugPort ? { COMPUTWIN_VIEWER_DEBUG_PORT: String(viewerDebugPort) } : {}) };
delete env.ELECTRON_RUN_AS_NODE; delete env.VSCODE_IPC_HOOK_CLI;
const child = spawn(executable, args, { cwd: root, stdio: "inherit", env, detached: process.platform !== "win32" });
const terminate = signal => {
  try { process.platform === "win32" ? child.kill(signal) : process.kill(-child.pid, signal); }
  catch (error) { if (error.code !== "ESRCH") throw error; }
};
let timedOut = false, force;
const timer = setTimeout(() => {
  timedOut = true; terminate("SIGTERM"); force = setTimeout(() => terminate("SIGKILL"), 2000);
}, suite === "viewer" ? 120000 : 60000);
let result;
try {
  result = await new Promise((done, reject) => { child.once("error", reject); child.once("close", (code, signal) => done({ code, signal })); });
} finally { clearTimeout(timer); clearTimeout(force); }
await writeFile(join(output, "launch.json"), JSON.stringify({ suite, executable, args, pid: child.pid, result, timedOut,
  environment_overrides: { ...(suite === "observations" ? { MEMDEV_C_DEMO_RUNS: native } : {}), MEMDEV_EXTENSION_REPORT: report } }, null, 2) + "\n");
console.log("Extension-host evidence:", output);
if (timedOut || result.code !== 0) throw new Error(`VS Code host did not pass: ${JSON.stringify(result)}; timedOut=${timedOut}`);
const receipt = JSON.parse(await readFile(report, "utf8"));
if (receipt.status !== "passed" || (suite === "observations" ? receipt.reports?.length !== 5
  : suite === "viewer" ? JSON.stringify(receipt.checks) !== JSON.stringify([
      "Godot WebGL renders eleven real engine devices", "unsaved state",
      "save rebuilds embedded scene to six devices", "invalid saved input is explicit",
      "repair recovers original geometry", "actual Pop Out button moves existing live viewer",
      "detached viewer remains connected to saved changes", "closing detached tab settles the owned session"])
  : JSON.stringify(receipt.checks) !== JSON.stringify(["activation", "independent_roots", "unsaved_source", "unapplied_machine", "save_recovery", "manifest_repair"]))) {
  throw new Error("Host exited without the required completed assertions");
}
console.log(`PASS: actual VS Code ${receipt.vscode} ${suite} assertions and receipt`);
