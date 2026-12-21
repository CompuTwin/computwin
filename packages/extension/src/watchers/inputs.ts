import type * as VSCode from "vscode";
import { dirname, relative, isAbsolute, sep } from "node:path";
import { fileURLToPath } from "node:url";
import { validateContract } from "@memdev/contracts";

export interface WatchedInput { readonly uri: string; readonly kind: "file" | "directory" }
const fileUri = "https://computwin.invalid/contracts/memdev/v1/common.schema.json#/$defs/FileUri";
// Conservative matching on platforms where event casing can differ. Canonical
// filesystem identity and freshness must still be checked before publication.
const key = (path: string): string => process.platform === "linux" ? path : path.toLowerCase();
export const sameInputPath = (a: string, b: string): boolean => key(a) === key(b);
const contains = (parent: string, child: string): boolean => {
  const part = relative(key(parent), key(child));
  return part === "" || (!isAbsolute(part) && part !== ".." && !part.startsWith(`..${sep}`));
};

/** Literal URI filtering: filenames never become glob expressions. Watchers
 * provide notifications only; they do not establish a complete native closure.
 */
export class InputWatchSet implements VSCode.Disposable {
  #active: VSCode.Disposable[] = [];
  #generation: object | undefined;
  #closed = false;
  constructor(private readonly vscode: typeof VSCode, private readonly changed: (uri: VSCode.Uri) => void) {}

  replace(inputs: readonly WatchedInput[]): void {
    if (this.#closed) throw new Error("Input watchers are closed.");
    const paths = inputs.map(input => {
      if (input.kind !== "file" && input.kind !== "directory") throw new Error("Unknown input watcher kind.");
      validateContract(fileUri, input.uri);
      return { kind: input.kind, path: fileURLToPath(input.uri) };
    });
    const bases = new Set(paths.flatMap(input => input.kind === "directory" ? [input.path, dirname(input.path)] : [dirname(input.path)]));
    // Failed candidates must never share a token with a subsequent replacement.
    const generation = {}, candidate: VSCode.Disposable[] = [];
    const notify = (uri: VSCode.Uri): void => {
      if (this.#closed || generation !== this.#generation || uri.scheme !== "file") return;
      if (paths.some(input => sameInputPath(input.path, uri.fsPath)
        || contains(uri.fsPath, input.path)
        || (input.kind === "directory" && sameInputPath(dirname(uri.fsPath), input.path)))) this.changed(uri);
    };
    try {
      for (const base of bases) {
        const watcher = this.vscode.workspace.createFileSystemWatcher(new this.vscode.RelativePattern(this.vscode.Uri.file(base), "*"));
        candidate.push(watcher, watcher.onDidCreate(notify), watcher.onDidChange(notify), watcher.onDidDelete(notify));
      }
    } catch (error) { for (const disposable of [...candidate].reverse()) disposable.dispose(); throw error; }
    const previous = this.#active;
    this.#generation = generation; this.#active = candidate;
    for (const disposable of [...previous].reverse()) disposable.dispose();
  }
  dispose(): void {
    if (this.#closed) return;
    this.#closed = true; this.#generation = undefined;
    for (const disposable of [...this.#active].reverse()) disposable.dispose();
    this.#active = [];
  }
}
