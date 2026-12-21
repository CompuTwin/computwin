import type { CallOptions, MachineRequest, MachineResponse, MachineTool } from "../targetClient.js";
import type { MachineConnection } from "../machines.js";

type ReadTool = Exclude<MachineTool, "computwin_resolve_machine" | "computwin_release_machine">;

/** Editor views borrow a machine session. Superseding a view cancels its
 * publication, not the shared client's process ownership. Let its current read
 * settle, then reject the obsolete result. Client timeout, transport failure and
 * explicit owner close still interrupt the actual native operation.
 */
export async function readMachine<T extends ReadTool>(client: MachineConnection, tool: T,
  request: MachineRequest<T>, options: CallOptions = {}): Promise<MachineResponse<T>> {
  options.signal?.throwIfAborted();
  const result = await client.call(tool, request, options.timeoutMs === undefined ? {} : { timeoutMs: options.timeoutMs });
  options.signal?.throwIfAborted();
  return result;
}
