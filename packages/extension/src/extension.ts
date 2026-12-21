import type * as VSCode from "vscode";
import { randomUUID } from "node:crypto";
import { ObservationStore, importObservationFile } from "@memdev/core";
import { renderObservationHistory } from "./nativeLayout/report.js";
import { WorkspaceTargets } from "./configuration.js";
import { WorkspaceMachines } from "./machines.js";
import { MachineTree } from "./machineTree/tree.js";
import { MachineDetails } from "./machineDetails/documents.js";
import { SourcePublications } from "./requests/sourcePublication.js";
import { DiagnosticController } from "./diagnostics/controller.js";
import { ObservationSelections } from "./observations/selection.js";
import { extractSourceAnnotations } from "./codeContext/python.js";
import { CodeNavigation } from "./codeNavigation/controller.js";
import { CodeContexts } from "./codeContext/context.js";
import { CodeContextTool, codeContextToolName } from "./codeContext/tool.js";

import { EmbeddedViewers } from "./machineViewer/embedded.js";
import { MachineViewers } from "./machineViewer/controller.js";

const viewerOwners = new Set<MachineViewers | EmbeddedViewers>();
const scheme = "memdev-observation";
const machineOwners = new Set<WorkspaceMachines>();
const machineTrees = new Set<MachineTree>();
const machineDetails = new Set<MachineDetails>();
const sourceOwners = new Set<SourcePublications>();
const diagnosticOwners = new Set<DiagnosticController>();
const observationOwners = new Set<ObservationSelections>();
const codeContextOwners = new Set<CodeContexts>();
export type ExtensionTargets = WorkspaceTargets & { readonly machineViewers: EmbeddedViewers; readonly sourcePublications: SourcePublications; readonly diagnostics: DiagnosticController;
  readonly observationSelections: ObservationSelections };

/** VS Code awaits this hook before terminating the workspace extension. */
export async function deactivate(): Promise<void> {
  for (const viewer of viewerOwners) viewer.dispose();
  for (const contexts of codeContextOwners) contexts.dispose();
  for (const observations of observationOwners) observations.dispose();
  for (const diagnostics of diagnosticOwners) diagnostics.dispose();
  for (const sources of sourceOwners) sources.dispose();
  for (const details of machineDetails) details.dispose();
  for (const tree of machineTrees) tree.dispose();
  const settled = await Promise.allSettled([
    ...[...viewerOwners].map(viewer => viewer.close()),
    ...[...machineOwners].map(owner => owner.close()),
    ...[...machineTrees].map(tree => tree.settled()),
    ...[...machineDetails].map(details => details.settled()),
    ...[...sourceOwners].map(sources => sources.close()),
    ...[...diagnosticOwners].map(diagnostics => diagnostics.close()),
    ...[...observationOwners].map(observations => observations.close()),
    ...[...codeContextOwners].map(contexts => contexts.close()),
  ]);
  const failed = settled.find(result => result.status === "rejected");
  if (failed) throw failed.reason;
  viewerOwners.clear();
  codeContextOwners.clear();
  machineDetails.clear();
  machineTrees.clear();
  machineOwners.clear();
  sourceOwners.clear();
  diagnosticOwners.clear();
  observationOwners.clear();
}

/** Explicit command arguments for callers that already selected a recorded item. */
export interface ObservationHistoryRequest { file: VSCode.Uri; runId: string; sourceUri: string; sequence: string }

