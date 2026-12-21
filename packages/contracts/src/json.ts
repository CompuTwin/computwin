import { createScanner, parseTree, SyntaxKind, type Node, type ParseError } from "jsonc-parser";
import { ContractError } from "./errors.js";

export interface JsonLimits { maxBytes?: number; maxDepth?: number }
export interface ParsedJson {
  value: unknown;
  numbers: ReadonlyMap<string, string>;
  /** Original JSON for a JSON Pointer, before any numeric rounding. */
  rawAt(pointer: string): string | undefined;
}
const pointer = (key: string): string => key.replaceAll("~", "~0").replaceAll("/", "~1");

/** Strict JSON, with number lexemes retained before JavaScript rounding. */
export function parseJson(raw: string, limits: JsonLimits = {}): ParsedJson {
  const maxBytes = limits.maxBytes ?? 262_144;
  const maxDepth = limits.maxDepth ?? 128;
  if (!Number.isSafeInteger(maxBytes) || maxBytes < 1 || !Number.isSafeInteger(maxDepth) || maxDepth < 1) {
    throw new ContractError("context", ["JSON limits must be positive safe integers"]);
  }
  if (raw.length > maxBytes || new TextEncoder().encode(raw).length > maxBytes) {
    throw new ContractError("decode", ["JSON payload exceeds the configured byte limit"]);
  }
  // Bound depth before the recursive DOM parser sees the input.
  const scanner = createScanner(raw);
  const nesting: SyntaxKind[] = [];
  for (let token = scanner.scan(); token !== SyntaxKind.EOF; token = scanner.scan()) {
    if (token === SyntaxKind.OpenBraceToken || token === SyntaxKind.OpenBracketToken) nesting.push(token);
    if (token === SyntaxKind.CloseBraceToken || token === SyntaxKind.CloseBracketToken) {
      const expected = token === SyntaxKind.CloseBraceToken ? SyntaxKind.OpenBraceToken : SyntaxKind.OpenBracketToken;
      if (nesting.pop() !== expected) throw new ContractError("decode", ["Mismatched JSON delimiters"]);
    }
    if (nesting.length > maxDepth) throw new ContractError("decode", ["JSON nesting exceeds the configured depth limit"]);
  }
  const errors: ParseError[] = [];
  const root = parseTree(raw, errors, { disallowComments: true, allowTrailingComma: false, allowEmptyContent: false });
  if (!root || errors.length) throw new ContractError("decode", ["Malformed JSON"]);
  const numbers = new Map<string, string>();
  function visit(node: Node, path: string): unknown {
    if (node.type === "object") {
      const value: Record<string, unknown> = Object.create(null);
      for (const property of node.children ?? []) {
        const [keyNode, child] = property.children ?? [];
        const key: string = keyNode?.value;
        if (!child || typeof key !== "string") throw new ContractError("decode", ["Malformed JSON property"]);
        if (Object.hasOwn(value, key)) throw new ContractError("decode", [`Duplicate JSON key at ${path}/${pointer(key)}`]);
        value[key] = visit(child, `${path}/${pointer(key)}`);
      }
      return value;
    }
    if (node.type === "array") return (node.children ?? []).map((child, i) => visit(child, `${path}/${i}`));
    if (node.type === "number") {
      const token = raw.slice(node.offset, node.offset + node.length);
      const value = Number(token);
      if (!Number.isFinite(value)) throw new ContractError("decode", [`Non-finite JSON number at ${path}`]);
      numbers.set(path, token);
      return value;
    }
    return node.value as unknown;
  }
  const value = visit(root, "");
  return {
    value, numbers,
    rawAt(path) {
      if (path === "") return raw.slice(root.offset, root.offset + root.length);
      if (!path.startsWith("/") || /~(?![01])/.test(path)) {
        throw new ContractError("context", ["Invalid JSON Pointer"]);
      }
      let node: Node | undefined = root;
      for (const segment of path.slice(1).split("/")) {
        const key = segment.replaceAll("~1", "/").replaceAll("~0", "~");
        if (node?.type === "object") {
          node = node.children?.find(property => property.children?.[0]?.value === key)?.children?.[1];
        } else if (node?.type === "array" && /^(0|[1-9][0-9]*)$/.test(key)) {
          node = node.children?.[Number(key)];
        } else return undefined;
        if (!node) return undefined;
      }
      return node ? raw.slice(node.offset, node.offset + node.length) : undefined;
    },
  };
}

/** Clone already-parsed JSON without coercing dates, getters, NaN or undefined. */
export function encodeJson(value: unknown, depth = 0): string {
  if (depth > 128) throw new ContractError("decode", ["JSON nesting exceeds the supported depth"]);
  if (value === null || typeof value === "string" || typeof value === "boolean") return JSON.stringify(value);
  if (typeof value === "number" && Number.isFinite(value)) return JSON.stringify(value);
  if (Array.isArray(value)) {
    const children: string[] = [];
    for (let i = 0; i < value.length; i += 1) {
      const descriptor = Object.getOwnPropertyDescriptor(value, String(i));
      if (!descriptor || !("value" in descriptor)) throw new ContractError("decode", ["Sparse arrays and getters are not JSON"]);
      children.push(encodeJson(descriptor.value, depth + 1));
    }
    if (Reflect.ownKeys(value).length !== value.length + 1) throw new ContractError("decode", ["Array properties are not JSON"]);
    return `[${children.join(",")}]`;
  }
  if (typeof value === "object" && value !== null && [null, Object.prototype].includes(Object.getPrototypeOf(value))) {
    const fields: string[] = [];
    for (const key of Reflect.ownKeys(value)) {
      const descriptor = Object.getOwnPropertyDescriptor(value, key)!;
      if (typeof key !== "string" || !descriptor.enumerable || !("value" in descriptor)) throw new ContractError("decode", ["Non-data object members are not JSON"]);
      fields.push(`${JSON.stringify(key)}:${encodeJson(descriptor.value, depth + 1)}`);
    }
    return `{${fields.join(",")}}`;
  }
  throw new ContractError("decode", ["Value is not finite plain JSON"]);
}
