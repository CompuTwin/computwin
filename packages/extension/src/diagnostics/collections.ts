import type * as VSCode from "vscode";
import { randomUUID } from "node:crypto";
import { encodeJson, parseJson, validateContract } from "@memdev/contracts";
import type { DeepReadonly } from "@memdev/core";
import type { DiagnosticProjection, DiagnosticRange, DiagnosticTarget } from "./projection.js";

export type DiagnosticOwner = { readonly folderUri: string; readonly channel: "machine" }
  | { readonly folderUri: string; readonly channel: "source"; readonly sourceUri: string };
export interface DiagnosticTicket { readonly reportUri: string }
export interface DiagnosticCollectionLimits { maxRoots: number; maxOwners: number; maxReportBytes: number }
export class DiagnosticCollectionError extends Error {
  constructor(public readonly code: "CLOSED" | "CAPACITY" | "INVALID_INPUT", message: string) {
    super(message); this.name = "DiagnosticCollectionError";
  }
}
const scheme = "memdev-diagnostics", app = "https://computwin.invalid/contracts/memdev/v1/";
const unavailable = "CompuTwin diagnostics are no longer available. Refresh the current source or machine.\n";
const pending = "CompuTwin diagnostics are pending for this request.\n";
const ceilings: DiagnosticCollectionLimits = { maxRoots: 32, maxOwners: 128, maxReportBytes: 8 * 1024 * 1024 };
const invalid = (message: string): never => { throw new DiagnosticCollectionError("INVALID_INPUT", message); };
interface Bucket { key: string; root: Root; ticket: DiagnosticTicket; projection?: DeepReadonly<DiagnosticProjection> }
interface Root { folderUri: string; collection: VSCode.DiagnosticCollection; buckets: Map<string, Bucket>; uris: Map<string, VSCode.Uri> }

function ownerIdentity(input: DiagnosticOwner): { folderUri: string; key: string } {
  const owner = parseJson(encodeJson(input)).value as DiagnosticOwner;
  if (!owner || !["machine", "source"].includes(owner.channel)) invalid("Unknown diagnostic owner channel.");
  const folderUri = validateContract(`${app}common.schema.json#/$defs/FileUri`, owner.folderUri);
  const fields = owner.channel === "machine" ? ["folderUri", "channel"] : ["folderUri", "channel", "sourceUri"];
  if (Object.keys(owner).some(key => !fields.includes(key))) invalid("Unexpected diagnostic owner field.");
  const source = owner.channel === "source" ? validateContract(`${app}common.schema.json#/$defs/FileUri`, owner.sourceUri) : undefined;
  return { folderUri, key: source === undefined ? "machine" : `source:${source}` };
}

function checkRange(range: DiagnosticRange): void {
  if (!range?.start || !range.end || ![range.start.line, range.start.character, range.end.line, range.end.character]
    .every(value => Number.isSafeInteger(value) && value >= 0)
    || range.end.line < range.start.line || (range.end.line === range.start.line && range.end.character < range.start.character)) {
    invalid("Diagnostic ranges must be ordered nonnegative integer positions.");
  }
}

/** A synchronous display sink. E04 must establish current source/model identity
 * and allowed-root policy before calling publish; a ticket proves ownership only.
 */
export class DiagnosticCollections implements VSCode.Disposable {
  readonly #limits: Readonly<DiagnosticCollectionLimits>;
  readonly #roots = new Map<string, Root>();
  readonly #tickets = new Map<DiagnosticTicket, Bucket>();
  readonly #reports = new Map<string, Bucket>();
  readonly #changes: VSCode.EventEmitter<VSCode.Uri>;
  readonly #provider: VSCode.Disposable;
  #bytes = 0;
  #owners = 0;
  #closed = false;

