import { readMachine } from "../requests/nativeRead.js";
import { developmentContractBase, developmentContractVersion, encodeJson, parseJson, validateContract, type RtCommonErrorResult, type RtValidateResponse } from "@memdev/contracts";
import type { DeepReadonly } from "@memdev/core";
import type { ResolvedMachineLease } from "../machines.js";
import { machineMetadata } from "../machineDetails/identity.js";
import { validationDiagnosticFindings, type DiagnosticFinding } from "./projection.js";

export interface ValidationWalkLimits { maxPages: number; maxRows: number; maxBytes: number; pageSize: number }
export class ValidationWalkError extends Error {
  constructor(readonly code: "UNAVAILABLE" | "LIMIT" | "IDENTITY" | "INCOMPLETE" | "ORDER" | "CURSOR",
    message: string, readonly native?: DeepReadonly<RtCommonErrorResult>) { super(message); this.name = "ValidationWalkError"; }
}
type Page = Extract<RtValidateResponse, { status: "ok" }>;
const base = developmentContractBase;
const bucketNames = ["passed", "failed_errors", "failed_warnings", "failed_informational"] as const;
const totalsKey = (page: Page): string => JSON.stringify([page.totals.total, ...bucketNames.map(name => page.totals[name])]);

/** Complete traversal only. The caller still owns final filesystem/editor freshness. */
export async function collectValidation(lease: ResolvedMachineLease, signal: AbortSignal,
  requested: Partial<ValidationWalkLimits> = {}): Promise<{ caption: string; findings: readonly DeepReadonly<DiagnosticFinding>[] }> {
  const nativeLimits = lease.client.capabilities.limits;
  const ceilings: ValidationWalkLimits = { maxPages: 64, maxRows: 8192, maxBytes: 8 * 1024 * 1024, pageSize: nativeLimits.default_page_size };
  const supplied = parseJson(encodeJson(requested)).value as Partial<ValidationWalkLimits>;
  if (!supplied || typeof supplied !== "object" || Array.isArray(supplied)) throw new TypeError("Validation limits must be an object.");
  for (const [key, value] of Object.entries(supplied)) if (!Object.hasOwn(ceilings, key) || !Number.isSafeInteger(value)
    || value < 1) throw new TypeError("Invalid validation traversal limit.");
  const limits = { ...ceilings, pageSize: ceilings.pageSize, ...supplied };
  const expected = machineMetadata(lease.machine), findings: DeepReadonly<DiagnosticFinding>[] = [], cursors = new Set<string>();
  const totals = { passed: 0n, failed_errors: 0n, failed_warnings: 0n, failed_informational: 0n };
  let cursor: string | undefined, rows = 0, bytes = 0, first: string | undefined;
  while (true) {
    signal.throwIfAborted();
    const request = validateContract(`${base}validate.request.schema.json`, { contract_version: developmentContractVersion, snapshot: lease.machine.snapshot,
      policy: lease.machine.authority.policy, page_size: limits.pageSize, ...(cursor === undefined ? {} : { cursor }) }, { limits: nativeLimits });
    const raw = await readMachine(lease.client, "computwin_validate_machine", { ...request, snapshot: lease.machine.snapshot }, { signal });
    signal.throwIfAborted();
    bytes += Buffer.byteLength(encodeJson(raw));
    const page = validateContract(`${base}validate.response.schema.json`, raw, { request, limits: nativeLimits, maxBytes: Buffer.byteLength(encodeJson(raw)) });
    if (page.status === "error") throw new ValidationWalkError("UNAVAILABLE", `Native validation failed: ${page.error.code}.`, page);
    if (page.authority.policy !== lease.machine.authority.policy) throw new ValidationWalkError("IDENTITY", "Validation used a different policy.");
    const resolvedAuthority = lease.machine.authority;
    const evidence = resolvedAuthority.evidence_level === "diagnostic_only" && page.authority.evidence_level === "checked"
      ? resolvedAuthority.evidence_level : page.authority.evidence_level;
    // Resolve identifies the snapshot. Validation decides whether its report
    // satisfies policy and can establish checked evidence for that snapshot.
    if (machineMetadata({ ...page, authority: { ...page.authority, evidence_level: evidence,
      policy_satisfied: resolvedAuthority.policy_satisfied ?? true } }) !== expected) {
      throw new ValidationWalkError("IDENTITY", "Validation identifies a different snapshot, source, policy or coverage.");
    }
    const metadata = JSON.stringify([machineMetadata(page), totalsKey(page), page.verdict, page.total_count ?? null,
      page.report_sha256 ?? null, page.source_reference_scope ?? null]);
    if (first !== undefined && first !== metadata) throw new ValidationWalkError("IDENTITY", "Validation metadata or totals changed between pages.");
    first = metadata;
    if (page.verdict === "unsupported") throw new ValidationWalkError("UNAVAILABLE", "Native validation is unsupported for this input and policy.");
    for (const item of page.items) {
      if (item.sequence !== rows) throw new ValidationWalkError("ORDER", "Validation sequences repeat, skip or move backwards.");
      rows++;
      const bucket = item.passed ? "passed" : item.severity === "error" ? "failed_errors" : item.severity === "warning" ? "failed_warnings" : "failed_informational";
      totals[bucket] += BigInt(item.occurrences);
    }
    findings.push(...validationDiagnosticFindings(page));
    if (page.next_cursor === null) {
      if ((page.total_count !== undefined && rows !== page.total_count)
        || bucketNames.some(name => totals[name] !== BigInt(page.totals[name]))) throw new ValidationWalkError("INCOMPLETE", "Terminal validation page omits findings or occurrences.");
      if (page.verdict === "invalid" && !findings.some(item => item.severity === "error")) findings.push({
        id: "native-policy-unsatisfied", code: "VALIDATION_POLICY_UNSATISFIED", severity: "error",
        message: "The native validation policy is not satisfied.", locations: [],
      });
      return { caption: `Native validation: ${page.verdict}; policy ${page.authority.policy}; evidence ${page.authority.evidence_level}; runtime ${page.coverage.runtime}; ${rows} rows, ${page.totals.total} occurrences.`, findings };
    }
    if (!page.items.length || (page.total_count !== undefined && rows >= page.total_count)) throw new ValidationWalkError("INCOMPLETE", "Validation continuation is inconsistent with its complete row count.");
    if (cursors.has(page.next_cursor)) throw new ValidationWalkError("CURSOR", "Validation repeated a continuation cursor.");
    cursors.add(page.next_cursor); cursor = page.next_cursor;
  }
}
