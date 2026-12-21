import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../../../", import.meta.url));
async function launch(command, args, env, budgetMs) {
  const stdout = [], stderr = []; let timeout = false, force;
  const child = spawn(command, args, { cwd: root, env, detached: true, stdio: ["ignore", "pipe", "pipe"] });
  child.stdout.on("data", bytes => stdout.push(bytes)); child.stderr.on("data", bytes => stderr.push(bytes));
  const terminate = signal => { try { process.kill(-child.pid, signal); } catch (error) { if (error.code !== "ESRCH") throw error; } };
  const timer = setTimeout(() => { timeout = true; terminate("SIGTERM"); force = setTimeout(() => terminate("SIGKILL"), 2000); }, budgetMs);
  let result;
  try { result = await new Promise((resolve, reject) => { child.once("error", reject); child.once("close", (code, signal) => resolve({ code, signal })); }); }
  finally { clearTimeout(timer); clearTimeout(force); }
  return { result, pid: child.pid, timeout, stdout: Buffer.concat(stdout).toString(), stderr: Buffer.concat(stderr).toString() };
}
const env = { ...process.env, MEMDEV_M2_INSTALLED_PROBE: "1", MEMDEV_M2_PERSISTENCE_PHASE: "seed" };
delete env.MEMDEV_M2_SCENARIO; delete env.MEMDEV_M2_TRUST_PROBE;
delete env.ELECTRON_RUN_AS_NODE; delete env.VSCODE_IPC_HOOK_CLI;
const seed = await launch(process.execPath, [join(root, "tests/acceptance/workspace/run.mjs")], env, 65000);
process.stdout.write(seed.stdout); process.stderr.write(seed.stderr);
assert.equal(seed.timeout, false); assert.equal(seed.result.code, 0);
const output = /Actual host evidence: (.+)/.exec(seed.stdout)?.[1]; assert.ok(output);
const settings = JSON.parse(await readFile(join(output, "launch.json")));
const report = join(output, "reopen-report.json");
const reopened = await launch(settings.config.MEMDEV_VSCODE_EXECUTABLE, settings.args, { ...env, MEMDEV_M2_PERSISTENCE_PHASE: "reopen", MEMDEV_TEST_ROOT: root,
  MEMDEV_EXTENSION_REPORT: report, MEMDEV_PERSISTENCE_SEED_REPORT: join(output, "report.json") }, 60000);
await writeFile(join(output, "reopen-launch.json"), JSON.stringify({ command: settings.config.MEMDEV_VSCODE_EXECUTABLE, args: settings.args, ...reopened }, null, 2) + "\n");
assert.equal(reopened.timeout, false); assert.equal(reopened.result.code, 0);
const receipt = JSON.parse(await readFile(report)); assert.equal(receipt.status, "passed");
assert.deepEqual(receipt.checks, ["activation", "restored_selections", "independent_roots", "ai_context", "fresh_sessions_stable_fingerprints", "cleanup"]);
await writeFile(join(output, "persistence-checkpoint.json"), JSON.stringify({ status: "passed", M2_complete: false,
  scope: "Actual installed extension, two sequential processes, same isolated VS Code workspace storage", seed: join(output, "report.json"), reopen: report }, null, 2) + "\n");
console.log("PASS: actual persisted per-root selections and fresh native sessions after restart", output);