export function activate(vscode: typeof VSCode, context: VSCode.ExtensionContext): ExtensionTargets {
  const targets = new WorkspaceTargets(vscode, context);
  context.subscriptions.push(targets);
  let owner: WorkspaceMachines | undefined, tree: MachineTree | undefined, details: MachineDetails | undefined;
  let sources: SourcePublications | undefined;
  let diagnostics: DiagnosticController | undefined;
  let selections: ObservationSelections | undefined;
  let codeContexts: CodeContexts | undefined;
  let viewer: MachineViewers | undefined;
  let embedded: EmbeddedViewers | undefined;
  try {
    viewer = new MachineViewers(vscode, targets);
    viewerOwners.add(viewer);
    const currentViewer = viewer;
    context.subscriptions.push({ dispose() { currentViewer.dispose(); void currentViewer.close().then(() => viewerOwners.delete(currentViewer), () => {}); } });
    embedded = new EmbeddedViewers(vscode, targets, context.extensionUri);
    Object.defineProperty(targets, "machineViewers", {value:embedded});
    viewerOwners.add(embedded);
    const currentEmbedded = embedded;
    context.subscriptions.push({dispose(){currentEmbedded.dispose();void currentEmbedded.close().then(()=>viewerOwners.delete(currentEmbedded),()=>{});}});
    owner = new WorkspaceMachines(vscode, targets);
    machineOwners.add(owner);
    sources = new SourcePublications(vscode, targets, owner, { extract: extractSourceAnnotations });
    sourceOwners.add(sources);
    Object.defineProperty(targets, "sourcePublications", { value: sources });
    codeContexts = new CodeContexts(sources, owner);
    codeContextOwners.add(codeContexts);
    if (typeof vscode.lm.registerTool === "function") {
      context.subscriptions.push(vscode.lm.registerTool(codeContextToolName, new CodeContextTool(vscode, codeContexts)));
    } else {
      void vscode.window.showInformationMessage("CompuTwin AI code context is unavailable: this host does not support language-model tools.");
    }
    diagnostics = new DiagnosticController(vscode, targets, owner, sources);
    diagnosticOwners.add(diagnostics);
    Object.defineProperty(targets, "diagnostics", { value: diagnostics });
    selections = new ObservationSelections(context.workspaceState);
    observationOwners.add(selections);
    for (const folder of vscode.workspace.workspaceFolders ?? []) if (folder.uri.scheme === "file") selections.addWorkspace(folder.uri.toString());
    Object.defineProperty(targets, "observationSelections", { value: selections });
    tree = new MachineTree(vscode, targets, owner);
    machineTrees.add(tree);
    details = new MachineDetails(vscode, targets, owner, tree);
    machineDetails.add(details);
    context.subscriptions.push(new CodeNavigation(vscode, codeContexts, sources, owner, tree, details));
    const machineOwner = owner, machineTree = tree, detailDocuments = details, sourcePublications = sources, currentDiagnostics = diagnostics, observationSelections = selections, currentCodeContexts = codeContexts;
    context.subscriptions.push(vscode.workspace.onDidChangeWorkspaceFolders(event => {
      for (const folder of event.removed) observationSelections.removeWorkspace(folder.uri.toString());
      for (const folder of event.added) if (folder.uri.scheme === "file") {
        try { observationSelections.addWorkspace(folder.uri.toString()); }
        catch (error) { void vscode.window.showErrorMessage(`Cannot retain observation selection: ${error instanceof Error ? error.message : String(error)}`); }
      }
    }), { dispose() {
      currentCodeContexts.dispose();
      observationSelections.dispose();
      currentDiagnostics.dispose();
      sourcePublications.dispose();
      detailDocuments.dispose();
      machineTree.dispose();
      void Promise.all([machineOwner.close(), machineTree.settled(), detailDocuments.settled(), sourcePublications.close(), currentDiagnostics.close(), observationSelections.close(), currentCodeContexts.close()]).then(() => {
        codeContextOwners.delete(currentCodeContexts);
        machineOwners.delete(machineOwner); machineTrees.delete(machineTree); machineDetails.delete(detailDocuments); sourceOwners.delete(sourcePublications);
        diagnosticOwners.delete(currentDiagnostics);
        observationOwners.delete(observationSelections);
      }, () => {});
    } });
  } catch (error) {
    if (embedded) { const failed = embedded; void failed.close().then(()=>viewerOwners.delete(failed),()=>{}); }
    if (viewer) { const failed = viewer; void failed.close().then(() => viewerOwners.delete(failed), () => {}); }
    if (codeContexts) { const failed = codeContexts; void failed.close().then(() => codeContextOwners.delete(failed)); }
    if (selections) { const failed = selections; void selections.close().then(() => observationOwners.delete(failed)); }
    if (diagnostics) { const failedDiagnostics = diagnostics; void diagnostics.close().then(() => diagnosticOwners.delete(failedDiagnostics)); }
    if (sources) { const failedSources = sources; void sources.close().then(() => sourceOwners.delete(failedSources)); }
    details?.dispose();
    if (tree) { const failedTree = tree; tree.dispose(); void tree.settled().then(() => machineTrees.delete(failedTree)); }
    if (owner) { const failedOwner = owner; void owner.close().then(() => machineOwners.delete(failedOwner), () => {}); }
    targets.dispose(); throw error;
  }
  const documents = new Map<string, string>();
  const observationSelections = selections;
  const sourceFolder = (uri: string): VSCode.WorkspaceFolder | undefined => vscode.workspace.workspaceFolders?.length
    ? vscode.workspace.getWorkspaceFolder(vscode.Uri.parse(uri)) : undefined;
  let busy = false, disposed = false;
  context.subscriptions.push({ dispose() { disposed = true; documents.clear(); } });
  context.subscriptions.push(vscode.workspace.registerTextDocumentContentProvider(scheme, {
    provideTextDocumentContent(uri) {
      const content = documents.get(uri.toString());
      if (content === undefined) throw new Error("This observation report is no longer retained. Reopen its history file.");
      return content;
    },
  }));
  context.subscriptions.push(vscode.workspace.onDidCloseTextDocument(document => {
    documents.delete(document.uri.toString());
  }));
  context.subscriptions.push(vscode.commands.registerCommand("memdev.openObservationHistory", async (request?: ObservationHistoryRequest) => {
    if (disposed) return;
    if (!vscode.workspace.isTrusted) throw new Error("Observation history requires a trusted workspace.");
    if (busy) { await vscode.window.showInformationMessage("An observation import is already open."); return; }
    busy = true;
    try {
      if (request !== undefined && (request === null || typeof request !== "object" || !(request.file instanceof vscode.Uri)
        || typeof request.runId !== "string" || typeof request.sourceUri !== "string" || typeof request.sequence !== "string")) {
        throw new Error("History command arguments must identify an explicit file, run, source and sequence.");
      }
      // Capture explicit selection fields before importing or opening a picker.
      const requested = request ? { file: request.file, runId: request.runId, sourceUri: request.sourceUri, sequence: request.sequence } : undefined;
      const chosen = requested ? [requested.file] : await vscode.window.showOpenDialog({ title: "Open recorded observation history", canSelectMany: false,
        canSelectFiles: true, canSelectFolders: false, filters: { "Observation JSON Lines": ["jsonl"] } });
      const input = chosen?.[0];
      if (!input || disposed) return;
      if (input.scheme !== "file") throw new Error("Choose a file on the extension host's filesystem.");
      // Candidate store is private until the entire explicit file is accepted.
      const store = new ObservationStore();
      await importObservationFile({ path: input.fsPath, store });
      if (disposed) return;
      const runs = store.listRuns().flatMap(run => run.subjects.map(source => ({
        label: run.runId, description: run.startedAt, detail: source.uri,
        runId: run.runId, source,
      })));
      const remembered = (item: typeof runs[number]): boolean => {
        const folder = sourceFolder(item.source.uri);
        const choice = folder ? observationSelections.remembered(folder.uri.toString()) : undefined;
        return choice?.fileUri === input.toString() && choice.runId === item.runId && choice.sourceUri === item.source.uri;
      };
      runs.sort((a, b) => Number(remembered(b)) - Number(remembered(a)));
      if (!runs.length) throw new Error("The file contains no observation runs.");
      const selected = requested ? runs.find(item => item.runId === requested.runId && item.source.uri === requested.sourceUri)
        : await vscode.window.showQuickPick(runs, { title: "Select recorded run and source", matchOnDetail: true });
      if (requested && !selected) throw new Error("The requested recorded source/run is unavailable.");
      if (!selected || disposed) return;
      const folder = sourceFolder(selected.source.uri), folderUri = folder?.uri.toString();
      const selection = store.select({ source: selected.source, runId: selected.runId,
        buildFingerprint: null, machineFingerprint: null, includeHistorical: true });
      const choice = folderUri ? observationSelections.remembered(folderUri) : undefined;
      const rememberedSequence = choice?.fileUri === input.toString() && choice.runId === selected.runId && choice.sourceUri === selected.source.uri
        && selection.records.some(item => item.observation.record.sequence === choice.sequence && item.observation.jsonSha256 === choice.recordSha256)
        ? choice.sequence : undefined;
      const records = selection.records.map(item => ({
        label: `${item.observation.record.sequence}: ${item.observation.record.payload.kind}`,
        description: item.observation.record.payload.kind === "c_field_bytes" ? item.observation.record.payload.object_label : item.observation.record.payload.struct_name,
        sequence: item.observation.record.sequence,
      }));
      if (rememberedSequence !== undefined) records.sort((a, b) => Number(b.sequence === rememberedSequence) - Number(a.sequence === rememberedSequence));
      const record = requested ? records.find(item => item.sequence === requested.sequence)
        : await vscode.window.showQuickPick(records, { title: "Select layout or captured sample" });
      if (requested && !record) throw new Error("The requested observation sequence is unavailable.");
      if (!record || disposed) return;
      if (folderUri) observationSelections.attach(folderUri, input.toString(), store);
      const retainedChoice = folderUri ? await observationSelections.select(folderUri,
        { runId: selected.runId, sourceUri: selected.source.uri, sequence: record.sequence }) : undefined;
      if (disposed) return;
      const content = renderObservationHistory(store, selected.runId, selected.source.uri, record.sequence);
      const uri = vscode.Uri.from({ scheme, path: "/" + randomUUID() + "/observation.txt" }), key = uri.toString();
      documents.set(key, content);
      try {
        const document = await vscode.workspace.openTextDocument(uri);
        if (disposed) return;
        if (folderUri && observationSelections.remembered(folderUri) !== retainedChoice) throw new Error("Observation selection was superseded.");
        await vscode.window.showTextDocument(document, { preview: false });
        return uri;
      } catch (error) {
        documents.delete(key);
        throw error;
      }
    } catch (error) {
      if (!disposed) void vscode.window.showErrorMessage(`Cannot open observation history: ${error instanceof Error ? error.message : String(error)}`);
      throw error;
    } finally { busy = false; }
  }));
  return targets as ExtensionTargets;
}
