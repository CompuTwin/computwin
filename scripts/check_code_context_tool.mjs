// Keep the agent-discoverable input schema bound to the frozen public contract.
import assert from "node:assert/strict";
import { readFile, writeFile } from "node:fs/promises";
const root = new URL("../", import.meta.url), documents = new Map();
for (const path of ["contracts/memdev/v1/code-context.request.schema.json", "contracts/memdev/v1/common.schema.json", "contracts/development/v1/common.schema.json"]) {
  const document = JSON.parse(await readFile(new URL(path, root))); documents.set(document.$id, document);
}
function expand(value, document) {
  if (Array.isArray(value)) return value.map(item => expand(item, document));
  if (!value || typeof value !== "object") return value;
  if (value.$ref) {
    const url = new URL(value.$ref, document.$id), fragment = url.hash.slice(1); url.hash = "";
    const target = documents.get(url.href); assert.ok(target, `Unmapped schema ${url.href}`);
    const referred = fragment.split("/").slice(1).reduce((node, key) => node[key.replaceAll("~1", "/").replaceAll("~0", "~")], target);
    return { ...expand(referred, target), ...expand(Object.fromEntries(Object.entries(value).filter(([key]) => key !== "$ref")), document) };
  }
  return Object.fromEntries(Object.entries(value).filter(([key]) => !["$schema", "$id", "title"].includes(key)).map(([key, item]) => [key, expand(item, document)]));
}
const request = documents.get("https://computwin.invalid/contracts/memdev/v1/code-context.request.schema.json");
const schema = expand(request, request), path = new URL("packages/extension/package.json", root), manifest = JSON.parse(await readFile(path));
const tool = manifest.contributes.languageModelTools?.find(tool => tool.name === "memdev_get_code_context"); assert.ok(tool);
if (process.argv.slice(2).length === 1 && process.argv[2] === "--write") {
  tool.inputSchema = schema; await writeFile(path, JSON.stringify(manifest, null, 2) + "\n");
} else {
  assert.equal(process.argv.length, 2, "Only --write is accepted"); assert.deepEqual(tool.inputSchema, schema);
  console.log("PASS: registered tool input schema matches the public request contract");
}
