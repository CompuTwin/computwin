import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import { activate, deactivate } from "../../../packages/extension/build/extension.js";
import { host, CancellationTokenSource } from "../../unit/freshness/editor-host.mjs";
import { validateContract } from "../../../packages/contracts/build/index.js";

const name = "memdev_get_code_context";
const responseSchema = "https://computwin.invalid/contracts/memdev/v1/code-context.response.schema.json";

function using(t) {
  const h = host(), tools = new Map();
  h.vscode.LanguageModelTextPart = class { constructor(value) { this.value = value; } };
  h.vscode.LanguageModelToolResult = class { constructor(content) { this.content = content; } };
  h.vscode.lm.registerTool = (id, implementation) => {
    tools.set(id, implementation); return { dispose() { tools.delete(id); } };
  };
  activate(h.vscode, h.context);
  t.after(async () => { await deactivate(); for (const item of h.context.subscriptions.toReversed()) item.dispose(); });
  return { ...h, tools };
}

test("activation registers the contributed language-neutral code-context tool", async t => {
  const h = using(t);
  assert.ok(h.tools.has(name), "missing registered AI code-context tool");
  const manifest = JSON.parse(await readFile(new URL("../../../packages/extension/package.json", import.meta.url)));
  const contribution = manifest.contributes.languageModelTools?.find(tool => tool.name === name);
  assert.ok(contribution, "missing agent-discoverable contribution");
  assert.equal(contribution.canBeReferencedInPrompt, true);
  assert.deepEqual(contribution.inputSchema.required, ["contract_version", "source_uri"]);
});

test("invalid input returns an explicit contract error through the tool API", async t => {
  const h = using(t), tool = h.tools.get(name);
  assert.ok(tool, "missing registered AI code-context tool");
  const cancellation = new CancellationTokenSource(); t.after(() => cancellation.dispose());
  const result = await tool.invoke({ input: { contract_version: 1, source_uri: "https://example.com/source.c" } }, cancellation.token);
  assert.equal(result.content.length, 1);
  const response = JSON.parse(result.content[0].value); validateContract(responseSchema, response);
  assert.equal(response.status, "error"); assert.equal(response.error.code, "INVALID_ARGUMENT");
});

test("pre-cancelled invocation returns cancellation without resolving or retaining context", async t => {
  const h = using(t), cancellation = new CancellationTokenSource(); cancellation.cancel(); t.after(() => cancellation.dispose());
  const response = JSON.parse((await h.tools.get(name).invoke({ input: { contract_version: 1, source_uri: "file:///tmp/source.c" } }, cancellation.token)).content[0].value);
  validateContract(responseSchema, response); assert.equal(response.error.code, "CANCELLED");
  assert.equal(h.providers.size, 1); assert.equal(h.writes.length, 0);
});

test("untrusted requests and sources outside open workspaces fail explicitly", async t => {
  const h = using(t), cancellation = new CancellationTokenSource(); t.after(() => cancellation.dispose());
  const invoke = async () => JSON.parse((await h.tools.get(name).invoke({ input: { contract_version: 1, source_uri: "file:///tmp/source.c" } }, cancellation.token)).content[0].value);
  assert.equal((await invoke()).error.code, "WORKSPACE_NOT_FOUND");
  h.vscode.workspace.isTrusted = false; assert.equal((await invoke()).error.code, "MACHINE_UNAVAILABLE");
});
