import type * as VSCode from "vscode";
import { createHash } from "node:crypto";
import { constants, lstatSync, realpathSync, type BigIntStats } from "node:fs";
import { lstat, open, realpath } from "node:fs/promises";
import { basename, isAbsolute, relative, sep } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import type { RtCommonSourceReference } from "@memdev/contracts";
import type { WorkspaceTargets } from "../configuration.js";
import type { HardwareSelection } from "../machineTree/tree.js";
import type { MachineDetail } from "./report.js";

/** A navigable reference: location-free materialized evidence names no file. */
type Reference = Readonly<{ uri: string; sha256: string } & {
  selector: Readonly<{ collection: string; index: string | number; path?: string }>;
  span?: Readonly<{ unit: "utf16_code_units"; start: number; end: number }>;
}>;
export interface MachineSourceContext { readonly selection: HardwareSelection; readonly references: readonly Reference[] }
interface Job { uri: VSCode.Uri; context: MachineSourceContext; controller: AbortController; finished: Promise<VSCode.Uri | undefined> }
const message = (error: unknown): string => String(error instanceof Error ? error.message : error).replace(/[\u0000-\u001f\u007f]/g, " ").slice(0, 2048);
const selector = (ref: Reference): string =>
  `${JSON.stringify(ref.selector.collection)}[${JSON.stringify(ref.selector.index)}]${ref.selector.path === undefined ? "" : ` at ${JSON.stringify(ref.selector.path)}`}`;

/** Retain only v1 reference fields; additive output fields never become commands. */
export function machineSourceReferences(reply: MachineDetail): readonly Reference[] {
  // Every Evidence of the record is stated once; properties only name an entry.
  return sourceReferences(reply.detail.evidence.flatMap(evidence => evidence.source_refs));
}
export function sourceReferences(refs: readonly RtCommonSourceReference[]): readonly Reference[] {
  const unique = new Map<string, Reference>();
  for (const ref of refs) {
    // A location-free reference (`"evidence": "materialized"`) has no file to open.
    if (typeof ref.uri !== "string") continue;
    const value: Reference = Object.freeze({ uri: ref.uri, sha256: ref.sha256,
      selector: Object.freeze({ collection: ref.selector.collection, index: ref.selector.index,
        ...(ref.selector.path === undefined ? {} : { path: ref.selector.path }) }),
      ...(ref.span ? { span: Object.freeze({ unit: ref.span.unit, start: ref.span.start, end: ref.span.end }) } : {}),
    });
    unique.set(JSON.stringify(value), value);
  }
  return Object.freeze([...unique.values()]);
}

function sameFile(a: BigIntStats, b: BigIntStats): boolean {
  return a.isFile() && b.isFile() && a.dev === b.dev && a.ino === b.ino && a.size === b.size
    && a.mtimeNs === b.mtimeNs && a.ctimeNs === b.ctimeNs;
}

export async function captureMachineSource(ref: Readonly<{ uri: string; sha256: string }>, roots: readonly string[],
  signal: AbortSignal): Promise<{ readonly text: string; readonly current: () => boolean }> {
  signal.throwIfAborted();
  const path = fileURLToPath(ref.uri), canonical = await realpath(path);
  if (pathToFileURL(canonical).href !== ref.uri) throw new Error("Source reference must identify its canonical file path.");
  if (!roots.some(uri => {
    const part = relative(fileURLToPath(uri), canonical);
    return part === "" || (!isAbsolute(part) && part !== ".." && !part.startsWith(`..${sep}`));
  })) throw new Error("Source reference is outside the selected allowed roots. External artifact navigation is not configured.");
  signal.throwIfAborted();
  const file = await open(canonical, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK);
  try {
    const before = await file.stat({ bigint: true });
    if (!before.isFile()) throw new Error("Source reference must identify a regular file.");
    const parts: Buffer[] = [], buffer = Buffer.alloc(65_536); let size = 0;
    while (true) {
      signal.throwIfAborted();
      const { bytesRead } = await file.read(buffer, 0, buffer.length, null);
      if (!bytesRead) break;
      size += bytesRead;
      parts.push(Buffer.from(buffer.subarray(0, bytesRead)));
    }
    const after = await file.stat({ bigint: true });
    if (!sameFile(before, after) || BigInt(size) !== after.size || await realpath(path) !== canonical
      || !sameFile(after, await lstat(canonical, { bigint: true }))) throw new Error("Source file changed during navigation.");
    signal.throwIfAborted();
    const bytes = Buffer.concat(parts, size);
    if (`sha256:${createHash("sha256").update(bytes).digest("hex")}` !== ref.sha256) throw new Error("Source file no longer matches the native reference hash.");
    // Retain a BOM in the decoded string. If VS Code strips it or changes EOLs,
    // this comparison cannot authorize applying the original native offsets.
    return Object.freeze({ text: new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(bytes), current: () => {
      try { return !signal.aborted && realpathSync(path) === canonical && sameFile(after, lstatSync(canonical, { bigint: true })); }
      catch { return false; }
    } });
  } finally { await file.close(); }
}

/** Navigation is authorized by a retained, current detail report, never by a
 * caller-supplied file URI. The report owner revokes contexts on invalidation.
 */
