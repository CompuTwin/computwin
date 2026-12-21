// Actual editor host with isolated settings and unchanged production artifacts.
import { promisify } from "node:util";
import assert from "node:assert/strict";
import { spawn, execFile } from "node:child_process";
import { createHash } from "node:crypto";
import { createReadStream } from "node:fs";
import { readFile, writeFile, mkdir, mkdtemp, realpath, cp } from "node:fs/promises";
import { join, isAbsolute, relative } from "node:path";
import { tmpdir } from "node:os";
import { fileURLToPath } from "node:url";
import { nativeScenarios } from "../../integration/native-scenarios.mjs";
import { buildNativeModel, findNativeModel } from "../../integration/native-model.mjs";
const root = fileURLToPath(new URL("../../../", import.meta.url));
const config = {};
const trustTransition = process.env.MEMDEV_M2_TRUST_TRANSITION === "1";
const restricted = trustTransition || process.env.MEMDEV_M2_TRUST_PROBE === "1";
const installed = restricted || process.env.MEMDEV_M2_INSTALLED_PROBE === "1";
const scenarioId = process.env.MEMDEV_M2_SCENARIO;
const persistenceSeed = process.env.MEMDEV_M2_PERSISTENCE_PHASE === "seed";
const providerProbe = process.env.MEMDEV_M2_PROVIDER_PROBE === "1";
if (providerProbe) assert.ok(installed && !restricted && !scenarioId && !persistenceSeed, "Provider qualification requires a trusted installed-package multi-root workspace");
const providerModels = process.env.MEMDEV_M2_PROVIDER_MODELS;
if (providerModels) assert.ok(providerProbe && isAbsolute(providerModels), "Set an absolute archive directory only for the editor session probe");
if (trustTransition) assert.ok(!scenarioId && !persistenceSeed && !providerProbe, "Trust transition requires its own isolated multi-root window");
const normalQualification = persistenceSeed || trustTransition;
if (persistenceSeed) assert.ok(installed && !restricted && !scenarioId, "Persistence qualification requires a trusted installed-package multi-root workspace");
const scenario = scenarioId ? nativeScenarios[scenarioId] : undefined;
if (scenarioId) assert.ok(scenario, "Unknown scenario");
for (const name of ["MEMDEV_VSCODE_EXECUTABLE", "COMPUTWIN_BINARY", "COMPUTWIN_NATIVE_ROOT"]) {
  assert.ok(process.env[name] && isAbsolute(process.env[name]), `${name} must be an explicit absolute path`);
  config[name] = await realpath(process.env[name]);
}
const parent = join(tmpdir(), "computwin-m2-host"); await mkdir(parent, { recursive: true });
const output = await mkdtemp(join(parent, "workspace-")), extensions = join(output, "extensions");
const workspace = await mkdtemp("/private/tmp/computwin-m2-workspace-");
// Darwin Unix socket paths must fit sockaddr_un; evidence paths are longer.
const userData = await realpath(await mkdtemp("/private/tmp/memdev-m2-vscode-"));
for (const dir of [join(userData, "User"), extensions, workspace]) await mkdir(dir, { recursive: true });
await writeFile(join(userData, "User/settings.json"), JSON.stringify({ "telemetry.telemetryLevel": "off", "update.mode": "none", "extensions.autoUpdate": false,
  "extensions.autoCheckUpdates": false, "workbench.startupEditor": "none", ...(restricted ? { "security.workspace.trust.enabled": true, "security.workspace.trust.startupPrompt": "never", "security.workspace.trust.emptyWindow": false } : {}) }));
