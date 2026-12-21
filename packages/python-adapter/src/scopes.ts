import { children } from "./syntax.js";
import type { Node } from "@vscode/tree-sitter-wasm";
import type { SourceScope } from "@memdev/core";
import type { PythonSyntaxSession } from "./parser.js";

export type HintName = "workload" | "PreferMemory" | "Annotated";
interface Binding { name: string | null; candidate: boolean }
type Environment = Map<string, Binding>;
export interface PythonFunction {
  node: Node; decorators: Node[]; scope: Extract<SourceScope, { kind: "symbol" }>;
  parameters: { node: Node; scope: Extract<SourceScope, { kind: "parameter" }> }[];
  resolve(node: Node): { name: HintName | undefined; candidate: boolean };
  quotedArchitecture(text: string): boolean;
}
const modules = new Set(["memdev_hints", "typing", "typing_extensions"]);
const symbols = new Map<string, HintName>([["memdev_hints.workload", "workload"], ["memdev_hints.PreferMemory", "PreferMemory"], ["typing.Annotated", "Annotated"], ["typing_extensions.Annotated", "Annotated"]]);
const field = (node: Node, name: string): Node | null => node.childForFieldName(name);
function names(node: Node): string[] {
  if (node.type === "identifier") return [node.text];
  if (node.type === "attribute") return field(node, "object")?.type === "identifier" ? [field(node, "object")!.text] : [];
  return children(node).flatMap(names);
}
function mutatedObjects(node: Node): string[] {
  if (node.type === "attribute" || node.type === "subscript") {
    const object = field(node, node.type === "attribute" ? "object" : "value");
    return object?.type === "identifier" ? [object.text] : object ? mutatedObjects(object) : [];
  }
  return children(node).flatMap(mutatedObjects);
}
function parameterName(node: Node): Node | undefined {
  if (node.type === "identifier") return node;
  return field(node, "name") ?? children(node).find(child => child.type === "identifier")
    ?? children(node).filter(child => child.type.endsWith("splat_pattern")).flatMap(child => children(child)).find(child => child.type === "identifier");
}
function firstIdentifier(node: Node): Node | undefined {
  if (node.type === "identifier") return node;
  for (const child of children(node)) { const name = firstIdentifier(child); if (name) return name; }
  return undefined;
}
function typeEnvironment(node: Node, parent: Environment): Environment {
  const parameters = field(node, "type_parameters");
  if (!parameters) return parent;
  const result = new Map(parent);
  for (const parameter of children(parameters)) {
    // Only the declared name binds here; names in bounds/defaults do not.
    const name = firstIdentifier(parameter)?.text;
    if (name) result.set(name, { name: null, candidate: parent.get(name)?.candidate ?? false });
  }
  return result;
}
function statementBlocks(node: Node): Node[] {
  // else/elif/except/finally wrap their suite in a clause node. Stop at each
  // suite so its own visit controls lexical scope and conditional imports.
  return children(node).flatMap(child => child.type === "block" ? [child] : statementBlocks(child));
}

/** Resolve the documented static subset; conditional imports and rebinding remain unknown. */
function environment(block: Node, parent: Environment, parameters: Node[] = [], unconditionalImports = true): Environment {
  const result = new Map(parent), imports = new Map<string, Binding>(), blocked = new Set<string>();
  let wildcard = false;
  const stack = children(block).map(node => ({ node, unconditional: unconditionalImports }));
  for (const p of parameters) { const name = parameterName(p); if (name) blocked.add(name.text); }
  while (stack.length) {
    const { node, unconditional } = stack.pop()!;
    if (node.type === "lambda") {
      // The body has its own local bindings. Defaults are evaluated in the
      // enclosing scope and can still contain a rebinding assignment expression.
      const parameters = field(node, "parameters");
      if (parameters) for (const parameter of children(parameters)) {
        const value = field(parameter, "value");
        if (value) stack.push({ node: value, unconditional: false });
      }
      continue;
    }
    const definition = node.type === "decorated_definition" ? field(node, "definition")! : node;
    if (["function_definition", "class_definition"].includes(definition.type)) {
      blocked.add(field(definition, "name")!.text); continue;
    }
    if (node.type === "import_statement" || node.type === "import_from_statement") {
      const module = field(node, "module_name")?.text;
      for (const item of children(node)) {
        if (item.id === field(node, "module_name")?.id || !["dotted_name", "aliased_import"].includes(item.type)) continue;
        const original = (field(item, "name") ?? item).text;
        const local = field(item, "alias")?.text ?? original.split('.')[0]!;
        const qualified = module ? `${module}.${original}` : original;
        const candidate = symbols.has(qualified) || modules.has(qualified);
        const binding = { name: unconditional && candidate ? qualified : null, candidate };
        const previous = imports.get(local);
        if (previous && previous.name !== binding.name) blocked.add(local);
        imports.set(local, binding);
      }
      if (children(node).some(child => child.type === 'wildcard_import')) wildcard = true;
      continue;
    }
    if (["assignment", "augmented_assignment", "named_expression"].includes(node.type)) {
      const target = field(node, "left") ?? field(node, "name");
      if (target) for (const name of names(target)) blocked.add(name);
    }
    // A comprehension's for_in_clause binds only within its implicit scope.
    // Its named expressions still bind outside and are visited normally below.
    if (node.type === "for_statement") {
      const target = field(node, "left"); if (target) for (const name of names(target)) blocked.add(name);
    }
    if (node.type === "for_in_clause") {
      const target = field(node, "left");
      if (target) for (const name of mutatedObjects(target)) blocked.add(name);
    }
    if (node.type === "match_statement") wildcard = true;
    if (node.type === "call") {
      const callable = field(node, "function")?.text;
      if (["exec", "eval", "globals", "locals"].includes(callable ?? "")) wildcard = true;
      if (["setattr", "delattr"].includes(callable ?? "")) {
        const object = field(node, "arguments")?.namedChildren[0];
        if (object?.type === "identifier") blocked.add(object.text);
      }
    }
    if (["delete_statement", "global_statement", "nonlocal_statement"].includes(node.type)) {
      for (const name of names(node)) blocked.add(name);
    }
    if (node.type === "as_pattern") {
      const target = field(node, "alias"); if (target) for (const name of names(target)) blocked.add(name);
    }
    stack.push(...children(node).map(child => ({ node: child, unconditional: false })));
  }
  for (const [name, binding] of imports) result.set(name, binding);
  if (wildcard) for (const key of result.keys()) blocked.add(key);
  for (const name of blocked) result.set(name, { name: null, candidate: result.get(name)?.candidate ?? false });
  return result;
}
function resolve(node: Node, env: Environment): { name: HintName | undefined; candidate: boolean } {
  while (node.type === "type" && children(node).length === 1) node = children(node)[0]!;
  if (node.type === "identifier") {
    const binding = env.get(node.text);
    return { name: binding?.name ? symbols.get(binding.name) : undefined,
      candidate: binding?.candidate ?? ["workload", "PreferMemory", "Annotated"].includes(node.text) };
  }
  if (node.type === "attribute") {
    const object = field(node, "object"), attribute = field(node, "attribute");
    const binding = object?.type === "identifier" ? env.get(object.text) : undefined;
    return { name: binding?.name && attribute ? symbols.get(`${binding.name}.${attribute.text}`) : undefined,
      candidate: Boolean(binding?.candidate) || Boolean(attribute && ["workload", "PreferMemory", "Annotated"].includes(attribute.text)) };
  }
  return { name: undefined, candidate: false };
}

