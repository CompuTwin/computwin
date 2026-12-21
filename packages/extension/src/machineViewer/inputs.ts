import type * as VSCode from "vscode";
import {fileURLToPath} from "node:url";
import type {SelectedTarget, WorkspaceTargets} from "../configuration.js";
import type {ViewerLaunch} from "./session.js";

/** Resolution installs the complete native dependency watch set before viewing. */
export async function prepareViewerTarget(vscode: typeof VSCode, targets: WorkspaceTargets,
  folder: VSCode.WorkspaceFolder): Promise<SelectedTarget> {
  const uri = folder.uri.toString();
  if (!targets.selected(uri)) throw new Error("Select a saved CompuTwin target before opening its viewer.");
  await vscode.commands.executeCommand("memdev.resolveMachine", {workspaceUri: uri});
  const target = targets.selected(uri);
  if (!target) throw new Error("Machine inputs changed during resolution. Save them before opening the viewer.");
  await targets.verifySelected(uri, target);
  return target;
}

export async function viewerFolder(vscode:typeof VSCode,request?:{workspaceUri:string}):Promise<VSCode.WorkspaceFolder|undefined>{
  if(!vscode.workspace.isTrusted)throw new Error("Opening the viewer requires a trusted workspace.");
  if(request!==undefined && (!request || typeof request.workspaceUri!=="string"))throw new Error("Viewer arguments must identify an open workspace URI.");
  const folders=(vscode.workspace.workspaceFolders??[]).filter(folder=>folder.uri.scheme==="file");
  const active=vscode.window.activeTextEditor?.document.uri;
  const folder=request?folders.find(folder=>folder.uri.toString()===request.workspaceUri)
    :(active&&vscode.workspace.getWorkspaceFolder(active))||(folders.length===1?folders[0]
      :(await vscode.window.showQuickPick(folders.map(folder=>({label:folder.name,folder})),{title:"Select machine workspace"}))?.folder);
  if(!folder && (request || !folders.length))throw new Error("Open a workspace and select a CompuTwin target first.");
  return folder;
}
export function viewerLaunch(vscode:typeof VSCode,folder:VSCode.WorkspaceFolder,target:SelectedTarget):ViewerLaunch{
  const config=vscode.workspace.getConfiguration("memdev.viewer",folder.uri);
  const executable=config.get<string>("executable","computwin");
  const environment=config.get<Record<string,string>>("environment",{});
  if(typeof executable!=="string" || !executable || executable.includes("\0"))throw new Error("Set memdev.viewer.executable to the CompuTwin CLI.");
  if(!environment || typeof environment!=="object" || Array.isArray(environment)
    ||Object.values(environment).some(value=>typeof value!=="string"))throw new Error("Viewer environment values must be strings.");
  return {executable,environment,source:fileURLToPath(target.machineUri),cwd:folder.uri.fsPath};
}
