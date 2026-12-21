import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { mkdtemp, mkdir, realpath, rm, symlink, unlink, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import test from "node:test";
import { ContractError } from "@memdev/contracts";
import {
  ConfigurationError, loadManifest, parseManifest, resolveBindingSource,
  resolveProfileMachine, selectProfile, verifyManifest,
} from "@memdev/core";

const uri = path => pathToFileURL(path).href;
const sha = bytes => `sha256:${createHash("sha256").update(bytes).digest("hex")}`;
const docUri = "file:///workspace/memdev.json";
const byCode = code => error => error instanceof ConfigurationError && error.code === code;
const value = () => ({
  version: 1, default_profile: "local",
  profiles: {
    local: { machine: "machines/local.yaml", roles: { worker: { kind: "device", path: "Lab.A.host" } } },
    remote: { machine: "machines/remote.yaml", roles: { worker: { kind: "device", path: "Lab.B.host" } } },
  },
  bindings: [{ id: "source", source: { file: "src/example.unknown" }, intent: { target_role: "worker", access: "sequential" } }],
});
async function scratch(t) {
  const root = await realpath(await mkdtemp(join(tmpdir(), "memdev-manifest-")));
  t.after(() => rm(root, { recursive: true, force: true }));
  return root;
}
async function project(root, name, contents = value()) {
  const path = join(root, name);
  await mkdir(join(path, "machines"), { recursive: true });
  await mkdir(join(path, "src"));
  // Opaque file contents: this suite verifies configuration/path handling, not
  // native machine parsing or language extraction.
  await writeFile(join(path, "machines/local.yaml"), "local path fixture\n");
  await writeFile(join(path, "machines/remote.yaml"), "remote path fixture\n");
  await writeFile(join(path, "src/example.unknown"), "source path fixture\n");
  await writeFile(join(path, "memdev.json"), JSON.stringify(contents));
  return path;
}
const selected = (configuration, name) => selectProfile(configuration.workspace_uri, configuration.manifest, name);

test("strict manifest parsing agrees with all 23 independent manifest cases", () => {
  const corpus = JSON.parse(readFileSync(new URL("../../../contracts/memdev/v1/fixtures/cases.json", import.meta.url), "utf8"))
    .filter(item => item.schema === "manifest.schema.json");
  assert.equal(corpus.length, 23, "review new contract cases before changing the count");
  for (const item of corpus) {
    const json = item.json ?? JSON.stringify(item.value);
    if (item.valid) {
      const actual = parseManifest(json, docUri);
      assert.equal(actual.revision.sha256, sha(json), item.id);
      assert.deepEqual(JSON.parse(JSON.stringify(actual.value)), item.value, item.id);
    } else {
      assert.throws(() => parseManifest(json, docUri), error => error instanceof ContractError
        && (item.failure_stage === undefined || error.stage === item.failure_stage), item.id);
    }
  }
});

test("capture hashes original JSON whitespace and UTF-8 bytes without normalization", async t => {
  const root = await scratch(t), directory = await project(root, "project");
  const contents = value();
  contents.bindings[0].id = "example-😀";
  const raw = ` \r\n${JSON.stringify(contents, null, 2).replaceAll("\n", "\r\n")}\t`;
  await writeFile(join(directory, "memdev.json"), raw);
  const configuration = await loadManifest({ workspaceRoot: directory });
  assert.equal(configuration.manifest.revision.sha256, sha(Buffer.from(raw)));
  assert.notEqual(configuration.manifest.revision.sha256, sha(JSON.stringify(contents)));
  assert.equal(configuration.manifest.revision.uri, uri(join(directory, "memdev.json")));
  assert.equal(configuration.workspace_uri, uri(directory));
  assert.equal(configuration.base_directory_uri, uri(directory));
  assert.throws(() => { configuration.manifest.value.profiles.local.machine = "other"; }, TypeError);
  assert.throws(() => { configuration.allowed_root_uris.push("file:///elsewhere"); }, TypeError);
});

test("file capture preserves strict duplicate-key and fractional-number rejection", async t => {
  const root = await scratch(t), directory = await project(root, "project");
  const json = JSON.stringify(value());
  for (const raw of [json.replace('"version":1', '"version":1,"version":1'), json.replace('"version":1', '"version":1.00000000000000000001')]) {
    await writeFile(join(directory, "memdev.json"), raw);
    await assert.rejects(loadManifest({ workspaceRoot: directory }), ContractError);
  }
});

test("manifest version 1 is read and any other version is rejected", () => {
  assert.equal(parseManifest(JSON.stringify(value()), docUri).value.version, 1);
  for (const version of [0, 2, 7]) {
    assert.throws(() => parseManifest(JSON.stringify({ ...value(), version }), docUri), ContractError);
  }
});

test("malformed UTF-8 and a BOM fail while escaped JSON data remains contract-compatible", async t => {
  const root = await scratch(t), directory = await project(root, "project");
  await writeFile(join(directory, "memdev.json"), Buffer.from([0x7b, 0xff, 0x7d]));
  await assert.rejects(loadManifest({ workspaceRoot: directory }), byCode("INVALID_UTF8"));
  await writeFile(join(directory, "memdev.json"), '\ufeff' + JSON.stringify(value()));
  await assert.rejects(loadManifest({ workspaceRoot: directory }), ContractError);
  const contents = value();
  contents.bindings[0].id = "unpaired-\ud800";
  const escaped = JSON.stringify(contents);
  assert.equal(parseManifest(escaped, docUri).value.bindings[0].id, contents.bindings[0].id);
  assert.throws(() => parseManifest(escaped.replace('\\ud800', '\ud800'), docUri), byCode("INVALID_UTF8"));
});

test("manifest maxBytes and maxDepth limits reject oversized or deeply nested manifests", async t => {
  const root = await scratch(t), directory = await project(root, "project");
  const raw = JSON.stringify(value()), bytes = Buffer.byteLength(raw);
  assert.equal((await loadManifest({ workspaceRoot: directory, limits: { maxBytes: bytes } })).manifest.value.version, 1);
  await assert.rejects(loadManifest({ workspaceRoot: directory, limits: { maxBytes: bytes - 1 } }), byCode("MANIFEST_TOO_LARGE"));
  assert.throws(() => parseManifest(raw, docUri, { maxBytes: bytes - 1 }), byCode("MANIFEST_TOO_LARGE"));
  await assert.rejects(loadManifest({ workspaceRoot: directory, limits: { maxDepth: 2 } }), ContractError);
  for (const maxBytes of [0, -1, 1.5, Infinity, Number.MAX_SAFE_INTEGER + 1]) {
    await assert.rejects(loadManifest({ workspaceRoot: directory, limits: { maxBytes } }), byCode("INVALID_CONFIGURATION"));
  }
});

test("profile choices are explicit and independent across workspace roots", async t => {
  const root = await scratch(t);
  const a = await project(root, "a"), b = await project(root, "b");
  const [first, second] = await Promise.all([loadManifest({ workspaceRoot: a }), loadManifest({ workspaceRoot: b })]);
  const local = selected(first), remote = selected(first, "remote"), other = selected(second);
  assert.equal(local.profile, "local");
  assert.equal(remote.roles.worker.path, "Lab.B.host");
  assert.equal(local.roles.worker.path, "Lab.A.host");
  const answers = await Promise.all([
    resolveProfileMachine(first, remote), resolveProfileMachine(second, other), resolveProfileMachine(first, local),
  ]);
  assert.deepEqual(answers.map(answer => answer.source_uri), [uri(join(a, "machines/remote.yaml")), uri(join(b, "machines/local.yaml")), uri(join(a, "machines/local.yaml"))]);
  assert.equal(answers[0].selection, remote);
  assert.equal(Object.hasOwn(remote, "snapshot"), false);
  assert.throws(() => selected(first, "LOCAL"), byCode("PROFILE_NOT_FOUND"));
  await assert.rejects(resolveProfileMachine(second, local), byCode("SELECTION_MISMATCH"));
});

test("selection cannot be copied, transplanted or reused after reloading the manifest", async t => {
  const root = await scratch(t), path = await project(root, "project");
  const first = await loadManifest({ workspaceRoot: path }), selection = selected(first);
  await assert.rejects(resolveProfileMachine(first, { ...selection }), byCode("SELECTION_MISMATCH"));
  const reloaded = await loadManifest({ workspaceRoot: path });
  assert.equal(reloaded.manifest.revision.sha256, first.manifest.revision.sha256);
  await assert.rejects(resolveProfileMachine(reloaded, selection), byCode("SELECTION_MISMATCH"));
  const foreign = selectProfile("file:///another-workspace", first.manifest);
  await assert.rejects(resolveProfileMachine(first, foreign), byCode("SELECTION_MISMATCH"));
  assert.throws(() => selectProfile(first.workspace_uri, { ...first.manifest }), byCode("UNOWNED_MANIFEST"));
  await assert.rejects(verifyManifest({ ...first }), byCode("INVALID_CONFIGURATION"));
});

test("unmapped and wrong-kind roles survive loading for later binding diagnostics", async t => {
  const root = await scratch(t), contents = value();
  contents.profiles.local.roles.worker = { kind: "fabric_port", device_path: "Lab.A.host", bank: "ports", path: "Lab.A.host.eth0" };
  contents.profiles.remote.roles = {};
  const directory = await project(root, "project", contents);
  const configuration = await loadManifest({ workspaceRoot: directory });
  assert.equal(selected(configuration).roles.worker.kind, "fabric_port");
  assert.deepEqual(Object.keys(selected(configuration, "remote").roles), []);
  assert.equal(configuration.manifest.value.bindings[0].intent.target_role, "worker");
});

test("profile names resembling object prototype properties are exact data", () => {
  const contents = value();
  contents.profiles = Object.fromEntries([["__proto__", contents.profiles.local], ["constructor", contents.profiles.remote]]);
  contents.default_profile = "__proto__";
  const manifest = parseManifest(JSON.stringify(contents), docUri);
  assert.equal(selectProfile("file:///workspace", manifest).profile, "__proto__");
  assert.equal(selectProfile("file:///workspace", manifest, "constructor").roles.worker.path, "Lab.B.host");
  assert.throws(() => selectProfile("file:///workspace", manifest, "toString"), byCode("PROFILE_NOT_FOUND"));
});

test("missing inactive references do not discard a valid project", async t => {
  const root = await scratch(t), contents = value();
  contents.profiles.remote.machine = "../offline/machine.yaml";
  contents.bindings.push({ id: "offline-source", source: { file: "later.py" }, intent: { target_role: "worker" } });
  const directory = await project(root, "project", contents);
  const configuration = await loadManifest({ workspaceRoot: directory });
  assert.equal((await resolveProfileMachine(configuration, selected(configuration))).source_uri, uri(join(directory, "machines/local.yaml")));
  assert.equal((await resolveBindingSource(configuration, "source")).binding.source.file, "src/example.unknown");
  await assert.rejects(resolveProfileMachine(configuration, selected(configuration, "remote")), byCode("PATH_UNAVAILABLE"));
  await assert.rejects(resolveBindingSource(configuration, "offline-source"), byCode("PATH_UNAVAILABLE"));
});

test("relative paths use the manifest directory, not the working directory or workspace root", async t => {
  const root = await scratch(t), directory = await project(root, "project");
  const configDir = join(directory, "config");
  await mkdir(configDir);
  const contents = value();
  contents.profiles.local.machine = "../machines/local.yaml";
  contents.bindings[0].source.file = "../src/example.unknown";
  await writeFile(join(configDir, "project.json"), JSON.stringify(contents));
  const configuration = await loadManifest({ workspaceRoot: directory, manifestPath: join(configDir, "project.json") });
  assert.equal((await resolveProfileMachine(configuration, selected(configuration))).source_uri, uri(join(directory, "machines/local.yaml")));
  const source = await resolveBindingSource(configuration, "source");
  assert.equal(source.source_uri, uri(join(directory, "src/example.unknown")));
  assert.equal(source.location.uri, uri(join(configDir, "project.json")));
  assert.equal(source.location.sha256, configuration.manifest.revision.sha256);
  assert.deepEqual(source.location.selector, { collection: "bindings", index: 0 });
});

test("punctuation, percent sequences, variables, tilde and wildcards are literal filenames", async t => {
  const root = await scratch(t), contents = value();
  contents.profiles.local.machine = "machines/[prod] $NAME ~ #?%2f*.yaml";
  contents.bindings[0].source.file = "src/[x] $HOME ~ #?%2e%2e*.c";
  const directory = await project(root, "project", contents);
  await writeFile(join(directory, contents.profiles.local.machine), "literal machine");
  await writeFile(join(directory, contents.bindings[0].source.file), "literal source");
  const configuration = await loadManifest({ workspaceRoot: directory });
  assert.equal((await resolveProfileMachine(configuration, selected(configuration))).source_uri, uri(join(directory, contents.profiles.local.machine)));
  assert.equal((await resolveBindingSource(configuration, "source")).source_uri, uri(join(directory, contents.bindings[0].source.file)));
  await assert.rejects(resolveBindingSource(configuration, "SOURCE"), byCode("BINDING_NOT_FOUND"));
});

test("parent references require an explicitly allowed canonical root", async t => {
  const root = await scratch(t), contents = value();
  contents.profiles.local.machine = "../shared/model.yaml";
  const directory = await project(root, "project", contents);
  await mkdir(join(root, "shared"));
  await writeFile(join(root, "shared/model.yaml"), "shared model");
  const restricted = await loadManifest({ workspaceRoot: directory });
  await assert.rejects(resolveProfileMachine(restricted, selected(restricted)), byCode("PATH_OUTSIDE_ROOTS"));
  const permitted = await loadManifest({ workspaceRoot: directory, allowedRoots: [directory, join(root, "shared")] });
  assert.equal((await resolveProfileMachine(permitted, selected(permitted))).source_uri, uri(join(root, "shared/model.yaml")));
});

test("canonical containment rejects symlink escapes and directory-prefix siblings", async t => {
  const root = await scratch(t), directory = await project(root, "project");
  const sibling = await project(root, "project-other");
  const contents = value();
  contents.profiles.local.machine = "alias.yaml";
  await writeFile(join(directory, "memdev.json"), JSON.stringify(contents));
  await symlink(join(sibling, "machines/local.yaml"), join(directory, "alias.yaml"));
  const configuration = await loadManifest({ workspaceRoot: directory });
  await assert.rejects(resolveProfileMachine(configuration, selected(configuration)), byCode("PATH_OUTSIDE_ROOTS"));
  await assert.rejects(loadManifest({ workspaceRoot: directory, manifestPath: join(sibling, "memdev.json") }), byCode("PATH_OUTSIDE_ROOTS"));
});

test("symlink/../file follows filesystem semantics before containment", async t => {
  const root = await scratch(t), contents = value();
  contents.profiles.local.machine = "link/../model.yaml";
  const directory = await project(root, "project", contents);
  await mkdir(join(directory, "deep/inner"), { recursive: true });
  await writeFile(join(directory, "deep/model.yaml"), "correct target");
  await writeFile(join(directory, "model.yaml"), "wrong lexical target");
  await symlink(join(directory, "deep/inner"), join(directory, "link"));
  const configuration = await loadManifest({ workspaceRoot: directory });
  assert.equal((await resolveProfileMachine(configuration, selected(configuration))).source_uri, uri(join(directory, "deep/model.yaml")));
  await mkdir(join(root, "outside/deep"), { recursive: true });
  await writeFile(join(root, "outside/model.yaml"), "outside target");
  await unlink(join(directory, "link"));
  await symlink(join(root, "outside/deep"), join(directory, "link"));
  await assert.rejects(resolveProfileMachine(configuration, selected(configuration)), byCode("PATH_OUTSIDE_ROOTS"));
});

test("symlinked manifests default to the canonical directory and preserve explicit overrides", async t => {
  const root = await scratch(t), first = await project(root, "first"), second = await project(root, "second");
  await unlink(join(first, "memdev.json"));
  await symlink(join(second, "memdev.json"), join(first, "memdev.json"));
  const options = { workspaceRoot: first, allowedRoots: [first, second] };
  const defaultConfiguration = await loadManifest(options);
  assert.equal(defaultConfiguration.relative_path_base, "canonical");
  assert.equal(defaultConfiguration.base_directory_uri, uri(second));
  assert.equal((await resolveProfileMachine(defaultConfiguration, selected(defaultConfiguration))).source_uri, uri(join(second, "machines/local.yaml")));
  await assert.rejects(loadManifest({ workspaceRoot: first }), byCode("PATH_OUTSIDE_ROOTS"));
  for (const [relativePathBase, base] of [["canonical", second], ["requested", first]]) {
    const configuration = await loadManifest({ ...options, relativePathBase });
    assert.equal(configuration.manifest.revision.uri, uri(join(second, "memdev.json")));
    assert.equal(configuration.base_directory_uri, uri(base));
    assert.equal((await resolveProfileMachine(configuration, selected(configuration))).source_uri, uri(join(base, "machines/local.yaml")));
  }
});

test("symlinked workspace roots retain canonical identity and are rechecked", async t => {
  const root = await scratch(t), first = await project(root, "first"), second = await project(root, "second");
  const alias = join(root, "alias");
  await symlink(first, alias);
  const configuration = await loadManifest({ workspaceRoot: alias });
  assert.equal(configuration.workspace_uri, uri(first));
  assert.equal((await resolveProfileMachine(configuration, selected(configuration))).source_uri, uri(join(first, "machines/local.yaml")));
  await unlink(alias);
  await symlink(second, alias);
  await assert.rejects(verifyManifest(configuration), byCode("ROOT_CHANGED"));
});

test("retargeting a manifest alias invalidates identity even when both files have identical bytes", async t => {
  const root = await scratch(t), first = await project(root, "first"), second = await project(root, "second");
  const third = await project(root, "third");
  const alias = join(first, "linked.json");
  await symlink(join(second, "memdev.json"), alias);
  const configuration = await loadManifest({
    workspaceRoot: first, manifestPath: alias, allowedRoots: [first, second, third], relativePathBase: "canonical",
  });
  await unlink(alias);
  await symlink(join(third, "memdev.json"), alias);
  await assert.rejects(verifyManifest(configuration), byCode("MANIFEST_CHANGED"));
});

test("machine aliases are resolved again on each use", async t => {
  const root = await scratch(t), contents = value();
  contents.profiles.local.machine = "alias.yaml";
  const directory = await project(root, "project", contents), alias = join(directory, "alias.yaml");
  await symlink(join(directory, "machines/local.yaml"), alias);
  const configuration = await loadManifest({ workspaceRoot: directory }), selection = selected(configuration);
  assert.equal((await resolveProfileMachine(configuration, selection)).source_uri, uri(join(directory, "machines/local.yaml")));
  await unlink(alias);
  await symlink(join(directory, "machines/remote.yaml"), alias);
  assert.equal((await resolveProfileMachine(configuration, selection)).source_uri, uri(join(directory, "machines/remote.yaml")));
});

test("changing an allowed-root alias cannot silently widen captured permissions", async t => {
  const root = await scratch(t), directory = await project(root, "project");
  await mkdir(join(root, "other"));
  const alias = join(root, "allowed");
  await symlink(directory, alias);
  const configuration = await loadManifest({ workspaceRoot: directory, allowedRoots: [alias] });
  await unlink(alias);
  await symlink(root, alias);
  await assert.rejects(resolveProfileMachine(configuration, selected(configuration)), byCode("ROOT_CHANGED"));
});

test("edits and invalid replacements invalidate captured choices before file resolution", async t => {
  const root = await scratch(t), directory = await project(root, "project");
  const configuration = await loadManifest({ workspaceRoot: directory }), selection = selected(configuration);
  const contents = value();
  contents.profiles.local.roles.worker.path = "Lab.C.host";
  await writeFile(join(directory, "memdev.json"), JSON.stringify(contents));
  await assert.rejects(resolveProfileMachine(configuration, selection), byCode("MANIFEST_CHANGED"));
  const reloaded = await loadManifest({ workspaceRoot: directory });
  assert.equal(selected(reloaded).roles.worker.path, "Lab.C.host");
  await writeFile(join(directory, "memdev.json"), "{");
  await assert.rejects(resolveBindingSource(reloaded, "source"), byCode("MANIFEST_CHANGED"));
  await assert.rejects(loadManifest({ workspaceRoot: directory }), ContractError);
});

test("invalid host configuration and directories cannot become file references", async t => {
  const root = await scratch(t), directory = await project(root, "project");
  for (const options of [
    { workspaceRoot: "relative" }, { workspaceRoot: directory, manifestPath: "relative.json" },
    { workspaceRoot: directory, allowedRoots: [] }, { workspaceRoot: directory, allowedRoots: ["relative"] },
    { workspaceRoot: directory, relativePathBase: "automatic" },
  ]) await assert.rejects(loadManifest(options), byCode("INVALID_CONFIGURATION"));
  await assert.rejects(loadManifest({ workspaceRoot: directory, manifestPath: join(directory, "src") }), byCode("NOT_A_FILE"));
  const contents = value();
  contents.profiles.local.machine = "machines";
  await writeFile(join(directory, "memdev.json"), JSON.stringify(contents));
  const configuration = await loadManifest({ workspaceRoot: directory });
  await assert.rejects(resolveProfileMachine(configuration, selected(configuration)), byCode("NOT_A_FILE"));
});

test("a FIFO manifest is rejected without waiting for a writer", { skip: process.platform === "win32" ? "POSIX special-file check" : false, timeout: 3000 }, async t => {
  const root = await scratch(t), directory = await project(root, "project");
  const fifo = join(directory, "manifest.fifo");
  execFileSync("mkfifo", [fifo]);
  await assert.rejects(loadManifest({ workspaceRoot: directory, manifestPath: fifo }), byCode("NOT_A_FILE"));
});
