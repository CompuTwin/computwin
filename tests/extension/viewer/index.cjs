const assert=require("node:assert/strict");
const fs=require("node:fs/promises");
const path=require("node:path");
const vscode=require("vscode");
const delay=ms=>new Promise(resolve=>setTimeout(resolve,ms));

async function captureDetached(port){
  const endpoints=await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
  const pages=endpoints.filter(item=>item.type==='page');
  assert.ok(pages.length>=2,'Pop Out must create another actual editor window');
  await fs.writeFile(path.join(path.dirname(process.env.MEMDEV_EXTENSION_REPORT),'windows.json'),JSON.stringify(pages.map(item=>({type:item.type,url:item.url})),null,2));
  const page=pages.find(item=>!item.url.includes('workbench.'));
  if(!page)return;
  const socket=new WebSocket(page.webSocketDebuggerUrl);
  await new Promise((resolve,reject)=>{socket.addEventListener('open',resolve,{once:true});socket.addEventListener('error',reject,{once:true});});
  try{
    const result=new Promise(resolve=>socket.addEventListener('message',event=>{const data=JSON.parse(event.data);if(data.id===1)resolve(data.result);}));
    socket.send(JSON.stringify({id:1,method:'Page.captureScreenshot',params:{format:'png'}}));
    const image=await result;
    if(image?.data)await fs.writeFile(path.join(path.dirname(process.env.MEMDEV_EXTENSION_REPORT),'detached.png'),Buffer.from(image.data,'base64'));
  }finally{socket.close();}
}
async function clickPopOut(port){
  const endpoints=await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
  for(const endpoint of endpoints){
    if(!endpoint.webSocketDebuggerUrl || !["page","iframe"].includes(endpoint.type))continue;
    const socket=new WebSocket(endpoint.webSocketDebuggerUrl),pending=new Map(),contexts=[];
    let serial=0;
    await new Promise((resolve,reject)=>{socket.addEventListener('open',resolve,{once:true});socket.addEventListener('error',reject,{once:true});});
    socket.addEventListener('message',event=>{
      const data=JSON.parse(event.data);
      if(data.id){const waiter=pending.get(data.id);pending.delete(data.id);waiter?.(data.result);}
      if(data.method==='Runtime.executionContextCreated')contexts.push(data.params.context.id);
    });
    const send=(method,params={})=>new Promise(resolve=>{
      const id=++serial;pending.set(id,resolve);socket.send(JSON.stringify({id,method,params}));
    });
    try{
      await send('Runtime.enable');await delay(100);
      if(endpoint.type==='page') {
        const image=await send('Page.captureScreenshot',{format:'png'});
        if(image?.data)await fs.writeFile(path.join(path.dirname(process.env.MEMDEV_EXTENSION_REPORT),'embedded.png'),Buffer.from(image.data,'base64'));
      }
      for(const contextId of contexts){
        const result=await send('Runtime.evaluate',{contextId,returnByValue:true,
          expression:"(()=>{const button=document.getElementById('popout');if(!button)return false;const box=button.getBoundingClientRect();if(document.elementFromPoint(box.x+box.width/2,box.y+box.height/2)!==button)return false;button.click();return true;})()"});
        if(result?.result?.value===true)return true;
      }
    }finally{socket.close();}
  }
  return false;
}

