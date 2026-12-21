import {spawn} from "node:child_process";
import {mkdtemp, readFile, rm} from "node:fs/promises";
import {tmpdir} from "node:os";
import {join} from "node:path";
import {unsupportedFormat} from "@memdev/contracts";
import type {ViewerLaunch} from "./session.js";

export interface ViewerBackend {
  ready: Promise<string>;
  exited: Promise<void>;
  close(): Promise<void>;
}
export interface BackendOptions {
  startupTimeoutMs?: number;
  killGraceMs?: number;
}
/** Own only the backend launched for this panel. No browser-to-loopback access. */
export function startBackend(launch: ViewerLaunch, options: BackendOptions = {}): ViewerBackend {
  const startupTimeoutMs = options.startupTimeoutMs ?? 30_000;
  const killGraceMs = options.killGraceMs ?? 2_000;
  let closing: Promise<void> | undefined, stopping = false;
  let child: ReturnType<typeof spawn> | undefined;
  let directory: string | undefined;
  let diagnostic = "";
  let stopped = false;
  let resolveExit!: () => void, rejectExit!: (error: unknown) => void;
  const exited = new Promise<void>((resolve, reject) => {resolveExit=resolve; rejectExit=reject;});
  void exited.catch(()=>{});
  const cleanup = async () => {
    stopping = true;
    if (child && !stopped) {
      child.kill("SIGTERM");
      const killTimer = setTimeout(() => {
        if (child && !stopped) child.kill("SIGKILL");
      }, killGraceMs);
      killTimer.unref?.();
      try { await exited.catch(() => {}); }
      finally { clearTimeout(killTimer); }
    } else {
      await exited.catch(() => {});
    }
    if (directory) {
      const dir = directory;
      directory = undefined;
      await rm(dir, { recursive: true, force: true }).catch(() => {});
    }
  };
  const ready = (async () => {
    try {
      directory = await mkdtemp(join(tmpdir(), "computwin-panel-"));
      if (stopping) throw new Error("Viewer closed.");
      const receipt = join(directory, "ready.json");
      child = spawn(launch.executable, ["view", launch.source, "--no-open", "--port", "0", "--session-file", receipt], {
        cwd:launch.cwd, env:{...process.env,...launch.environment}, stdio:["ignore","ignore","pipe"], shell:false,
      });
      child.stderr?.on("data", chunk=>{diagnostic+=chunk.toString();});
      child.once("error", error=>{stopped=true;rejectExit(error);});
      child.once("exit", code=>{
        stopped=true;
        if (stopping || code===0) resolveExit();
        else rejectExit(new Error(diagnostic.trim() || `CompuTwin engine exited (${code}).`));
      });
      const deadline = Date.now() + startupTimeoutMs;
      while (!stopping && !stopped) {
        try {
          const data=JSON.parse(await readFile(receipt,"utf8"));
          const url=new URL(data.api_url);
          if(data.version!==1) throw new Error(unsupportedFormat("backend receipt", String(data.version), 1));
          if(url.protocol!=="http:" || url.hostname!=="127.0.0.1" || !url.port)
            throw new Error("Invalid CompuTwin backend address.");
          return url.origin;
        } catch(error) {
          const code = (error as NodeJS.ErrnoException).code;
          if (code!=="ENOENT" && !(error instanceof SyntaxError)) throw error;
        }
        if (Date.now() >= deadline) throw new Error("CompuTwin engine timed out waiting for ready receipt.");
        await new Promise(resolve=>setTimeout(resolve,30));
      }
      await exited;
      throw new Error(stopping ? "Viewer closed." : diagnostic.trim() || "Engine exited before becoming ready.");
    } catch(error) {
      if (!child) {stopped=true;rejectExit(error);}
      await cleanup();
      throw error;
    }
  })();
  void ready.catch(()=>{});
  return {ready,exited,close() {
    return closing ??= (async()=>{
      stopping=true;
      // A launch still creating its scratch observes stopping before spawn.
      if(child && !stopped) child.kill("SIGTERM");
      await ready.catch(()=>{});
      await cleanup();
    })();
  }};
}

/** Only read/analysis routes on the owned backend; never an arbitrary URL. */
export async function queryBackend(base: string, path: string, payload: unknown, binary: boolean, signal: AbortSignal) {
  const url=new URL(path,base);
  if(url.origin!==base || !(url.pathname.startsWith("/api/") || url.pathname.startsWith("/assets/"))
    || !path.startsWith("/") || path.startsWith("//"))
    throw new Error("Invalid viewer API path.");
  const headers = new Headers();
  if (payload != null) headers.set("Content-Type", "application/json");
  if (binary && url.pathname === "/api/packed/cables") headers.set("Accept", "application/octet-stream");
  const response=await fetch(url,{method:payload==null?"GET":"POST",
    headers,
    ...(payload==null?{}:{body:JSON.stringify(payload)}),signal,redirect:"error"});
  if(!response.ok) return {ok:false,status:response.status,error:await response.text()};
  return binary ? {ok:true,data:Buffer.from(await response.arrayBuffer()).toString("base64")}
    : {ok:true,data:await response.json()};
}
