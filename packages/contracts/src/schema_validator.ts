import { Ajv2020, type AnySchemaObject, type ValidateFunction } from "ajv/dist/2020.js";
import { schemaDocuments, schemaReferences } from "./schema_registry.generated.js";
import { matchesNumber, numberKey, type NumericRules } from "./numbers.js";
import { ContractError } from "./errors.js";
import type { ParsedJson } from "./json.js";

type Schema = Record<string, any>;
const maps = new Set(["$defs", "definitions", "properties", "patternProperties", "dependentSchemas"]);
const schemas = new Set(["allOf", "anyOf", "oneOf", "prefixItems", "additionalProperties", "unevaluatedProperties", "items", "contains", "propertyNames", "not", "if", "then", "else", "unevaluatedItems"]);
type ValidatorContext = { numbers: ReadonlyMap<string, string> };

// Ajv's default object equality assumes inherited valueOf/constructor methods.
// JSON keys are data, including those names; compare without invoking them and
// retain exact decimal equality when unique arrays contain numeric extensions.
function jsonKey(value: unknown, path: string, numbers: ReadonlyMap<string, string>): string {
  if (typeof value === "number") return `n${numberKey(numbers.get(path) ?? String(value))}`;
  if (Array.isArray(value)) return `[${value.map((item, i) => jsonKey(item, `${path}/${i}`, numbers)).join(",")}]`;
  if (value !== null && typeof value === "object") {
    const item = value as Record<string, unknown>;
    return `{${Object.keys(item).sort().map(key => `${JSON.stringify(key)}:${jsonKey(item[key], `${path}/${key.replaceAll("~", "~0").replaceAll("/", "~1")}`, numbers)}`).join(",")}}`;
  }
  return JSON.stringify(value)!;
}

/** Augment numeric validation with exact lexemes. All other rules stay intact. */
function prepare(value: any): any {
  if (Array.isArray(value)) return value.map(prepare);
  if (value === null || typeof value !== "object") return value;
  const result: Schema = {}, numeric: NumericRules = {};
  for (const [key, child] of Object.entries(value)) {
    if (["minimum", "maximum", "exclusiveMinimum", "exclusiveMaximum"].includes(key)) {
      (numeric as Schema)[key] = child;
    } else if (key === "uniqueItems") result.xUniqueJsonItems = child;
    else if (maps.has(key)) {
      result[key] = Object.fromEntries(Object.entries(child as Schema).map(([name, schema]) => [name, prepare(schema)]));
    } else if (schemas.has(key)) result[key] = prepare(child);
    else result[key] = child;
  }
  if (value.multipleOf !== undefined) throw new Error("Pinned v1 schemas do not support precise multipleOf; extend its validator before adding this keyword");
  if (value.type === "integer") numeric.integer = true;
  if (typeof value.const === "number") numeric.constant = value.const;
  if (Array.isArray(value.enum) && value.enum.some((item: unknown) => typeof item === "number")) numeric.enumeration = value.enum;
  if (Object.keys(numeric).length) result.xExactNumber = numeric;
  return result;
}

const allowed = new Set(schemaReferences);
let ajv: Ajv2020 | undefined;
const validators = new Map<string, ValidateFunction>();
function engine(): Ajv2020 {
  if (ajv) return ajv;
  const instance = new Ajv2020({
    strictSchema: true, strictTypes: false, strictTuples: false, strictRequired: false,
    allowUnionTypes: true, allErrors: false, ownProperties: true, passContext: true,
    validateFormats: false, coerceTypes: false, removeAdditional: false, useDefaults: false,
  });
  instance.addKeyword({
    keyword: "xExactNumber", schemaType: "object", errors: false,
    validate(this: ValidatorContext, rules: NumericRules, data: unknown, _parent: unknown, ctx?: { instancePath: string }): boolean {
      return typeof data !== "number" || matchesNumber(this.numbers.get(ctx?.instancePath ?? "") ?? String(data), rules);
    },
  });
  instance.addKeyword({
    keyword: "xUniqueJsonItems", schemaType: "boolean", errors: false,
    validate(this: ValidatorContext, enabled: boolean, data: unknown, _parent: unknown, ctx?: { instancePath: string }): boolean {
      if (!enabled || !Array.isArray(data)) return true;
      const keys = data.map((item, i) => jsonKey(item, `${ctx?.instancePath ?? ""}/${i}`, this.numbers));
      return new Set(keys).size === keys.length;
    },
  });
  // No asynchronous loading or retrieval callback: all refs must be local.
  for (const document of schemaDocuments) instance.addSchema(prepare(document) as AnySchemaObject);
  ajv = instance;
  return instance;
}

export function validateSchema(reference: string, parsed: ParsedJson): void {
  if (!allowed.has(reference)) throw new ContractError("schema", ["Unsupported contract schema reference"]);
  let validator = validators.get(reference);
  if (!validator) {
    validator = engine().getSchema(reference);
    if (!validator) throw new Error(`Missing embedded schema: ${reference}`);
    validators.set(reference, validator);
  }
  if (!validator.call({ numbers: parsed.numbers }, parsed.value)) {
    throw new ContractError("schema", (validator.errors ?? []).slice(0, 8).map(error => `${error.instancePath || "/"}: ${error.message}`));
  }
}
