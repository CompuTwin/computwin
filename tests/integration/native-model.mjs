import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { cp, readdir, readFile, rm, stat, writeFile } from "node:fs/promises";
import { basename, dirname, join } from "node:path";
import { promisify } from "node:util";

const exec = promisify(execFile);

export function nativeModelSeal(model) {
  return join(dirname(model), "trust", "model.sqlite.json");
}

export async function findNativeModel(output) {
  const entries = await readdir(output);
  const models = ["model.sqlite"].filter(name => entries.includes(name));
  assert.equal(models.length, 1, `expected one published model in ${output}`);
  const model = join(output, models[0]);
  for (const path of [model, nativeModelSeal(model)]) {
    const file = await stat(path);
    assert.ok(file.isFile() && file.size > 0, `expected a nonempty native artifact at ${path}`);
  }
  return model;
}

// Build with the real authoring toolchain, then remove all HDL inputs. Consumers
// must use only the emitted model and its independently captured integrity seal.
export async function buildNativeModel(config, inputs, name, { scope, outputName = name, checked = false } = {}) {
  const source = join(inputs, `${outputName}-source`), output = join(inputs, `${outputName}.graph`);
  await cp(join(config.COMPUTWIN_NATIVE_ROOT, "examples/designs", name), source, { recursive: true });
  if (scope) {
    assert.match(scope, /^[A-Za-z_][A-Za-z_0-9]*$/);
    const design = join(source, "design.v");
    const text = await readFile(design, "utf8");
    assert.ok(text.includes("module design;"));
    await writeFile(design, text.replace("module design;", "module fixture_top;") + `\nmodule design; fixture_top ${scope}(); endmodule\n`);
  }
  await exec(config.COMPUTWIN_BINARY, ["build", ...(checked ? ["--require-checked"] : []), join(source, "design.v"), "-o", output], { timeout: 90000 });
  const model = await findNativeModel(output);
  await rm(source, { recursive: true });
  return model;
}