/** Recognize hint mentions in quoted annotations solely to report unsupported
 * source. This never parses or evaluates the quoted expression as Python. */
function quotedArchitecture(text: string, env: Environment): boolean {
  const identifiers = text.match(/[\p{L}_][\p{L}\p{N}_]*/gu) ?? [];
  return identifiers.some(name => ['Annotated', 'PreferMemory'].includes(name)
    || Boolean(env.get(name)?.candidate));
}

export function inventoryPythonScopes(session: PythonSyntaxSession): PythonFunction[] {
  const functions: PythonFunction[] = [];
  function visit(block: Node, prefix: string, parent: Environment, params: Node[] = [], methodClosure?: Environment, unconditionalImports = true): void {
    const env = environment(block, parent, params, unconditionalImports);
    for (const item of children(block)) {
      const decorated = item.type === "decorated_definition";
      const node = decorated ? field(item, "definition")! : item;
      if (node.type === "class_definition") {
        // A class dictionary is not an enclosing lexical scope, including for a
        // nested class. Its own method annotations still use its local aliases.
        const closure = typeEnvironment(node, methodClosure ?? env);
        visit(field(node, "body")!, prefix + field(node, "name")!.text + '.', closure, [], closure); continue;
      }
      if (node.type === "function_definition") {
        const symbol = prefix + field(node, "name")!.text;
        const scope = { kind: "symbol" as const, symbol, span: session.span(item) };
        const parameterList = field(node, "parameters")!, annotationEnv = typeEnvironment(node, env);
        const parameterNodes = children(parameterList).filter(child => parameterName(child));
        const parameters = parameterNodes.map(p => ({ node: p,
          scope: { kind: "parameter" as const, symbol, parameter: parameterName(p)!.text, span: session.span(p) } }));
        functions.push({ node, decorators: decorated ? children(item).filter(child => child.type === "decorator") : [],
          scope, parameters, resolve: candidate => resolve(candidate,
            candidate.startIndex >= parameterList.startIndex && candidate.endIndex <= parameterList.endIndex ? annotationEnv : env),
          quotedArchitecture: text => quotedArchitecture(text, annotationEnv) });
        visit(field(node, "body")!, symbol + '.', typeEnvironment(node, methodClosure ?? env), parameterNodes);
      } else {
        // Definitions in conditionals are inventoried; their imports stay conservative.
        for (const child of statementBlocks(node)) visit(child, prefix, env, [], methodClosure, false);
      }
    }
  }
  visit(session.root, '', new Map());
  const counts = new Map<string, number>();
  for (const fn of functions) counts.set(fn.scope.symbol, (counts.get(fn.scope.symbol) ?? 0) + 1);
  // Preserve exact distinct source identities when Python redefines one qualified name.
  for (const fn of functions) if (counts.get(fn.scope.symbol)! > 1) {
    const symbol = `${fn.scope.symbol}@${fn.scope.span.start}`;
    fn.scope.symbol = symbol;
    for (const p of fn.parameters) p.scope.symbol = symbol;
  }
  return functions;
}