exports.run=async()=>{
 const report=process.env.MEMDEV_EXTENSION_REPORT;
 const extension=vscode.extensions.getExtension('racktwin.memdev');assert.ok(extension);
 const targets=await extension.activate(),views=targets.machineViewers;
 const folder=vscode.workspace.workspaceFolders[0],workspaceUri=folder.uri.toString();
 const state=()=>views.states()[0];
 async function until(predicate,label){
  for(let i=0;i<600;i++){
   if(state()?.rendererError)throw new Error(state().rendererError);
   if(predicate())return;
   await delay(100);
  }
  assert.fail(label+': '+JSON.stringify(state()));
 }
 async function replace(document,text){
  const edit=new vscode.WorkspaceEdit();
  edit.replace(document.uri,new vscode.Range(document.positionAt(0),document.positionAt(document.getText().length)),text);
  assert.equal(await vscode.workspace.applyEdit(edit),true);
 }
 const checks=[];
 try{
  await vscode.commands.executeCommand('memdev.selectTarget',{workspaceUri,profile:'test'});
  await vscode.commands.executeCommand('memdev.openMachineViewer',{workspaceUri});
  await until(()=>state()?.rendered?.devices===11,'real embedded initial geometry');
  checks.push('Godot WebGL renders eleven real engine devices');
  const manifestUri=vscode.Uri.joinPath(folder.uri,'memdev.json');
  const manifest=await vscode.workspace.openTextDocument(manifestUri);
  const profile=JSON.parse(manifest.getText()).profiles.test;
  const relativeModel=profile.machine, name=path.basename(relativeModel);
  const sqlite=name==='model.sqlite';
  const target=path.join(folder.uri.fsPath,relativeModel);
  const sealName=sqlite ? 'model.sqlite.json' : name;
  const sealed=(directory,file)=>path.join(folder.uri.fsPath,directory+'.graph',file);
  const machine=sqlite ? manifest : await vscode.workspace.openTextDocument(vscode.Uri.file(target));
  const original=machine.getText();
  const smaller=await fs.readFile(sealed('smaller',name),sqlite ? undefined : 'utf8');
  const saveModel=async variant=>{
    await fs.copyFile(sealed(variant,path.join('trust',sealName)),sealed('machine',path.join('trust',sealName)));
    if(sqlite)await fs.copyFile(sealed(variant,name),target);
    return machine.save();
  };
  if(sqlite)assert.notDeepEqual(smaller,await fs.readFile(target));
  else assert.notEqual(smaller,original);
  await replace(machine,sqlite ? original+'\n' : smaller);
  await until(()=>state()?.state.status==='waiting','unsaved state');
  checks.push('unsaved state');
  assert.equal(await saveModel('smaller'),true);
  await until(()=>state()?.rendered?.devices===6,'saved geometry changes');
  checks.push('save rebuilds embedded scene to six devices');
  if(sqlite)await fs.writeFile(target,'{ invalid model\n');
  else { await replace(machine,'{ invalid model\n'); await machine.save(); }
  await until(()=>state()?.state.status==='error','invalid input error');
  checks.push('invalid saved input is explicit');
  await replace(machine,original);await saveModel('original');
  await until(()=>state()?.rendered?.devices===11,'repair recovers');
  checks.push('repair recovers original geometry');
  assert.equal(await clickPopOut(Number(process.env.COMPUTWIN_VIEWER_DEBUG_PORT)),true,'actual Pop Out button found');
  await until(()=>state()?.popOuts===1,'pop out handled');
  await delay(1000);
  await until(()=>state()?.rendered?.devices===11,'detached scene rehydration');
  assert.equal(views.states().length,1);
  assert.equal(state().rendered.devices,11);
  checks.push('actual Pop Out button moves existing live viewer');
  // Edit after detachment: this verifies the moved view still receives updates.
  await replace(machine,smaller);await saveModel('smaller');
  await until(()=>state()?.rendered?.devices===6,'detached viewer refreshes');
  checks.push('detached viewer remains connected to saved changes');
  await delay(500);
  await captureDetached(Number(process.env.COMPUTWIN_VIEWER_DEBUG_PORT));
  const tab=vscode.window.tabGroups.all.flatMap(group=>group.tabs).find(tab=>tab.input instanceof vscode.TabInputWebview);
  assert.ok(tab,'viewer tab remains owned after detachment');
  assert.equal(await vscode.window.tabGroups.close(tab),true);
  await until(()=>views.states().length===0,'closing viewer tab');
  await views.close();
  checks.push('closing detached tab settles the owned session');
  await fs.writeFile(report,JSON.stringify({status:'passed',checks,observations:views.states(),vscode:vscode.version},null,2));
 }catch(error){
  await fs.writeFile(report,JSON.stringify({status:'failed',checks,error:String(error),observations:views.states()},null,2));
  throw error;
 }finally{
  await views.close();
  assert.equal(views.states().length,0);
 }
};