const fixtures = [];
for (const name of (scenario ? [scenario.id] : ["alpha", "beta"])) {
  const folder = join(workspace, name), scratch = join(folder, "scratch"); await mkdir(folder); await mkdir(scratch, { mode: 0o700 }); await mkdir(join(folder, ".vscode"));
  let modelPath, secondary, dependencies;
  if (scenario) {
    const output = join(folder, "machine.graph");
    await promisify(execFile)(config.COMPUTWIN_BINARY, ["build", join(config.COMPUTWIN_NATIVE_ROOT, "examples/designs", scenario.design, "design.v"), "-o", output], { timeout: 600000, maxBuffer: 8 * 1024 * 1024 });
    modelPath = await findNativeModel(output);
  } else if (providerModels) {
    const output = join(folder, "machine.graph");
    await cp(join(providerModels, name, "machine.graph"), output, { recursive: true });
    modelPath = await findNativeModel(output);
    assert.equal(modelPath, join(output, "model.sqlite"));
  } else {
    modelPath = providerProbe && name === "alpha"
      ? await buildNativeModel(config, folder, "board-pads", { checked: true, outputName: "machine" })
      : await buildNativeModel(config, folder, "numa", { scope: name, outputName: "machine" });
    if (name === "alpha") {
      secondary = await buildNativeModel(config, folder, "numa", { scope: name + "Alt", outputName: "secondary" });
    }
    dependencies = await buildNativeModel(config, folder, "numa", { scope: name, outputName: "dependencies" });
  }
  const modelHash = createHash("sha256");
  for await (const bytes of createReadStream(modelPath)) modelHash.update(bytes);
  await writeFile(join(folder, "source.c"), "int sum(const int *values, int count) { int total = 0; for (int i = 0; i < count; ++i) total += values[i]; return total; }\n");
  const worker = scenario?.target ?? name + "/host";
  const profile = { machine: relative(folder, modelPath), roles: providerProbe && name === "alpha" ? {} : { worker: { kind: "device", path: worker } } };
  const profiles = { primary: profile, secondary: secondary ? {
    machine: relative(folder, secondary), roles: { worker: { kind: "device", path: name + "Alt/host" } },
  } : profile };
  if (dependencies) profiles.dependencies = { machine: relative(folder, dependencies), roles: {} };
  await writeFile(join(folder, "memdev.json"), JSON.stringify({ version: 1, default_profile: "primary", profiles,
    bindings: [{ id: "source-file", source: { file: "source.c" }, intent: { target_role: "worker", access: "sequential" } }] }));
  await writeFile(join(folder, ".vscode/settings.json"), JSON.stringify({ "memdev.computwin.executable": config.COMPUTWIN_BINARY, "memdev.computwin.environment": { COMPUTWIN_YOSYS: join(folder, "unavailable-yosys") } }));
  fixtures.push({ name, folder, scratch, scenario: scenario ?? null, target: worker, model_path: relative(folder, modelPath), model_sha256: modelHash.digest("hex") });
}
const workspacePath = join(workspace, "acceptance.code-workspace"); await writeFile(workspacePath, JSON.stringify({ folders: fixtures.map(f => ({ path: f.name })) }));
let extensionPath = process.env.MEMDEV_EXTENSION_PATH ?? join(root, "packages/extension");
if (installed) {
  // Development extensions bypass normal enablement. Load the product as an
  // isolated installed extension and use a behavior-free development test host.
  await cp(extensionPath, join(extensions, "racktwin.memdev-0.1.0"), { recursive: true });
  extensionPath = join(output, "test-host"); await mkdir(extensionPath);
  await writeFile(join(extensionPath, "package.json"), JSON.stringify({ name: "memdev-qualification-host", publisher: "computwin-tests", version: "0.0.1", engines: { vscode: "^1.102.0" }, main: "index.cjs", ...(normalQualification ? { activationEvents: ["onStartupFinished"] } : {}) }));
  // --extensionTestsPath makes VS Code workspace storage in-memory. Persistence
  // needs a normal isolated window, with this harness invoking assertions and
  // quitting normally so VS Code flushes its own workspaceState.
  await writeFile(join(extensionPath, "index.cjs"), normalQualification
    ? `exports.activate = async () => { try { await require(${JSON.stringify(join(root, trustTransition ? "tests/extension/trust-transition/index.cjs" : "tests/extension/persistence/index.cjs"))}).run(); } catch (error) { console.error(error); } finally { await require("vscode").commands.executeCommand("workbench.action.quit"); } };\n`
    : "exports.activate = () => {};\n");
}
const report = join(output, "report.json"), args = ["--new-window", ...(installed ? [] : ["--disable-extensions"]), ...(restricted ? [] : ["--disable-workspace-trust"]), "--skip-welcome", "--skip-release-notes",
  "--user-data-dir=" + userData, "--extensions-dir=" + extensions, "--extensionDevelopmentPath=" + extensionPath,
  ...(trustTransition ? ["--remote-debugging-address=127.0.0.1", "--remote-debugging-port=0"] : []),
  ...(normalQualification ? [] : ["--extensionTestsPath=" + join(root, providerProbe ? "tests/extension/provider/index.cjs" : restricted ? "tests/extension/trust/index.cjs" : scenario ? "tests/extension/scenarios/index.cjs" : "tests/extension/workspace/index.cjs")]), workspacePath];
