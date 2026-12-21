import { children } from "./syntax.js";
import type { Node } from '@vscode/tree-sitter-wasm';
import { validateContract, type MemdevCommonDiagnostic, type MemdevIntentDeclaration, type MemdevCommonIntentInput } from '@memdev/contracts';
import type { SourceExtraction, SourceScope } from '@memdev/core';
import { capturePythonSource, type PythonSourceInput } from './source.js';
import { parsePython } from './parser.js';
import { inventoryPythonScopes } from './scopes.js';
import { workloadIntent } from './workload.js';
import { annotatedParts, memoryIntent, unwrapType } from './annotated.js';
export const pythonAdapterIdentity = Object.freeze({ name: 'memdev.python.tree-sitter', version: '0.1.0' });

/** Use-case process: capture, parse, inventory, extract supported literals, dispose. */
export async function extractPython(input: PythonSourceInput, signal?: AbortSignal): Promise<SourceExtraction> {
  const source = capturePythonSource(input);
  const parsed = await parsePython(source, signal ? { signal } : {});
  if (parsed.state === 'unavailable') return { source: source.source, extraction: { state: 'unavailable', reason: parsed.reason }, scopes: [], declarations: [], diagnostics: [] };
  const session = parsed.session, diagnostics: MemdevCommonDiagnostic[] = [], declarations: MemdevIntentDeclaration[] = [];
  function location(node: Node) { return { uri: source.source.uri, sha256: source.source.sha256, span: session.span(node) }; }
  function diagnostic(node: Node, code: string, message: string): void {
    diagnostics.push(validateContract('https://computwin.invalid/contracts/memdev/v1/common.schema.json#/$defs/Diagnostic', {
      id: `python:${source.source.sha256}:${node.startIndex}:${diagnostics.length}`, code, severity: 'warning', message, location: location(node) }));
  }
  function declaration(node: Node, scope: SourceScope, read: () => MemdevCommonIntentInput): void {
    try {
      const intent = read();
      declarations.push(validateContract('https://computwin.invalid/contracts/memdev/v1/intent.schema.json#/$defs/Declaration', {
        id: `python:${source.source.sha256}:${node.startIndex}:${declarations.length}`, scope,
        origin: { kind: 'annotation', adapter: pythonAdapterIdentity, location: location(node) }, intent }));
    } catch (error) { diagnostic(node, 'UNRESOLVED_ANNOTATION', error instanceof Error ? error.message : 'Unsupported annotation'); }
  }
  try {
    signal?.throwIfAborted();
    if (parsed.state === 'parse_error') {
      diagnostic(session.root, 'SOURCE_PARSE_ERROR', 'Current Python source contains syntax errors; annotation scopes and declarations are unavailable.');
      return { source: source.source, extraction: { state: 'parse_error', adapter: pythonAdapterIdentity }, scopes: [], declarations: [], diagnostics };
    }
    const functions = inventoryPythonScopes(session), scopes: SourceScope[] = [];
    for (const fn of functions) {
      scopes.push(fn.scope, ...fn.parameters.map(p => p.scope));
      for (const decorator of fn.decorators) {
        const call = children(decorator)[0]!;
        const name = fn.resolve(call.type === 'call' ? call.childForFieldName('function')! : call);
        if (name.name === 'workload' && call.type === 'call') declaration(decorator, fn.scope, () => workloadIntent(call));
        else if (name.candidate) diagnostic(decorator, 'UNRESOLVED_ANNOTATION', 'Workload annotation name or call is unsupported, shadowed or unresolved.');
      }
      for (const parameter of fn.parameters) {
        const type = parameter.node.childForFieldName('type'); if (!type) continue;
        const parts = annotatedParts(type);
        if (!parts) {
          if (unwrapType(type).type === 'string' && fn.quotedArchitecture(type.text)) diagnostic(type, 'UNRESOLVED_ANNOTATION', 'Quoted architecture annotations are not evaluated.');
          continue;
        }
        const name = fn.resolve(parts.name);
        if (name.name !== 'Annotated') {
          if (name.candidate) diagnostic(type, 'UNRESOLVED_ANNOTATION', 'Annotated name is shadowed or unresolved.');
          continue;
        }
        for (const metadata of parts.metadata) {
          const call = unwrapType(metadata);
          const name = fn.resolve(call.type === 'call' ? call.childForFieldName('function')! : call);
          if (name.name === 'PreferMemory' && call.type === 'call') declaration(call, parameter.scope, () => memoryIntent(call));
          else if (name.candidate) diagnostic(call, 'UNRESOLVED_ANNOTATION', 'Memory annotation is shadowed, unsupported or unresolved.');
        }
      }
    }
    signal?.throwIfAborted();
    return { source: source.source, extraction: { state: 'supported', adapter: pythonAdapterIdentity }, scopes, declarations, diagnostics };
  } finally { session.dispose(); }
}
