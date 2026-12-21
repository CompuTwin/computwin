import { execFile } from "node:child_process";
import { createHash } from "node:crypto";
import { rmSync } from "node:fs";
import { mkdir, mkdtemp, readFile, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { promisify } from "node:util";
import { nativeModelSeal } from "../native-model.mjs";

const exec = promisify(execFile);
const fixtureCache = new Map();
let cacheRootPromise;

async function getCacheRoot() {
  if (!cacheRootPromise) {
    cacheRootPromise = mkdtemp(join(tmpdir(), "computwin-fixture-cache-")).then(dir => {
      process.once("exit", () => { try { rmSync(dir, { recursive: true, force: true }); } catch {} });
      return dir;
    });
  }
  return cacheRootPromise;
}

export function ensureFixtureModel(repo, name, binary = process.env.COMPUTWIN_BINARY ?? process.env.COMPUTWIN_BIN ?? join(repo, "target/debug/computwin")) {
  const key = `${repo}\0${binary}\0${name}`;
  if (!fixtureCache.has(key)) {
    fixtureCache.set(key, (async () => {
      const root = await getCacheRoot();
      const output = join(root, `${name}.graph`);
      const design = join(repo, "tests/fixtures/development-context/designs", name, "design.v");
      await exec(binary, ["build", design, "-o", output], { timeout: 90000 });
      return join(output, "model.sqlite");
    })());
  }
  return fixtureCache.get(key);
}

export const digest = bytes => createHash("sha256").update(bytes).digest("hex");

export function sqliteRevision(bytes, version) {
  const copy = Buffer.from(bytes);
  copy.writeUInt32BE(version >>> 0, 60);
  return copy;
}

export async function afterStateChange(subscribe, matches, trigger, signal) {
  signal.throwIfAborted();
  const observed = Promise.withResolvers();
  const subscription = subscribe(state => {
    try {
      if (matches(state)) observed.resolve();
    } catch (error) {
      observed.reject(error);
    }
  });
  const abort = () => observed.reject(signal.reason);
  signal.addEventListener("abort", abort, { once: true });
  try {
    await Promise.all([Promise.resolve().then(trigger), observed.promise]);
  } finally {
    subscription.dispose();
    signal.removeEventListener("abort", abort);
  }
}

export async function copySealedFixture(source, destination, bytes) {
  const seal = await readFile(nativeModelSeal(source));
  if (JSON.parse(seal).sha256 !== digest(bytes)) throw new Error("Fixture bytes differ from their seal.");
  const sealedPath = nativeModelSeal(destination);
  await mkdir(dirname(sealedPath), { recursive: true });
  await writeFile(destination, bytes);
  await writeFile(sealedPath, seal);
}

export async function saveSealedRevision(destination, bytes) {
  const sealPath = nativeModelSeal(destination);
  const seal = JSON.parse(await readFile(sealPath));
  const sha = digest(bytes);
  const updated = { ...seal, sha256: sha, ...(seal.model_id ? { model_id: `sha256:${sha}` } : {}) };
  await writeFile(destination, bytes);
  await writeFile(sealPath, JSON.stringify(updated));
}
