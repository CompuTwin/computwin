import type { Node, Parser, Tree } from "@vscode/tree-sitter-wasm";
import { loadPythonParserAssets } from "./parserAssets.js";
import type { PythonSourceSnapshot } from "./source.js";

/** Nodes belong to one exact source capture; consumers must not retain them after disposal. */
export class PythonSyntaxSession {
  #tree: Tree | undefined;
  constructor(readonly source: PythonSourceSnapshot, private readonly parser: Parser, tree: Tree) { this.#tree = tree; }
  get root(): Node {
    if (!this.#tree) throw new Error("Python syntax session is disposed");
    return this.#tree.rootNode;
  }
  span(node: Node): Readonly<{ unit: "utf16_code_units"; start: number; end: number }> {
    if (!this.#tree || node.tree !== this.#tree) throw new Error("Node is not owned by this live syntax session");
    return this.source.span(node.startIndex, node.endIndex, "utf16_code_units");
  }
  dispose(): void {
    if (this.#tree) { this.#tree.delete(); this.#tree = undefined; this.parser.delete(); }
  }
}
export type PythonParseResult = { state: "supported" | "parse_error"; session: PythonSyntaxSession }
  | { state: "unavailable"; reason: string };

/** Full reparse per revision; no cached old tree can masquerade as current text. */
export async function parsePython(source: PythonSourceSnapshot, options: { grammarPath?: string; signal?: AbortSignal } = {}): Promise<PythonParseResult> {
  let parser: Parser | undefined;
  try {
    options.signal?.throwIfAborted();
    const assets = await loadPythonParserAssets(options.grammarPath);
    options.signal?.throwIfAborted();
    parser = new assets.runtime.Parser();
    parser.setLanguage(assets.language);
    const tree = parser.parse(source.text);
    if (!tree) throw new Error("Python parser returned no syntax tree");
    if (options.signal?.aborted) { tree.delete(); options.signal.throwIfAborted(); }
    const session = new PythonSyntaxSession(source, parser, tree);
    return { state: tree.rootNode.hasError ? "parse_error" : "supported", session };
  } catch (error) {
    parser?.delete();
    if (options.signal?.aborted) throw options.signal.reason;
    return { state: "unavailable", reason: error instanceof Error ? error.message : "Python parser initialization failed" };
  }
}
