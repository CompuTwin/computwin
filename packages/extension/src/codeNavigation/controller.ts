import type * as VSCode from 'vscode';
import { machineEntityKey, type MemdevCodeContextResponse } from '@memdev/contracts';
import type { DeepReadonly } from '@memdev/core';
import type { CodeContexts } from '../codeContext/context.js';
import type { SourcePublications } from '../requests/sourcePublication.js';
import type { WorkspaceMachines } from '../machines.js';
import type { MachineTree } from '../machineTree/tree.js';
import type { MachineDetails } from '../machineDetails/documents.js';
import { CodeReferences } from './references.js';
type Context = Extract<DeepReadonly<MemdevCodeContextResponse>, { status:'ok' }>['context'];
export interface NavigationRequest { source_uri: string; offset: number; document_version: number; field?: 'target_role' | 'memory_role' }
interface Job { folderUri: string; controller: AbortController }

/** Editor entry points invoke current context, choose one operation and use exact native identities. */
export class CodeNavigation implements VSCode.Disposable {
  readonly references = new CodeReferences();
  readonly #subscriptions: VSCode.Disposable[] = [];
  readonly #jobs = new Set<Job>();
  #closed = false;
  constructor(private readonly vscode: typeof VSCode, private readonly contexts: CodeContexts,
    sources: SourcePublications, private readonly machines: WorkspaceMachines,
    private readonly tree: MachineTree, private readonly details: MachineDetails) {
    this.#subscriptions.push(sources.onDidInvalidate(event => {
      this.references.invalidate(event.workspaceUri);
      // Parse failures are current outcomes; source edits already cancel old jobs.
      if (event.reason !== 'parse_error') for (const job of this.#jobs) if (job.folderUri === event.folderUri) job.controller.abort(new Error('Code inputs changed'));
    }));
    if (typeof vscode.languages?.registerHoverProvider === 'function') this.#subscriptions.push(vscode.languages.registerHoverProvider({language:'python',scheme:'file'}, {
      provideHover: (document, position, token) => this.hover(document,position,token),
    }));
    this.#subscriptions.push(vscode.commands.registerCommand('memdev.goToHardware', (request?: NavigationRequest) => this.navigate(request)),
      vscode.commands.registerCommand('memdev.findCodeReferences', (node?: unknown) => this.reverse(node)));
  }
  async #context(document: VSCode.TextDocument, job: Job): Promise<Context> {
    const scopes: Context['scopes'][number][] = [];
    let context: Context | undefined, cursor: string | undefined;
    do {
      const response = await this.contexts.request({contract_version:1,source_uri:document.uri.toString(),...(cursor ? {cursor}: {})},
        {folderUri:job.folderUri,language:document.languageId}, {signal:job.controller.signal});
      if (response.status !== 'ok') throw new Error(response.error.message);
      context = response.context; scopes.push(...context.scopes); cursor = response.page.next_cursor ?? undefined;
    } while (cursor);
    return {...context!,scopes};
  }
  #begin(document: VSCode.TextDocument): Job {
    if (this.#closed || !this.vscode.workspace.isTrusted || document.isClosed) throw new Error('Current trusted source is unavailable');
    const folder = this.vscode.workspace.getWorkspaceFolder(document.uri);
    if (!folder) throw new Error('Source is outside the open workspace');
    const job = {folderUri:folder.uri.toString(),controller:new AbortController()};this.#jobs.add(job);return job;
  }
  #guard(document: VSCode.TextDocument, version: number, job: Job): void {
    job.controller.signal.throwIfAborted();
    if (this.#closed || document.isClosed || document.version !== version) throw new Error('Code source changed; request current annotation context');
  }
  #scope(context: Context, offset: number): Context['file_context'] {
    return [...context.scopes].filter(scope => scope.scope.kind !== 'file' && scope.scope.span.start <= offset && offset < scope.scope.span.end)
      .sort((a,b) => (a.scope.kind === 'parameter' ? 0 : 1) - (b.scope.kind === 'parameter' ? 0 : 1)
        || (a.scope.kind === 'file' ? 0 : a.scope.span.end-a.scope.span.start) - (b.scope.kind === 'file' ? 0 : b.scope.span.end-b.scope.span.start))[0] ?? context.file_context;
  }
  async hover(document: VSCode.TextDocument, position: VSCode.Position, token: VSCode.CancellationToken): Promise<VSCode.Hover | undefined> {
    if (this.#closed || !this.vscode.workspace.isTrusted || document.isClosed || !this.vscode.workspace.getWorkspaceFolder(document.uri)) return undefined;
    const job = this.#begin(document), version = document.version;
    const cancelled = token.onCancellationRequested(() => job.controller.abort());
    if (token.isCancellationRequested) job.controller.abort();
    try {
      const context = await this.#context(document,job);this.#guard(document,version,job);this.references.update(context);
      const offset = document.offsetAt(position), scope = this.#scope(context,offset);
      const currentDiagnostics = context.diagnostics.filter(d => d.location?.uri === document.uri.toString() && d.location.span
        && (scope.scope.kind === 'file' || (scope.scope.span.start <= d.location.span.start && d.location.span.end <= scope.scope.span.end)));
      if (!scope.declarations.some(d => d.origin.kind === 'annotation') && !scope.diagnostics.length && !currentDiagnostics.length) return;
      const text = new this.vscode.MarkdownString();
      text.appendText(`CompuTwin declared intent\nProfile: ${context.profile}\nEvidence: ${context.authority.evidence_level}; runtime: ${context.coverage.runtime}\n`);
      for (const field of ['target_role','memory_role'] as const) {
        const binding = scope.role_bindings[field];
        if (binding?.state === 'resolved') {
          text.appendText(`${field}: ${binding.role}\n`);
          const args: NavigationRequest = {source_uri:document.uri.toString(),offset,document_version:version,field};
          text.appendMarkdown(`[Open hardware](command:memdev.goToHardware?${encodeURIComponent(JSON.stringify([args]))})\n\n`);
        } else if (binding) text.appendText(`${field}: ${binding.role} (${binding.reason})\n`);
      }
      text.appendText(`Access: ${scope.effective.access ?? 'unspecified'}; objective: ${scope.effective.objective ?? 'unspecified'}\n`);
      for (const diagnostic of [...scope.diagnostics,...currentDiagnostics]) text.appendText(`${diagnostic.code}: ${diagnostic.message}\n`);
      text.appendText('Annotations describe intent; they do not establish physical placement or measured performance.');
      text.isTrusted = {enabledCommands:['memdev.goToHardware']};
      return new this.vscode.Hover(text);
    } catch (error) { console.warn("CompuTwin annotation hover unavailable:", error instanceof Error ? error.message : String(error)); return undefined; }
    finally {cancelled.dispose();this.#jobs.delete(job);}
  }
  async navigate(request?: NavigationRequest): Promise<VSCode.Uri | undefined> {
    const editor = this.vscode.window.activeTextEditor;
    const document = request ? this.vscode.workspace.textDocuments.find(d => !d.isClosed && d.uri.toString() === request.source_uri) : editor?.document;
    if (!document) throw new Error('Open the current source to navigate its annotation');
    const version = request?.document_version ?? document.version;
    const offset = request?.offset ?? document.offsetAt(editor!.selection.active);
    if (!Number.isSafeInteger(offset) || offset < 0 || offset > document.getText().length || (request?.field && !['target_role','memory_role'].includes(request.field))) throw new Error('Invalid annotation navigation request');
    const job = this.#begin(document);
    try {
      this.#guard(document,version,job);
      const context = await this.#context(document,job);this.#guard(document,version,job);this.references.update(context);
      const scope = this.#scope(context,offset), binding = scope.role_bindings[request?.field ?? 'target_role'];
      if (!binding || binding.state !== 'resolved') { await this.vscode.window.showInformationMessage('This annotation has no resolved hardware role.');return; }
      const lease = this.machines.current(job.folderUri);
      if (!lease || lease.machine.snapshot.fingerprint !== context.snapshot.fingerprint) throw new Error('Machine selection changed');
      const node = this.tree.reference({folderUri:job.folderUri,lease,entity:binding.entity});
      const uri = await this.details.open(node,job.controller.signal);this.#guard(document,version,job);return uri;
    } finally {this.#jobs.delete(job);}
  }
  async reverse(node?: unknown): Promise<VSCode.Location[]> {
    const active = this.vscode.window.activeTextEditor;
    const selection = node ? this.tree.selection(node) : active ? this.details.selection(active.document.uri) : undefined;
    if (!selection) throw new Error('Select current CompuTwin hardware to find code references');
    for (const document of this.vscode.workspace.textDocuments) {
      if (document.isClosed || document.languageId !== 'python' || this.vscode.workspace.getWorkspaceFolder(document.uri)?.uri.toString() !== selection.folderUri) continue;
      const job = this.#begin(document), version = document.version;
      try { const context=await this.#context(document,job);this.#guard(document,version,job);this.references.update(context); }
      finally {this.#jobs.delete(job);}
    }
    if (this.machines.current(selection.folderUri) !== selection.lease) throw new Error('Machine selection changed');
    const refs = this.references.forEntity(selection.lease.target.selection.workspace_uri,selection.lease.target.selection.profile,machineEntityKey(selection.entity));
    const locations: VSCode.Location[] = [];
    for (const ref of refs) {
      const document = this.vscode.workspace.textDocuments.find(d => !d.isClosed && d.uri.toString() === ref.uri);
      if (document) locations.push(new this.vscode.Location(document.uri,new this.vscode.Range(document.positionAt(ref.start),document.positionAt(ref.end))));
    }
    if (active) await this.vscode.commands.executeCommand('editor.action.showReferences',active.document.uri,new this.vscode.Position(0,0),locations);
    return locations;
  }
  dispose(): void {if(this.#closed)return;this.#closed=true;for(const job of this.#jobs)job.controller.abort();this.references.clear();for(const item of this.#subscriptions)item.dispose();}
}
