(() => {
  const root=document.currentScript.dataset.root;
  const vscode=acquireVsCodeApi();
  const status=document.getElementById('status');
  const client=crypto.randomUUID();
  let state, stateCallback, replyCallback;
  window.computwinHost = {
    attach(onState,onReply) {
      stateCallback=onState; replyCallback=onReply;
      if(state) stateCallback(JSON.stringify(state));
      vscode.postMessage({kind:'ready'});
    },
    request(json) { vscode.postMessage({...JSON.parse(json),kind:'api',client,generation:state?.generation}); },
    reload() { vscode.postMessage({kind:'reload'}); },
    rendered(json) {
      const data=JSON.parse(json);
      status.textContent=`${data.racks} racks · ${data.devices} devices · ${state?.source??''}`;
      vscode.postMessage({kind:'rendered',...data,generation:state?.generation});
    },
  };
  window.addEventListener('message', event => {
    const message=event.data;
    if(message.kind==='state') {
      state=message.state;
      status.textContent=state.message;
      stateCallback?.(JSON.stringify(state));
    } else if(message.kind==='reply' && message.client===client) replyCallback?.(JSON.stringify(message.reply));
    else if(message.kind==='error') status.textContent=message.message;
  });
  document.getElementById('popout').addEventListener('click',()=>vscode.postMessage({kind:'popout'}));
  document.getElementById('reload').addEventListener('click',()=>vscode.postMessage({kind:'reload'}));
  const canvas=document.getElementById('canvas'),viewport=document.getElementById('viewport');
  const resize=()=>{
    canvas.width=Math.max(1,Math.round(viewport.clientWidth*devicePixelRatio));
    canvas.height=Math.max(1,Math.round(viewport.clientHeight*devicePixelRatio));
  };
  new ResizeObserver(resize).observe(viewport);resize();
  const engine=new Engine({executable:root+'/viewer',mainPack:root+'/viewer.pck',canvas:document.getElementById('canvas'),
    canvasResizePolicy:0,focusCanvas:false,ensureCrossOriginIsolationHeaders:false,
    onPrintError:message=>console.error(message)});
  engine.startGame().catch(error=>{
    status.textContent='Viewer unavailable: '+error.message;
    vscode.postMessage({kind:'rendererError',message:String(error)});
  });
})();
