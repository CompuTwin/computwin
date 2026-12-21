import type * as VSCode from "vscode";
import { createHash } from "node:crypto";
import { constants, type BigIntStats } from "node:fs";
import { access, realpath, stat } from "node:fs/promises";
import { isAbsolute } from "node:path";
import { encodeJson, parseJson } from "@memdev/contracts";

export const serverSettings = "memdev.computwin";
export interface ServerLaunch {
  readonly folderUri: string; readonly label: string; readonly version: string;
  readonly command: string; readonly args: readonly string[]; readonly cwd: string;
  /** Model path roots for the extension-owned CLI session. */
  readonly roots: readonly string[]; readonly env: Readonly<Record<string, string>>;
}
const hash = (value: unknown): string => createHash("sha256").update(encodeJson(value)).digest("hex");
const identity = (value: BigIntStats): string[] => [value.dev, value.ino, value.size, value.mtimeNs, value.ctimeNs].map(String);
const literal = (value: unknown): value is string => typeof value === "string"
  && !value.includes("\0") && !value.includes("${");

/** Capture explicit launch settings without spawning a process or inventing
 * native flags. No shell, tilde, PATH lookup or variable interpolation is used.
 */
export async function readServerLaunch(vscode: typeof VSCode, folder: VSCode.WorkspaceFolder): Promise<ServerLaunch | undefined> {
  if (!vscode.workspace.isTrusted || folder.uri.scheme !== "file") return;
  const configuration = vscode.workspace.getConfiguration(serverSettings, folder.uri);
  const executable = configuration.get<unknown>("executable", "");
  if (executable === "") return;
  const encoded = encodeJson({ executable, args: configuration.get<unknown>("args", []),
    environment: configuration.get<unknown>("environment", {}) });
  const raw = parseJson(encoded, { maxBytes: Buffer.byteLength(encoded), maxDepth: 8 }).value as Record<string, unknown>;
  if (!literal(raw.executable) || !isAbsolute(raw.executable)) throw new Error("CompuTwin executable must be an absolute filesystem path.");
  if (!Array.isArray(raw.args) || raw.args.some(arg => !literal(arg))) throw new Error("CompuTwin args must contain literal strings without variable interpolation.");
  if (!raw.environment || typeof raw.environment !== "object" || Array.isArray(raw.environment)) throw new Error("CompuTwin environment must be an object of literal strings.");
  const entries = Object.entries(raw.environment);
  if (entries.some(([name, value]) => !/^[A-Za-z_][A-Za-z0-9_]*$/.test(name) || !literal(value))) {
    throw new Error("CompuTwin environment must contain named literal string values.");
  }
  const args = Object.freeze([...raw.args] as string[]);
  const env = Object.freeze(Object.fromEntries(entries.sort(([a], [b]) => a < b ? -1 : a > b ? 1 : 0)) as Record<string, string>);
  const cwd = await realpath(folder.uri.fsPath), command = await realpath(raw.executable);
  const directory = await stat(cwd, { bigint: true }), binary = await stat(command, { bigint: true });
  if (!directory.isDirectory()) throw new Error("CompuTwin workspace must name a directory.");
  if (!binary.isFile()) throw new Error("CompuTwin executable must name a regular file.");
  await access(command, constants.X_OK);
  const directoryKey = identity(directory).slice(0, 2), binaryKey = identity(binary);
  if (await realpath(folder.uri.fsPath) !== cwd || await realpath(raw.executable) !== command
    || JSON.stringify(directoryKey) !== JSON.stringify(identity(await stat(cwd, { bigint: true })).slice(0, 2))
    || JSON.stringify(binaryKey) !== JSON.stringify(identity(await stat(command, { bigint: true })))) throw new Error("CompuTwin launch paths changed while being checked.");
  if (!vscode.workspace.isTrusted) return;
  const folderUri = folder.uri.toString();
  const label = `CompuTwin: ${folder.name.replace(/[\x00-\x1f\x7f]/g, "_").slice(0, 80)} (${hash(folderUri).slice(0, 12)})`;
  // This is configuration/file metadata identity for host cache invalidation,
  // not a content digest or proof of the server's runtime capabilities.
  const version = hash({ folderUri, label, cwd, directoryKey, command, binaryKey, args, env });
  return Object.freeze({ folderUri, label, version, command, args, cwd, roots: Object.freeze([cwd]), env });
}
