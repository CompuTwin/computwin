// Local static preview and Chrome DevTools access; uses an isolated browser profile.
import {spawn} from 'node:child_process';
import {createServer} from 'node:http';
import {readFile, mkdir, mkdtemp, stat} from 'node:fs/promises';
import {join, resolve, extname, sep} from 'node:path';
import {once} from 'node:events';

export const delay = ms => new Promise(resolve => setTimeout(resolve, ms));

class DevTools {
  constructor(socket) {
    this.socket=socket; this.serial=0; this.pending=new Map(); this.events=[];
    socket.addEventListener('message', event=>{
      const message=JSON.parse(event.data);
      if (message.id) {
        const waiter=this.pending.get(message.id); this.pending.delete(message.id);
        if (waiter) message.error ? waiter.reject(new Error(JSON.stringify(message.error))) : waiter.resolve(message.result);
      } else this.events.push(message);
    });
    socket.addEventListener('close',()=>{for(const waiter of this.pending.values())waiter.reject(new Error('Browser closed'));this.pending.clear();});
  }
  send(method,params={}) {
    if (this.socket.readyState !== WebSocket.OPEN) return Promise.reject(new Error('Browser connection is closed'));
    const id=++this.serial;
    return new Promise((resolve,reject)=>{
      this.pending.set(id,{resolve,reject});
      try {this.socket.send(JSON.stringify({id,method,params}));}
      catch(error) {this.pending.delete(id);reject(error);}
    });
  }
  async evaluate(expression) {
    const reply=await this.send('Runtime.evaluate',{expression,awaitPromise:true,returnByValue:true});
    if(reply.exceptionDetails)throw new Error(JSON.stringify(reply.exceptionDetails));
    return reply.result.value;
  }
}

export async function startWikiServer(root,port=0) {
  root=resolve(root);
  const types={'.html':'text/html','.js':'text/javascript','.mjs':'text/javascript','.json':'application/json','.css':'text/css','.svg':'image/svg+xml','.png':'image/png','.mp4':'video/mp4','.vtt':'text/vtt','.txt':'text/plain'};
  const server=createServer(async(req,res)=>{
    try {
      const pathname=decodeURIComponent(new URL(req.url,'http://localhost').pathname);
      let path=resolve(root,'.'+pathname);
      if(path!==root&&!path.startsWith(root+sep)){res.writeHead(403).end();return;}
      if((await stat(path)).isDirectory())path=join(path,'index.html');
      const data=await readFile(path);
      const headers={'Content-Type':types[extname(path)]??'application/octet-stream','Cache-Control':'no-store','Accept-Ranges':'bytes'};
      const range=req.headers.range?.match(/^bytes=(\d*)-(\d*)$/);
      if(range) {
        const start=range[1]?Number(range[1]):Math.max(0,data.length-Number(range[2]));
        const end=range[1]&&range[2]?Math.min(Number(range[2]),data.length-1):data.length-1;
        if(start>end||start>=data.length){res.writeHead(416,{'Content-Range':`bytes */${data.length}`}).end();return;}
        res.writeHead(206,{...headers,'Content-Range':`bytes ${start}-${end}/${data.length}`,'Content-Length':end-start+1}).end(req.method==='HEAD'?undefined:data.subarray(start,end+1));
      } else res.writeHead(200,{...headers,'Content-Length':data.length}).end(req.method==='HEAD'?undefined:data);
    } catch {res.writeHead(404).end('Not found');}
  });
  server.listen(port,'127.0.0.1');await once(server,'listening');
  const base=`http://127.0.0.1:${server.address().port}`;
  return {server,base};
}

export async function openWiki({root,output,width=1440,height=1000,chrome=process.env.CHROME_BIN??'/Applications/Google Chrome.app/Contents/MacOS/Google Chrome'}) {
  output=resolve(output);await mkdir(output,{recursive:true});
  // Each invocation owns its profile, including when an evidence directory is
  // reused. A previous DevToolsActivePort must never select another session.
  const profile=await mkdtemp(join(output,'browser-profile-'));
  const {server,base}=await startWikiServer(root);
  const errors=[];
  let child,closed,spawnError,port,client,socket,closing;
  const close=()=>closing??=(async()=>{
    socket?.close();
    if(child) {
      if(child.exitCode===null&&child.signalCode===null&&!spawnError)child.kill('SIGTERM');
      await closed;
    }
    server.closeAllConnections();await new Promise(resolve=>server.close(resolve));
  })();
  try {
    child=spawn(chrome,['--headless=new','--no-first-run','--no-default-browser-check','--disable-background-networking','--disable-component-update','--disable-sync','--disable-extensions','--remote-debugging-port=0','--user-data-dir='+profile,`--window-size=${width},${height}`,'about:blank'],{stdio:['ignore','ignore','pipe']});
    closed=new Promise(resolve=>child.once('close',resolve));
    child.stderr.on('data',data=>errors.push(data));
    child.on('error',error=>{spawnError=error;});
    for(let i=0;i<150;i++) {
      if(spawnError)throw spawnError;
      if(child.exitCode!==null||child.signalCode!==null)throw new Error('Chrome exited before connecting: '+Buffer.concat(errors).toString());
      try {port=Number((await readFile(join(profile,'DevToolsActivePort'),'utf8')).split('\n')[0]);break;} catch {}
      await delay(100);
    }
    if(!port)throw new Error('Chrome did not expose its debugging port');
    const target=await (await fetch(`http://127.0.0.1:${port}/json/new?about:blank`,{method:'PUT'})).json();
    socket=new WebSocket(target.webSocketDebuggerUrl);
    await new Promise((resolve,reject)=>{socket.addEventListener('open',resolve,{once:true});socket.addEventListener('error',reject,{once:true});});
    client=new DevTools(socket);
    await client.send('Page.enable');await client.send('Runtime.enable');
    await client.send('Emulation.setDeviceMetricsOverride',{width,height,deviceScaleFactor:1,mobile:false});
  } catch(error) {
    await close();throw error;
  }
  return {base,client,close};
}