const env = { ...process.env, ...config, MEMDEV_EXTENSION_REPORT: report, MEMDEV_TEST_ROOT: root, MEMDEV_SCENARIO_CONFIG: JSON.stringify(fixtures[0]), MEMDEV_INSTALLED_EXTENSION_PATH: join(extensions, "racktwin.memdev-0.1.0") }; delete env.ELECTRON_RUN_AS_NODE; delete env.VSCODE_IPC_HOOK_CLI;
const stdout = [], stderr = [];
const child = spawn(config.MEMDEV_VSCODE_EXECUTABLE, args, { cwd: root, env, detached: true, stdio: ["ignore", "pipe", "pipe"] });
if (trustTransition) {
  await writeFile(join(output, "transition-launch.json"), JSON.stringify({ config, args, userData, pid: child.pid }, null, 2) + "\n");
  console.log("Transition host evidence:", output);
}
child.stdout.on("data", chunk => stdout.push(chunk)); child.stderr.on("data", chunk => stderr.push(chunk));
const terminate = signal => { try { process.kill(-child.pid, signal); } catch (error) { if (error.code !== "ESRCH") throw error; } };
const processSamples = [], sampleErrors = []; let sampling;
const readProcesses = promisify(execFile);
const sampleProcesses = () => {
  if (sampling) return;
  sampling = readProcesses('/bin/ps', ['-axo', 'pid,ppid,rss,%cpu,etime,command']).then(({stdout}) => {
    const processes = stdout.split('\n').slice(1).flatMap(line => {
      const fields = line.trim().split(/\s+/); const command = fields.slice(5).join(' ');
      if (!command.startsWith(config.COMPUTWIN_BINARY+' target session ')
        || !fixtures.some(fixture => command.includes(fixture.folder))) return [];
      return [{pid:Number(fields[0]),ppid:Number(fields[1]),rss_kib:Number(fields[2]),cpu_percent:Number(fields[3]),elapsed:fields[4],command}];
    });
    if (processes.length) processSamples.push({timestamp_utc:new Date().toISOString(),processes});
  }, error => sampleErrors.push(String(error))).finally(() => { sampling = undefined; });
};
const sampleTimer = scenario?.id === 'datacenter-200mw' ? setInterval(sampleProcesses,1000) : undefined;
let timeout = false, force;
const hostBudgetMs = scenario?.id === "datacenter-200mw" && process.env.MEMDEV_M2_DATACENTER_WALKTHROUGH === "1" ? 180000 : 60000;
const timer = setTimeout(() => { timeout = true; terminate("SIGTERM"); force = setTimeout(() => terminate("SIGKILL"), 2000); }, hostBudgetMs);
let result;
try { result = await new Promise((resolve, reject) => { child.once("error", reject); child.once("close", (code, signal) => resolve({ code, signal })); }); }
finally { clearTimeout(timer); clearTimeout(force); clearInterval(sampleTimer); await sampling; }
await writeFile(join(output, "stdout.log"), Buffer.concat(stdout)); await writeFile(join(output, "stderr.log"), Buffer.concat(stderr));
await writeFile(join(output, "launch.json"), JSON.stringify({ config, args, pid: child.pid, result, timeout, hostBudgetMs, fixtures }, null, 2) + "\n");
await writeFile(join(output,"process-samples.json"), JSON.stringify({scope:"Timestamped process RSS/CPU samples; sampled maxima are not peak memory or allocation guarantees",samples:processSamples,errors:sampleErrors},null,2)+"\n");
console.log("Actual host evidence:", output);
assert.equal(timeout, false); assert.equal(result.code, 0, JSON.stringify(result));
const receipt = JSON.parse(await readFile(report)); assert.equal(receipt.status, "passed");
if (trustTransition) {
  assert.deepEqual(receipt.checks, ["restricted_before", "trust_granted", "activation_after", "resolve_after", "ai_context_after", ...(process.env.MEMDEV_M2_TRUST_REVOKE === "1" ? ["trust_revoked", "disabled_after_revocation"] : []), "cleanup"]);
  console.log("PASS: actual Restricted Mode to trusted product activation and native coding context");
} else if (providerProbe) {
  assert.deepEqual(receipt.checks, ["activation", "cli_launch", "checked_validation", "independent_sessions", "independent_stop", "cleanup"]);
  console.log("PASS: checked editor validation and independent CLI target sessions");
} else if (persistenceSeed) {
  assert.deepEqual(receipt.checks, ["activation", ...(process.env.MEMDEV_M2_PICKER_PROBE === "1" ? ["picker_selection", "picker_cancel"] : []), "seed_selections", "independent_roots", "ai_context", "cleanup"]);
  console.log("PASS: actual installed-package persistence seed; reopen qualification remains required");
} else {
const expected = ["activation", "tool_discovery", "independent_roots", ...(process.env.MEMDEV_M2_UI_PROBE === "1" ? ["hardware_ui_probe"] : []), "unsaved_code", ...(process.env.MEMDEV_M2_UI_PROBE === "1" ? ["delayed_reply"] : []), "expected_revision", "cancelled", "unapplied_machine", "saved_refresh", "unsupported_model_format", ...(process.env.MEMDEV_M2_UI_PROBE === "1" ? ["profile_switch", "invalid_model", "missing_binary", "restart", "diagnostics", "dependencies"] : []), "cleanup"];
assert.deepEqual(receipt.checks, restricted ? ["restricted_workspace", "disabled_extension", "no_native_processes"] : scenario ? ["activation", "resolve", "ai_context", "hardware_details", "relations", "verified_source", ...(scenario.id === "gb200-nvl72-single-rack" && process.env.MEMDEV_M2_NVL72_WALKTHROUGH === "1" ? ["nvl72_population_and_fabric"] : []), ...(scenario.id === "dual-epyc-9654-nps4" && process.env.MEMDEV_M2_NUMA_WALKTHROUGH === "1" ? ["configured_numa_membership"] : []), "unsaved_code", ...(scenario.id === "datacenter-200mw" && process.env.MEMDEV_M2_DATACENTER_WALKTHROUGH === "1" ? ["datacenter_scoped_connectivity", "datacenter_validation_outcome"] : []), "cleanup"] : expected);
console.log(`PASS: actual VS Code ${receipt.vscode}, production native sessions and registered code-context invocation`);
console.log("This run verifies the selected M2 workflow; the full milestone acceptance receipt is recorded separately.");
}
