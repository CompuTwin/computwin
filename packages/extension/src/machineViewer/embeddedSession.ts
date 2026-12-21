import {startBackend,queryBackend,type ViewerBackend} from "./backend.js";
import type {ViewerLaunch,ViewerUpdate} from "./session.js";

/** Open/rebuild/query/close use case. Emits passive state; no editor dependency. */
export class EmbeddedSession {
  #generation=0;
  #tail=Promise.resolve();
  #backend: ViewerBackend | undefined;
  #base: string | undefined;
  #abort=new AbortController();
  #closed=false;
  state: ViewerUpdate={version:1,generation:0,status:"waiting",source:"",message:"Waiting for saved machine inputs."};
  constructor(private readonly emit:(state:ViewerUpdate)=>void,
    private readonly start:(launch:ViewerLaunch)=>ViewerBackend=startBackend) {}
  #publish(status:ViewerUpdate["status"],source:string,message:string):void {
    this.state={version:1,generation:this.#generation,status,source,message};
    this.emit(this.state);
  }
  update(launch:ViewerLaunch|undefined,message:string,status:"waiting"|"error"="waiting"):Promise<void> {
    if(this.#closed) return Promise.resolve();
    const generation=++this.#generation;
    this.#abort.abort();this.#abort=new AbortController();this.#base=undefined;
    this.#publish(launch?"waiting":status,launch?.source??"",launch?"Building saved machine…":message);
    // Close immediately, including a backend still preparing its first model.
    const stop=this.#backend?.close();
    this.#tail=this.#tail.then(async()=>{
      await stop;
      if(this.#closed || generation!==this.#generation) return;
      this.#backend=undefined;
      if(!launch)return;
      const backend=this.start(launch);this.#backend=backend;
      const current=()=>!this.#closed && generation===this.#generation;
      let readyFailed=false;
      void backend.ready.then(base=>{
        if(!current())return;
        this.#base=base;this.#publish("ready",launch.source,"Loading saved machine…");
      },error=>{
        readyFailed=true;
        if(current())this.#publish("error",launch.source,String(error instanceof Error?error.message:error));
      });
      void backend.exited.then(()=>{
        if(current() && !readyFailed){this.#base=undefined;this.#publish("error",launch.source,"Machine engine stopped. Reload to restart.");}
      },error=>{
        if(current() && !readyFailed){this.#base=undefined;this.#publish("error",launch.source,String(error instanceof Error?error.message:error));}
      });
    }).catch(error=>{if(generation===this.#generation)this.#publish("error",launch?.source??"",String(error));});
    return this.#tail;
  }
  async request(generation:number,path:string,payload:unknown,binary:boolean):Promise<unknown> {
    if(this.#closed || generation!==this.#generation || !this.#base) return {ok:false,error:"Machine changed or is unavailable."};
    try {return await queryBackend(this.#base,path,payload,binary,this.#abort.signal);}
    catch(error){return {ok:false,error:String(error instanceof Error?error.message:error)};}
  }
  async close():Promise<void>{
    if(this.#closed){await this.#tail;await this.#backend?.close();return;}
    this.#closed=true;++this.#generation;this.#abort.abort();this.#base=undefined;
    const stop=this.#backend?.close();
    await this.#tail;await stop;await this.#backend?.close();
  }
}
