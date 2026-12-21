import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFile, mkdtemp, realpath, writeFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { WorkspaceTargets } from "../../../packages/extension/build/configuration.js";
import { WorkspaceMachines } from "../../../packages/extension/build/machines.js";
import { host, Uri } from "./editor-host.mjs";
import { dependencyFixture } from "./dependency-fixture.mjs";
import { deferred } from "./helpers.mjs";

const messages = JSON.parse(await readFile(new URL("../../../contracts/development/v1/fixtures/machine-tools.json", import.meta.url)));
export const sha = bytes => "sha256:" + createHash("sha256").update(bytes).digest("hex");
export const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));
export async function until(predicate) {
  for (let i = 0; i < 600; i++) { if (await predicate()) return; await sleep(5); }
  assert.fail("machine state did not settle");
}
export async function project() {
  const path = await realpath(await mkdtemp(join(tmpdir(), "memdev-resolve [unit]-")));
  await writeFile(join(path, "machine.yaml"), "controlled machine one\n");
  await writeFile(join(path, "other.yaml"), "controlled machine two\n");
  const manifest = { version: 1, default_profile: "primary", profiles: {
    primary: { machine: "machine.yaml", roles: {} }, secondary: { machine: "other.yaml", roles: {} },
  } };
  await writeFile(join(path, "memdev.json"), JSON.stringify(manifest));
  return { path, manifest, folder: { uri: Uri.file(path), name: "same project name", index: 0 }, uri: Uri.file(path).toString() };
}
export function setup(t, projects, options = {}) {
  const h = host(projects.map(p => p.folder), options.host), targets = new WorkspaceTargets(h.vscode, h.context);
  const gates = [], clients = [], launches = [], timeline = [];
  const connect = async (launch, callOptions) => {
    assert.ok(!clients.some(client => client.cwd === launch.cwd && !client.reaped), "replacement waits for real cleanup");
    const id = clients.length + 1, f = dependencyFixture(Uri.file(launch.cwd).toString());
    const observers = new Set();
    const client = { id, cwd: launch.cwd, closed: false, reaped: false, calls: [],
      capabilities: structuredClone(messages.find(item => item.id === "capabilities-response-valid").value),
      serverInfo: { name: "controlled-client", version: "1" }, machine: undefined,
      onDidClose(callback) { if (this.closed) callback(); else observers.add(callback); return () => observers.delete(callback); },
      async call(name, request, callOptions = {}) {
        if (this.closed) throw new Error("connection closed");
        this.calls.push({ name, request, options: callOptions });
        const result = await options.call?.(this, name, request, callOptions);
        if (result) return result;
        if (name === "computwin_resolve_machine") {
          const contents = await readFile(fileURLToPath(request.source_uri));
          f.input.machine.source.uri = request.source_uri; f.input.machine.source.sha256 = sha(contents);
          f.input.machine.snapshot.session_id += "-" + id;
          f.input.machine.dependencies.count = 1;
          f.records.splice(0, f.records.length, { kind: "file", uri: request.source_uri, sha256: sha(contents), bytes: String(contents.length), roles: ["entry"] });
          this.machine = f.input.machine;
          return f.input.machine;
        }
        assert.equal(name, "computwin_list_dependencies");
        assert.equal(request.snapshot, this.machine.snapshot, "preserve the client-owned handle");
        return f.response(f.records);
      },
      async close() {
        if (this.closing) return this.closing;
        this.closed = true; timeline.push(["closing", id]);
        const callbacks = [...observers]; observers.clear(); for (const callback of callbacks) callback();
        return this.closing = Promise.resolve().then(async () => {
          await options.close?.(this);
          this.reaped = true; timeline.push(["reaped", id]);
        });
      },
    };
    launches.push({ ...launch, signal: callOptions.signal }); clients.push(client); timeline.push(["connected", id]);
    await options.connect?.(client, launch, callOptions);
    return client;
  };
  const machines = new WorkspaceMachines(h.vscode, targets, connect);
  for (const p of projects) h.settings(p.folder, { executable: process.execPath, args: [], environment: {} }, false);
  t.after(async () => {
    for (const gate of gates) gate.resolve();
    targets.dispose(); await machines.close().catch(() => {}); await targets.settled();
    await targets.publications.close();
    for (const p of projects) await rm(p.path, { recursive: true, force: true });
  });
  return { ...h, targets, machines, clients, launches, timeline,
    gate() { const gate = deferred(); gates.push(gate); return gate; },
    select: (p, profile = "primary") => targets.select({ workspaceUri: p.uri, profile }),
    resolve: (p, options) => machines.resolve(p.uri, options),
    command: p => h.commands.get("memdev.resolveMachine")(p && { workspaceUri: p.uri }),
  };
}
