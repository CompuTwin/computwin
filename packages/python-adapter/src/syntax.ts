import type { Node } from '@vscode/tree-sitter-wasm';
/** The binding types permit null child entries; never expose those as syntax nodes. */
export const children = (node: Node): Node[] => node.namedChildren.filter((child): child is Node => child !== null);
