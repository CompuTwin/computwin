import { createRequire } from "node:module";
import type * as TreeSitter from "@vscode/tree-sitter-wasm";

const require = createRequire(import.meta.url);
// The published package supplies its matched JS runtime and Python WASM.
export const parserAssetIdentity = Object.freeze({ package: "@vscode/tree-sitter-wasm", version: "0.3.1", grammar: "tree-sitter-python.wasm" });
let initialization: Promise<void> | undefined;
let language: Promise<TreeSitter.Language> | undefined;
export async function loadPythonParserAssets(grammarPath?: string): Promise<{ runtime: typeof TreeSitter; language: TreeSitter.Language }> {
  // Keep asset loading inside the explicit operation so missing runtime assets
  // become an unavailable parse result rather than an adapter import failure.
  const runtime = require("@vscode/tree-sitter-wasm") as typeof TreeSitter;
  initialization ??= runtime.Parser.init().catch(error => { initialization = undefined; throw error; });
  await initialization;
  const load = () => runtime.Language.load(grammarPath ?? require.resolve("@vscode/tree-sitter-wasm/wasm/tree-sitter-python.wasm"));
  if (grammarPath !== undefined) return { runtime, language: await load() };
  language ??= load().catch(error => { language = undefined; throw error; });
  return { runtime, language: await language };
}
