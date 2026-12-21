import type * as VSCode from "vscode";
import { encodeJson, type MemdevCodeContextRequest } from "@memdev/contracts";
import { CodeContexts } from "./context.js";
import { CodeContextError, codeContextError } from "./pages.js";

export const codeContextToolName = "memdev_get_code_context";

/** Stable editor tool entry point. Source capture, role resolution and final
 * publication remain in CodeContexts; this adapter never reads storage or
 * creates a native session. A matching selected/resolved session is required.
 */
export class CodeContextTool implements VSCode.LanguageModelTool<MemdevCodeContextRequest> {
  constructor(private readonly vscode: typeof VSCode, private readonly contexts: CodeContexts) {}

  async invoke(options: VSCode.LanguageModelToolInvocationOptions<MemdevCodeContextRequest>,
    token: VSCode.CancellationToken): Promise<VSCode.LanguageModelToolResult> {
    const controller = new AbortController();
    const cancellation = token.onCancellationRequested(() => controller.abort());
    try {
      if (token.isCancellationRequested) controller.abort();
      if (controller.signal.aborted) throw new CodeContextError("CANCELLED", "Code-context request was cancelled.");
      if (!this.vscode.workspace.isTrusted) throw new CodeContextError("MACHINE_UNAVAILABLE", "Code context requires a trusted workspace.");
      const request = this.contexts.pages.request(options.input);
      const uri = this.vscode.Uri.parse(request.source_uri);
      const folder = this.vscode.workspace.getWorkspaceFolder(uri);
      if (!folder || folder.uri.scheme !== "file") throw new CodeContextError("WORKSPACE_NOT_FOUND", "Source must belong to an open filesystem workspace.");
      const document = this.vscode.workspace.textDocuments.find(value => !value.isClosed && value.uri.toString() === uri.toString());
      let published: VSCode.LanguageModelToolResult | undefined;
      const response = await this.contexts.request(request, { folderUri: folder.uri.toString(), language: document?.languageId ?? (/\.pyi?$/i.test(uri.path) ? "python" : "plaintext") },
        { signal: controller.signal, consume: current => {
          // Assemble the delivered payload during the final synchronous source
          // verification. Its revision remains a receipt after a later edit.
          published = new this.vscode.LanguageModelToolResult([new this.vscode.LanguageModelTextPart(encodeJson(current))]);
        } });
      return response.status === "ok" && published ? published
        : new this.vscode.LanguageModelToolResult([new this.vscode.LanguageModelTextPart(encodeJson(response))]);
    } catch (error) {
      return new this.vscode.LanguageModelToolResult([new this.vscode.LanguageModelTextPart(encodeJson(codeContextError(error)))]);
    } finally { cancellation.dispose(); }
  }
}
