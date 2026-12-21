import { children } from "./syntax.js";
import type { Node } from "@vscode/tree-sitter-wasm";
import { validateContract, type MemdevCommonIntentInput } from "@memdev/contracts";

/** Decode supported Python string literals without eval or an interpreter. */
export function literalString(node: Node): string {
  while (node.type === "type" && children(node).length === 1) node = children(node)[0]!;
  if (node.type !== "string") throw new Error("Expected a literal string; computed expressions are unsupported");
  const match = /^([rRuU]*)("""|'''|"|')/.exec(node.text);
  if (!match || !node.text.endsWith(match[2]!)) throw new Error("Unsupported string literal prefix or delimiter");
  let text = node.text.slice(match[0].length, -match[2]!.length);
  if (match[1]!.toLowerCase().includes('r')) return text;
  let result = '';
  const escapes: Record<string, string> = { '\\': '\\', "'": "'", '"': '"', a: '\x07', b: '\b', f: '\f', n: '\n', r: '\r', t: '\t', v: '\v' };
  for (let i = 0; i < text.length; i++) {
    if (text[i] !== '\\') { result += text[i]; continue; }
    const code = text[++i]; if (code === undefined) throw new Error('Incomplete string escape');
    if (code === '\n') continue;
    if (code === '\r' && text[i + 1] === '\n') { i++; continue; }
    if (Object.hasOwn(escapes, code)) { result += escapes[code]; continue; }
    const width = code === 'x' ? 2 : code === 'u' ? 4 : code === 'U' ? 8 : 0;
    if (width) {
      const hex = text.slice(i + 1, i + 1 + width);
      if (hex.length !== width || !/^[0-9a-f]+$/i.test(hex)) throw new Error('Invalid hexadecimal string escape');
      const point = parseInt(hex, 16); if (point > 0x10ffff || (point >= 0xd800 && point <= 0xdfff)) throw new Error('Invalid Unicode string escape');
      result += String.fromCodePoint(point); i += width;
    } else if (/[0-7]/.test(code)) {
      const octal = /^[0-7]{1,3}/.exec(text.slice(i))![0]; result += String.fromCharCode(parseInt(octal, 8)); i += octal.length - 1;
    } else if (code === 'N') throw new Error('Named Unicode escapes are outside the supported literal subset');
    else result += '\\' + code;
  }
  return result;
}
export function workloadIntent(call: Node): MemdevCommonIntentInput {
  const args = call.childForFieldName('arguments')!;
  const output: Record<string, string> = {}, seen = new Set<string>();
  const keys: Record<string, string> = { target: 'target_role', access: 'access', objective: 'objective' };
  for (const argument of children(args).filter(node => node.type !== 'comment')) {
    if (argument.type !== 'keyword_argument') throw new Error('Workload supports literal keyword arguments only');
    const key = argument.childForFieldName('name')!.text;
    if (!Object.hasOwn(keys, key) || seen.has(key)) throw new Error('Unknown or duplicate workload keyword');
    seen.add(key); output[keys[key]!] = literalString(argument.childForFieldName('value')!);
  }
  return validateContract('https://computwin.invalid/contracts/memdev/v1/common.schema.json#/$defs/IntentInput', output);
}