  constructor(private readonly vscode: typeof VSCode, requested: Partial<DiagnosticCollectionLimits> = {}) {
    const limits = parseJson(encodeJson(requested)).value as Partial<DiagnosticCollectionLimits>;
    if (!limits || typeof limits !== "object" || Array.isArray(limits)) throw new TypeError("Diagnostic collection limits must be an object.");
    for (const [key, value] of Object.entries(limits)) if (!Object.hasOwn(ceilings, key) || !Number.isSafeInteger(value)
      || value < 1) throw new TypeError("Invalid diagnostic collection limit.");
    this.#limits = Object.freeze({ ...ceilings, ...limits });
    this.#changes = new vscode.EventEmitter<VSCode.Uri>();
    try {
      this.#provider = vscode.workspace.registerTextDocumentContentProvider(scheme, {
        onDidChange: this.#changes.event,
        provideTextDocumentContent: uri => {
          const bucket = !this.#closed && this.#reports.get(uri.toString());
          return bucket ? bucket.projection?.report ?? pending : unavailable;
        },
      });
    } catch (error) { this.#changes.dispose(); throw error; }
  }

  begin(owner: DiagnosticOwner): DiagnosticTicket {
    if (this.#closed) throw new DiagnosticCollectionError("CLOSED", "Diagnostic collections are disposed.");
    const identity = ownerIdentity(owner);
    let root = this.#roots.get(identity.folderUri);
    const previous = root?.buckets.get(identity.key);
    if (!root) {
      const collection = this.vscode.languages.createDiagnosticCollection(`CompuTwin ${randomUUID()}`);
      root = { folderUri: identity.folderUri, collection, buckets: new Map(), uris: new Map() };
      this.#roots.set(root.folderUri, root);
    }
    if (previous) this.#forget(previous);
    const ticket = Object.freeze({ reportUri: `${scheme}:/${randomUUID()}/report.txt` });
    const bucket: Bucket = { key: identity.key, root, ticket };
    root.buckets.set(bucket.key, bucket); this.#reports.set(ticket.reportUri, bucket); this.#tickets.set(ticket, bucket); this.#owners++;
    this.#write(root);
    if (previous) this.#changes.fire(this.vscode.Uri.parse(previous.ticket.reportUri));
    return ticket;
  }

  publish(ticket: DiagnosticTicket, input: DeepReadonly<DiagnosticProjection>): boolean {
    const bucket = this.#tickets.get(ticket);
    if (this.#closed || !bucket) return false;
    // E10 supplies bounded plain data. Copy it so later producer mutations cannot
    // alter a retained report or a subsequent rebuild of the root collection.
    const raw = encodeJson(input);
    const projection = parseJson(raw, { maxBytes: Buffer.byteLength(raw), maxDepth: 16 }).value as DiagnosticProjection;
    if (!projection || projection.reportUri !== ticket.reportUri) invalid("The projection must use this ticket's owned report URI.");
    if (typeof projection.report !== "string" || !Array.isArray(projection.diagnostics)) invalid("Malformed diagnostic projection.");
    const bytes = Buffer.byteLength(projection.report);
    if (Buffer.from(projection.report).toString("utf8") !== projection.report) invalid("Diagnostic report text must be lossless UTF-8.");
    const reportLines = projection.report.split(/\r\n|\r|\n/g);
    const checkTarget = (target: DiagnosticTarget): void => {
      if (!target) invalid("Missing diagnostic target.");
      checkRange(target.range);
      if (target.uri !== ticket.reportUri) validateContract(`${app}common.schema.json#/$defs/FileUri`, target.uri);
      else for (const position of [target.range.start, target.range.end]) {
        if (position.line >= reportLines.length || position.character > reportLines[position.line]!.length) invalid("Diagnostic range is outside its owned report.");
      }
    };
    for (const diagnostic of projection.diagnostics) {
      if (!diagnostic) invalid("Missing diagnostic.");
      validateContract(`${app}common.schema.json#/$defs/Diagnostic`, {
        id: diagnostic.id, code: diagnostic.code, message: diagnostic.message, severity: diagnostic.severity,
      });
      checkTarget(diagnostic);
      if (!Array.isArray(diagnostic.related)) invalid("Invalid related diagnostic locations.");
      for (const related of diagnostic.related) {
        checkTarget(related);
        validateContract(`${app}common.schema.json#/$defs/Identifier`, related.message);
      }
    }
    if (this.#closed || this.#tickets.get(ticket) !== bucket) return false;
    this.#tickets.delete(ticket); // A completed request cannot publish twice.
    bucket.projection = projection; this.#bytes += bytes;
    this.#write(bucket.root);
    this.#changes.fire(this.vscode.Uri.parse(ticket.reportUri));
    return !this.#closed && this.#reports.get(ticket.reportUri) === bucket;
  }

  clearOwner(owner: DiagnosticOwner): void {
    if (this.#closed) return;
    const identity = ownerIdentity(owner), root = this.#roots.get(identity.folderUri), bucket = root?.buckets.get(identity.key);
    if (!root || !bucket) return;
    this.#forget(bucket);
    if (!root.buckets.size) { this.#roots.delete(root.folderUri); root.collection.dispose(); }
    else this.#write(root);
    this.#changes.fire(this.vscode.Uri.parse(bucket.ticket.reportUri));
  }

  clearRoot(folderUri: string): void {
    if (this.#closed) return;
    const root = this.#roots.get(folderUri);
    if (root) this.#removeRoot(root);
  }

  #forget(bucket: Bucket): void {
    bucket.root.buckets.delete(bucket.key); this.#tickets.delete(bucket.ticket); this.#reports.delete(bucket.ticket.reportUri); this.#owners--;
    if (bucket.projection) this.#bytes -= Buffer.byteLength(bucket.projection.report);
    delete bucket.projection;
  }

  #removeRoot(root: Root): void {
    if (this.#roots.get(root.folderUri) !== root) return;
    this.#roots.delete(root.folderUri);
    const buckets = [...root.buckets.values()];
    for (const bucket of buckets) this.#forget(bucket);
    root.collection.dispose();
    for (const bucket of buckets) this.#changes.fire(this.vscode.Uri.parse(bucket.ticket.reportUri));
  }

  #write(root: Root): void {
    try { this.#replace(root); }
    catch (error) { this.#removeRoot(root); throw error; }
  }

  #replace(root: Root): void {
    const entries = new Map<string, [VSCode.Uri, VSCode.Diagnostic[]]>();
    const severity = { error: this.vscode.DiagnosticSeverity.Error, warning: this.vscode.DiagnosticSeverity.Warning, info: this.vscode.DiagnosticSeverity.Information };
    const range = (value: DiagnosticRange): VSCode.Range => new this.vscode.Range(
      new this.vscode.Position(value.start.line, value.start.character), new this.vscode.Position(value.end.line, value.end.character));
    for (const bucket of root.buckets.values()) for (const item of bucket.projection?.diagnostics ?? []) {
      const diagnostic = new this.vscode.Diagnostic(range(item.range), item.message, severity[item.severity]);
      diagnostic.code = item.code; diagnostic.source = "CompuTwin";
      diagnostic.relatedInformation = item.related.map(related => new this.vscode.DiagnosticRelatedInformation(
        new this.vscode.Location(this.vscode.Uri.parse(related.uri), range(related.range)), related.message));
      const entry = entries.get(item.uri) ?? [this.vscode.Uri.parse(item.uri), []];
      entry[1].push(diagnostic); entries.set(item.uri, entry);
    }
    // set(entries) only replaces the listed URIs; omitted old URIs need explicit
    // deletions in the same batch, rather than a transient clear-then-set cycle.
    const batch: [VSCode.Uri, readonly VSCode.Diagnostic[] | undefined][] = [...entries.values()];
    for (const [key, uri] of root.uris) if (!entries.has(key)) batch.push([uri, undefined]);
    root.uris = new Map([...entries].map(([key, entry]) => [key, entry[0]]));
    root.collection.set(batch);
  }

  dispose(): void {
    if (this.#closed) return;
    this.#closed = true;
    try { for (const root of [...this.#roots.values()]) this.#removeRoot(root); }
    finally { this.#provider.dispose(); this.#changes.dispose(); }
  }
}
