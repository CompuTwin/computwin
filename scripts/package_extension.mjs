// Local development delivery: compiled code and the locked runtime dependency closure.
import assert from 'node:assert/strict';
import { mkdir, readFile, writeFile, cp, readdir, realpath, stat } from 'node:fs/promises';
import { join, dirname, resolve, isAbsolute } from 'node:path';
import { fileURLToPath } from 'node:url';
import { createHash } from 'node:crypto';
const root = fileURLToPath(new URL('../', import.meta.url));
const destination = process.argv[2];
assert.ok(destination && isAbsolute(destination), 'Supply a fresh absolute package destination');
for (const name of ['viewer.pck', 'viewer.wasm', 'viewer.js']) {
  const asset = await stat(join(root, 'packages/extension/build/viewer', name)).catch(() => undefined);
  assert.ok(asset?.isFile() && asset.size > 0,
    `Complete Godot web export required before packaging: missing or empty ${name}; run scripts/desktop/export_web.py`);
}
await mkdir(destination); // Refuse replacement of any existing delivery.
const extension = join(destination, 'extension'); await mkdir(extension);
const packages = new Map();
const readPackage = async dir => JSON.parse(await readFile(join(dir, 'package.json'), 'utf8'));
async function findDependency(from, name) {
  for (let dir = from; ; dir = dirname(dir)) {
    const candidate = join(dir, 'node_modules', name);
    try { await stat(join(candidate, 'package.json')); return await realpath(candidate); }
    catch (error) { if (error.code !== 'ENOENT') throw error; }
    if (dirname(dir) === dir) throw new Error(`Missing installed runtime dependency ${name} from ${from}`);
  }
}
async function include(source, target, workspace = false) {
  const manifest = await readPackage(source);
  const previous = packages.get(manifest.name);
  if (previous) { assert.equal(previous.source, source, `Multiple installed versions of ${manifest.name}: preserve nested resolution before packaging`); return; }
  packages.set(manifest.name, { source, version: manifest.version });
  await mkdir(target, { recursive: true });
  if (workspace) {
    await cp(join(source, 'package.json'), join(target, 'package.json'));
    await cp(join(source, 'build'), join(target, 'build'), { recursive: true, dereference: true });
    if (manifest.name === '@memdev/core') await cp(join(source, 'capture.mjs'), join(target, 'capture.mjs'));
  } else {
    await cp(source, target, { recursive: true, dereference: true, filter: path => !path.slice(source.length).split('/').includes('node_modules') });
  }
  for (const name of Object.keys(manifest.dependencies ?? {}).sort()) {
    const dep = await findDependency(source, name);
    await include(dep, join(extension, 'node_modules', name), name.startsWith('@memdev/'));
  }
}
await include(resolve(root, 'packages/extension'), extension, true);
await cp(join(root, 'packages/extension/bootstrap.cjs'), join(extension, 'bootstrap.cjs'));
for (const license of ['LICENSE','LICENSE-MIT','LICENSE-APACHE']) await cp(join(root,license),join(extension,license));
await mkdir(join(extension, 'docs'));
await cp(join(root, 'docs/M3-architecture-and-capabilities.md'), join(extension, 'docs/M3-architecture-and-capabilities.md'));
const files = [];
async function inventory(dir, prefix = '') {
  for (const entry of (await readdir(dir, { withFileTypes: true })).sort((a,b) => a.name.localeCompare(b.name))) {
    const path = join(dir, entry.name), relative = prefix + entry.name;
    assert.equal(entry.isSymbolicLink(), false, relative);
    if (entry.isDirectory()) await inventory(path, relative + '/');
    else { assert.ok(entry.isFile(), relative); files.push({ path: relative, sha256: createHash('sha256').update(await readFile(path)).digest('hex') }); }
  }
}
await inventory(extension);
const { contractBundleIdentities } = await import(new URL('../packages/contracts/build/index.js', import.meta.url));
await writeFile(join(destination, 'receipt.json'), JSON.stringify({ kind: 'self-contained-development-extension', extension, packages: [...packages].map(([name, value]) => ({ name, ...value })), contractBundleIdentities, lock_sha256: createHash('sha256').update(await readFile(join(root, 'package-lock.json'))).digest('hex'), files }, null, 2) + '\n');
console.log(extension);
