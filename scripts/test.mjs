// Explicit suite selection fails closed for mistyped or not-yet-implemented lanes.
import { spawnSync } from "node:child_process";
const suites = ["contracts", "bindings", "observations", "observation-view", "machine-view", "viewer", "viewer-native", "freshness", "code-context", "python-adapter"];
const requested = process.argv.slice(2);
if (requested.length !== 1 || !suites.includes(requested[0])) {
  console.error(`Choose one implemented test suite: ${suites.join(", ")}`);
  process.exit(1);
}
const child = spawnSync(process.execPath, [process.env.npm_execpath, "run", `test:${requested[0]}`], { stdio: "inherit", shell: false });
if (child.error) console.error(child.error.message);
process.exit(child.status ?? 1);
