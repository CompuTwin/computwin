export type * from "./generated.js";
export type { SchemaTypes } from "./schema_registry.generated.js";
export { ContractError } from "./errors.js";
export { contractBundleIdentities } from "./schema_registry.generated.js";
export { parseJson, encodeJson, type ParsedJson, type JsonLimits } from "./json.js";
export { machineEntityKey, machinePageItemKey, compareMachinePageKeys, type MachinePageItems, type MachinePageKind, type MachinePageKey } from "./page_order.js";
export { unsupportedFormat } from "./format_id.js";
export {
  VALIDATION_REPORT_WIRE_SCHEMA, U64_MAX, ValidationReportWireError, decodeU64, encodeU64,
  decodeValidationReport, encodeValidationReport, checkValidationReport, evidenceBinding, validationReportFields,
  authorityPolicies, evidenceLevels, policyAccepts,
  type ValidationReport, type ValidationReportSummary, type FindingCategory, type FindingGroup,
  type FindingGroupEvidence, type ValidationSeverity, type ValidationReportErrorCode,
  type AuthorityPolicy, type EvidenceLevel, type ValidationAuthority, type WarningDenial, type DeniedWarning,
} from "./validation_report.js";
import { ContractError } from "./errors.js";
import { encodeJson, parseJson, type JsonLimits } from "./json.js";
import { validateSchema } from "./schema_validator.js";
import { machineSemantics } from "./machine_semantics.js";
import { applicationSemantics } from "./application_semantics.js";
import { observationSemantics } from "./observation_semantics.js";
import { observationToolSemantics } from "./observation_tool_semantics.js";
import type { SchemaTypes } from "./schema_registry.generated.js";
import type { RecordValue, ResourcePolicy, SemanticContext } from "./semantic_helpers.js";
export type { ResourcePolicy } from "./semantic_helpers.js";

export type SchemaReference = keyof SchemaTypes;
export interface ValidationContext extends JsonLimits {
  request?: unknown;
  limits?: unknown;
  /**
   * Trusted runtime resource policy, as in the Rust decoder (default "enforced").
   * Under "report_only" the advertised page ceiling is advisory.
   */
  resourcePolicy?: ResourcePolicy;
  /** Full prior C layout envelope; only valid when checking a C field-byte envelope. */
  observationLayout?: unknown;
}
/** Development query contract version of every machine-tool payload. */
export const developmentContractVersion = 1 as const;
/** Logical base URI of the development machine-tool schemas. */
export const developmentContractBase = "https://computwin.invalid/contracts/development/v1/" as const;
const machineBase = developmentContractBase;
const applicationBase = "https://computwin.invalid/contracts/memdev/v1/";
const observationBase = "https://computwin.invalid/contracts/memdev/observations/v1/";

/** Decode raw JSON and check syntax, the complete schema, and message invariants. */
export function decodeContract<R extends SchemaReference>(reference: R, json: string, context: ValidationContext = {}): SchemaTypes[R] {
  const observationTool = reference.startsWith(observationBase + "get-observations.");
  const ceiling = reference.startsWith(observationBase + "get-observations.request.") ? 16384 : 1048576;
  const parsed = parseJson(json, observationTool ? { ...context, maxBytes: Math.min(context.maxBytes ?? ceiling, ceiling) } : context);
  validateSchema(reference, parsed);
  if (observationTool) {
    if (context.observationLayout !== undefined) throw new ContractError("context", ["Observation pages carry their own complete layout"]);
    const completeResponse = ["get-observations.response.schema.json", "get-observations.response.schema.json#/$defs/Success", "get-observations.response.schema.json#/$defs/Error"]
      .some(name => reference === observationBase + name);
    if (context.limits !== undefined && !completeResponse && reference !== observationBase + "get-observations.request.schema.json") {
      throw new ContractError("context", ["Limit context requires a complete observation request or response"]);
    }
    const known: SemanticContext = {};
    try {
      if (context.limits !== undefined) known.limits = decodeContract((observationBase + "get-observations.response.schema.json#/$defs/Limits") as SchemaReference, encodeJson(context.limits)) as RecordValue;
      if (context.request !== undefined) {
        if (!completeResponse) throw new ContractError("context", ["Request context requires a complete observation response"]);
        known.request = decodeContract((observationBase + "get-observations.request.schema.json") as SchemaReference, encodeJson(context.request)) as RecordValue;
      }
    } catch (error) {
      if (error instanceof ContractError) throw new ContractError("context", error.issues);
      throw error;
    }
    const issues = observationToolSemantics(parsed.value as RecordValue, reference.slice(observationBase.length), known, new TextEncoder().encode(json).length);
    if (issues.length) throw new ContractError("semantic", issues.slice(0, 16));
    return parsed.value as SchemaTypes[R];
  }
  if (reference.startsWith(observationBase)) {
    if (context.request !== undefined || context.limits !== undefined) throw new ContractError("context", ["Machine/application request and limit context does not apply to observations"]);
    let layout: RecordValue | undefined;
    if (context.observationLayout !== undefined) {
      if (reference !== observationBase + "envelope.schema.json" || (parsed.value as RecordValue).payload.kind !== "c_field_bytes") throw new ContractError("context", ["Layout context requires a complete C field-byte envelope"]);
      try {
        layout = decodeContract((observationBase + "envelope.schema.json") as SchemaReference, encodeJson(context.observationLayout)) as RecordValue;
        if (layout.payload.kind !== "c_layout") throw new ContractError("context", ["Observation layout context is not a C layout envelope"]);
      } catch (error) {
        if (error instanceof ContractError) throw new ContractError("context", error.issues);
        throw error;
      }
    }
    const issues = observationSemantics(parsed.value as RecordValue, reference.slice(observationBase.length), layout);
    if (issues.length) throw new ContractError("semantic", issues.slice(0, 16));
    return parsed.value as SchemaTypes[R];
  }
  if (context.observationLayout !== undefined) throw new ContractError("context", ["Observation layout context requires an observation schema"]);
  const application = reference.startsWith(applicationBase);
  const base = application ? applicationBase : machineBase;
  const semantics = application ? applicationSemantics : machineSemantics;
  const known: SemanticContext = {};
  try {
    if (context.resourcePolicy !== undefined) {
      if (context.resourcePolicy !== "enforced" && context.resourcePolicy !== "report_only") throw new ContractError("context", ["Unknown resource policy"]);
      known.resourcePolicy = context.resourcePolicy;
    }
    if (context.limits !== undefined) {
      known.limits = decodeContract((base + "common.schema.json#/$defs/Limits") as SchemaReference, encodeJson(context.limits)) as RecordValue;
    }
    if (context.request !== undefined) {
      const requestRef = reference.replace(".response.schema.json", ".request.schema.json").split("#")[0]!;
      if (requestRef === reference || !requestRef.endsWith(".request.schema.json")) throw new ContractError("context", ["Request context requires a response schema"]);
      known.request = decodeContract(requestRef as SchemaReference, encodeJson(context.request), known) as RecordValue;
    }
  } catch (error) {
    if (error instanceof ContractError) throw new ContractError("context", error.issues);
    throw error;
  }
  const issues = semantics(parsed.value as RecordValue, reference.slice(base.length), known);
  if (issues.length) throw new ContractError("semantic", issues.slice(0, 16));
  return parsed.value as SchemaTypes[R];
}

/** Validate an SDK's already-parsed value. Raw-token information is unavailable. */
export function validateContract<R extends SchemaReference>(reference: R, value: unknown, context: ValidationContext = {}): SchemaTypes[R] {
  return decodeContract(reference, encodeJson(value), context);
}
