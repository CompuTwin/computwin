import { children } from "./syntax.js";
import type { Node } from "@vscode/tree-sitter-wasm";
import { validateContract, type MemdevCommonIntentInput } from "@memdev/contracts";
import { literalString } from "./workload.js";
export function unwrapType(node: Node): Node {
  while (node.type === 'type' && children(node).length === 1) node = children(node)[0]!;
  return node;
}
export function annotatedParts(node: Node): { name: Node; metadata: Node[] } | undefined {
  node = unwrapType(node);
  if (node.type === 'generic_type') {
    const parameters = children(node).find(child => child.type === 'type_parameter');
    if (parameters) return { name: children(node)[0]!, metadata: children(parameters).slice(1).map(unwrapType) };
  }
  if (node.type === 'subscript') return { name: node.childForFieldName('value')!, metadata: children(node).slice(2).map(unwrapType) };
  return undefined;
}
export function memoryIntent(call: Node): MemdevCommonIntentInput {
  const args = children(call.childForFieldName('arguments')!).filter(node => node.type !== 'comment');
  if (args.length !== 1) throw new Error('PreferMemory requires exactly one literal role');
  let value = args[0]!;
  if (value.type === 'keyword_argument') {
    if (value.childForFieldName('name')!.text !== 'role') throw new Error('Unknown PreferMemory keyword');
    value = value.childForFieldName('value')!;
  }
  return validateContract('https://computwin.invalid/contracts/memdev/v1/common.schema.json#/$defs/IntentInput', { memory_role: literalString(value) });
}
