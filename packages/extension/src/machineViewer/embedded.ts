import type * as VSCode from "vscode";
import {access} from "node:fs/promises";
import type {WorkspaceTargets,SelectedTarget} from "../configuration.js";
import {EmbeddedSession} from "./embeddedSession.js";
import {viewerFolder,viewerLaunch,prepareViewerTarget} from "./inputs.js";
import {viewerHtml} from "./html.js";

interface Entry {
  folder:VSCode.WorkspaceFolder;panel:VSCode.WebviewPanel;session:EmbeddedSession;
  lastTarget:SelectedTarget|undefined;lastState:string;subscriptions:VSCode.Disposable[];
  rendered?:{racks:number;devices:number};rendererError?:string;popOuts:number;
}
/** VS Code service: select a workspace, route protocol messages, present outcomes. */
export class EmbeddedViewers implements VSCode.Disposable {
  #entries=new Map<string,Entry>();
  #subscriptions:VSCode.Disposable[]=[];
  #closing=new Set<Promise<void>>();
  #disposed=false;
  constructor(private readonly vscode:typeof VSCode,private readonly targets:WorkspaceTargets,
    private readonly extensionUri:VSCode.Uri) {
    this.#subscriptions.push(
      vscode.commands.registerCommand("memdev.openMachineViewer",async(request?:{workspaceUri:string})=>{
        try{await this.open(request);}catch(error){this.#report(error);throw error;}
      }),
      targets.onDidChangeState(state=>{this.#update(state.folderUri);}),
      targets.onDidChangeTarget(event=>{if(event.kind==="removed")this.#remove(event.folderUri);}),
    );
  }
  /** Passive runtime observations for diagnostics and integration checks. */
  states() {return [...this.#entries.values()].map(entry=>({
    workspaceUri:entry.folder.uri.toString(),state:entry.session.state,
    rendered:entry.rendered,rendererError:entry.rendererError,popOuts:entry.popOuts,
  }));}
  #report(error:unknown):void {if(!this.#disposed)void this.vscode.window.showErrorMessage("CompuTwin viewer: "+String(error instanceof Error?error.message:error));}
  async open(request?:{workspaceUri:string}):Promise<void>{
    if(this.#disposed)return;
    const folder=await viewerFolder(this.vscode,request);if(!folder||this.#disposed)return;
    const uri=folder.uri.toString();
    const existing=this.#entries.get(uri);if(existing){existing.panel.reveal();return;}
    const target=this.targets.selected(uri);if(!target)throw new Error("Select a saved CompuTwin target before opening its viewer.");
    const assets=this.vscode.Uri.joinPath(this.extensionUri,"build","viewer");
    try{await access(this.vscode.Uri.joinPath(assets,"viewer.wasm").fsPath);}
    catch{throw new Error("Embedded viewer assets are missing. Build them with scripts/desktop/export_web.py, or use CompuTwin: Open Detached Machine Viewer.");}
    await prepareViewerTarget(this.vscode,this.targets,folder);
    if(this.#disposed || !this.vscode.workspace.isTrusted
      || !this.vscode.workspace.workspaceFolders?.some(current=>current.uri.toString()===uri))return;
    // A second command can arrive while checking packaged assets.
    if(this.#entries.has(uri)){this.#entries.get(uri)!.panel.reveal();return;}
    const panel=this.vscode.window.createWebviewPanel("computwin.machineViewer","CompuTwin · "+folder.name,
      this.vscode.ViewColumn.Beside,{enableScripts:true,retainContextWhenHidden:true,localResourceRoots:[assets]});
    const session=new EmbeddedSession(state=>{void panel.webview.postMessage({kind:"state",state});});
    const entry:Entry={folder,panel,session,lastTarget:undefined,lastState:"",subscriptions:[],popOuts:0};
    this.#entries.set(uri,entry);
    entry.subscriptions.push(panel.onDidDispose(()=>this.#remove(uri)),
      panel.webview.onDidReceiveMessage(message=>{void this.#message(entry,message).catch(error=>this.#report(error));}));
    panel.webview.html=viewerHtml(panel.webview,assets);
    this.#update(uri);
  }
  #update(uri:string,force=false):void{
    const entry=this.#entries.get(uri);if(!entry||this.#disposed)return;
    const target=this.targets.selected(uri),state=this.targets.states().find(state=>state.folderUri===uri);
    const key=target?"ready":`${state?.status}:${state?.message}`;
    if(!force && entry.lastState===key && entry.lastTarget===target)return;
    entry.lastState=key;entry.lastTarget=target;delete entry.rendered;delete entry.rendererError;
    try{void entry.session.update(target?viewerLaunch(this.vscode,entry.folder,target):undefined,
      state?.message??"Waiting for saved machine inputs.",state?.status==="error"?"error":"waiting");}
    catch(error){void entry.session.update(undefined,String(error),"error");}
  }
  async #message(entry:Entry,message:unknown):Promise<void>{
    if(this.#entries.get(entry.folder.uri.toString())!==entry||!message||typeof message!=="object")return;
    const input=message as Record<string,unknown>;
    if(input.kind==="ready"){delete entry.rendered;await entry.panel.webview.postMessage({kind:"state",state:entry.session.state});}
    else if(input.kind==="reload")this.#update(entry.folder.uri.toString(),true);
    else if(input.kind==="popout"){
      // VS Code moves this exact webview, preserving its scene and backend.
      entry.panel.reveal();
      await this.vscode.commands.executeCommand("workbench.action.moveEditorToNewWindow");
      entry.popOuts++;
    }else if(input.kind==="rendered" && input.generation===entry.session.state.generation
      && entry.session.state.status==="ready" && typeof input.racks==="number" && typeof input.devices==="number"){
      entry.rendered={racks:input.racks,devices:input.devices};
    }else if(input.kind==="api" && typeof input.id==="number" && typeof input.path==="string" && typeof input.generation==="number"){
      const result=await entry.session.request(input.generation,input.path,input.payload,input.binary===true);
      await entry.panel.webview.postMessage({kind:"reply",client:input.client,reply:{id:input.id,result}});
    }else if(input.kind==="rendererError" && typeof input.message==="string"){entry.rendererError=input.message;this.#report(input.message);}
  }
  #remove(uri:string):void{
    const entry=this.#entries.get(uri);if(!entry)return;
    this.#entries.delete(uri);for(const item of entry.subscriptions)item.dispose();
    entry.panel.dispose();
    const work=entry.session.close();this.#closing.add(work);
    void work.then(()=>{this.#closing.delete(work);},error=>{this.#closing.delete(work);this.#report(error);});
  }
  dispose():void{
    if(this.#disposed)return;this.#disposed=true;
    for(const item of this.#subscriptions)item.dispose();
    for(const uri of this.#entries.keys())this.#remove(uri);
  }
  async close():Promise<void>{this.dispose();await Promise.all(this.#closing);}
}