export class MachineSources implements VSCode.Disposable {
  #jobs = new Set<Job>();
  #closed = false;
  readonly #command: VSCode.Disposable;
  constructor(private readonly vscode: typeof VSCode, private readonly targets: WorkspaceTargets,
    private readonly current: (uri: VSCode.Uri) => MachineSourceContext | undefined) {
    this.#command = vscode.commands.registerCommand("memdev.openMachineSource", (uri?: unknown) => this.open(uri));
  }
  #guard(job: Job): void {
    job.controller.signal.throwIfAborted();
    if (this.#closed || !this.vscode.workspace.isTrusted || this.current(job.uri) !== job.context) throw new Error("Source navigation is no longer current.");
  }
  invalidate(): void {
    for (const job of [...this.#jobs]) if (this.current(job.uri) !== job.context) job.controller.abort(new Error("Source navigation superseded by changed machine details."));
  }
  async open(input?: unknown): Promise<VSCode.Uri | undefined> {
    try {
      const uri = input === undefined ? this.vscode.window.activeTextEditor?.document.uri : input;
      const context = uri instanceof this.vscode.Uri ? this.current(uri) : undefined;
      if (this.#closed || !this.vscode.workspace.isTrusted || !context) throw new Error("Open a current CompuTwin entity detail document to navigate its source references.");
      const job: Job = { uri: uri as VSCode.Uri, context, controller: new AbortController(), finished: undefined! };
      this.#jobs.add(job);
      job.finished = Promise.resolve().then(async () => {
        const { selection, references } = context, { lease, folderUri } = selection, signal = job.controller.signal;
        this.#guard(job);
        const items = references.map(ref => ({ label: selector(ref), description: ref.span ? `UTF-16 [${ref.span.start}, ${ref.span.end})` : "Record reference; no source range", detail: ref.uri }));
        const byItem = new Map(items.map((item, index) => [item, references[index]!]));
        const cancellation = new this.vscode.CancellationTokenSource();
        const cancel = (): void => cancellation.cancel(); signal.addEventListener("abort", cancel, { once: true });
        let chosen: typeof items[number] | undefined;
        try {
          chosen = items.length === 1 ? items[0] : await this.vscode.window.showQuickPick(items, { title: "Open CompuTwin source reference", matchOnDetail: true }, cancellation.token);
        } finally { signal.removeEventListener("abort", cancel); cancellation.dispose(); }
        this.#guard(job);
        if (!chosen) return undefined;
        const ref = byItem.get(chosen);
        if (!ref) throw new Error("Source picker returned an unknown reference.");
        const roots = lease.target.configuration.allowed_root_uris;
        const path = fileURLToPath(ref.uri), canonical = await realpath(path);
        if (!roots.some(uri => {
          const part = relative(fileURLToPath(uri), canonical);
          return part === "" || (!isAbsolute(part) && part !== ".." && !part.startsWith(`..${sep}`));
        })) throw new Error("Source reference is outside the selected allowed roots.");
        this.#guard(job);
        const sourceUri = this.vscode.Uri.file(canonical);
        if (basename(canonical) === "model.sqlite" && ref.selector.collection.startsWith("term.") && !ref.span) {
          await this.vscode.commands.executeCommand("vscode.open", sourceUri, { preview: false });
          this.#guard(job);
          void this.vscode.window.showInformationMessage(`Opened source for ${selector(ref)}. The native selector identifies a stored row.`);
          return sourceUri;
        }
        let document: VSCode.TextDocument;
        try { document = await this.vscode.workspace.openTextDocument(sourceUri); }
        catch (error) {
          // VS Code can display large files while refusing extension-host text
          // synchronization. Open the ordinary file editor without a range.
          if (!message(error).includes("cannot be synchronized with extensions")) throw error;
          this.#guard(job);
          await this.vscode.commands.executeCommand("vscode.open", sourceUri, { preview: false });
          this.#guard(job);
          void this.vscode.window.showInformationMessage(`Opened source for ${selector(ref)}. VS Code does not expose this file's text to extensions; the native selector remains available in the report.`);
          return sourceUri;
        }
        this.#guard(job);
        let range: VSCode.Range | undefined;
        if (ref.span && ref.span.end <= document.getText().length) {
          const start = document.positionAt(ref.span.start), end = document.positionAt(ref.span.end);
          if (document.offsetAt(start) === ref.span.start && document.offsetAt(end) === ref.span.end) range = new this.vscode.Range(start, end);
        }
        await this.vscode.window.showTextDocument(document, { preview: false, ...(range ? { selection: range } : {}) }); this.#guard(job);
        if (!range) void this.vscode.window.showInformationMessage(`Opened source for ${selector(ref)}. ${ref.span ? "The native range cannot be applied to this editor text." : "The native reference does not provide a source range."}`);
        return document.uri;
      }).finally(() => this.#jobs.delete(job));
      return await job.finished;
    } catch (error) {
      if (!this.#closed) void this.vscode.window.showErrorMessage(`Cannot open CompuTwin source: ${message(error)}`);
      throw error;
    }
  }
  async settled(): Promise<void> { while (this.#jobs.size) await Promise.allSettled([...this.#jobs].map(job => job.finished)); }
  dispose(): void {
    if (this.#closed) return;
    this.#closed = true; this.#command.dispose();
    for (const job of [...this.#jobs]) job.controller.abort(new Error("Source navigation closed."));
  }
}
