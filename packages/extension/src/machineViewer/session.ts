import { spawn } from "node:child_process";
import { mkdtemp, rename, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";

/** Passive editor-to-viewer state. A generation identifies an editor event, not a source hash. */
export interface ViewerUpdate {
  version: 1; generation: number; status: "ready" | "waiting" | "error" | "closed";
  source: string; message: string;
}
export interface ViewerSession {
  publish(update: ViewerUpdate): Promise<void>;
  close(): Promise<void>;
  readonly exited: Promise<void>;
}
export interface ViewerLaunch {
  executable: string; source: string; cwd: string; environment: Record<string, string>;
}
export interface OpenViewerOptions {
  closeTimeoutMs?: number;
  killTimeoutMs?: number;
}
export type OpenViewer = (launch: ViewerLaunch, options?: OpenViewerOptions) => Promise<ViewerSession>;

/** Local process adapter. The desktop owns its backend; closing the feed asks
 * the desktop to stop that backend and exit before its files are removed.
 */
export const openViewer: OpenViewer = async (launch, options = {}) => {
  const closeTimeoutMs = options.closeTimeoutMs ?? 2_000;
  const killTimeoutMs = options.killTimeoutMs ?? 1_000;
  const directory = await mkdtemp(join(tmpdir(), "computwin-editor-view-"));
  const path = join(directory, "session.json");
  let generation = 0;
  let tail = Promise.resolve();
  let closing: Promise<void> | undefined;
  let ended = false;
  const publish = (update: ViewerUpdate): Promise<void> => {
    generation = Math.max(generation, update.generation);
    const next = tail.then(async () => {
      if (ended) return;
      await writeFile(path + ".next", JSON.stringify(update), { mode: 0o600 });
      await rename(path + ".next", path);
    });
    tail = next.catch(() => {});
    return next;
  };
  await publish({version: 1, generation: 0, status: "waiting", source: launch.source, message: "Connecting to VS Code…"});
  const child = spawn(launch.executable, ["view", launch.source, "--editor-session", path], {
    cwd: launch.cwd, env: { ...process.env, ...launch.environment }, stdio: ["ignore", "ignore", "pipe"], shell: false,
  });
  let stderr = "";
  child.stderr?.on("data", chunk => { stderr += chunk.toString(); });
  const exited = new Promise<void>((resolve, reject) => {
    child.once("error", reject);
    child.once("exit", (code, signal) => {
      if (code === 0) resolve();
      else reject(new Error(`CompuTwin viewer exited (${signal ?? code}): ${stderr.trim()}`));
    });
  }).finally(async () => { ended = true; await tail.catch(() => {}); await rm(directory, { recursive: true, force: true }); });
  // A failed executable can settle before the caller installs its own observer.
  void exited.catch(() => {});
  try {
    await new Promise<void>((resolve, reject) => { child.once("spawn", resolve); child.once("error", reject); });
  } catch (error) { await exited.catch(() => {}); throw error; }
  return { publish, exited, close() {
    return closing ??= (async () => {
      if (!ended) {
        await publish({version: 1, generation: ++generation, status: "closed", source: launch.source, message: "Editor session closed."}).catch(() => {});
      }
      if (!ended) {
        let term: ReturnType<typeof setTimeout> | undefined;
        let kill: ReturnType<typeof setTimeout> | undefined;
        let giveUp: ReturnType<typeof setTimeout> | undefined;
        await Promise.race([
          exited.catch(() => {}),
          new Promise<void>(resolve => {
            term = setTimeout(() => {
              if (!ended) child.kill("SIGTERM");
              kill = setTimeout(() => {
                if (!ended) child.kill("SIGKILL");
                giveUp = setTimeout(resolve, 500);
                giveUp.unref?.();
              }, killTimeoutMs);
              kill.unref?.();
            }, closeTimeoutMs);
            term.unref?.();
          }),
        ]);
        clearTimeout(term);
        clearTimeout(kill);
        clearTimeout(giveUp);
      }
    })();
  } };
};
