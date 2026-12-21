import type { RtConnectionsResponse, RtInspectResponse, RtResolveResponse } from "@memdev/contracts";

type Metadata = Extract<RtConnectionsResponse | RtInspectResponse | RtResolveResponse, { status: "ok" }>;
export class NativeMachineQueryError extends Error {
  constructor(readonly code: string, message: string) { super(`${code}: ${message}`); }
}
export const machineMetadata = (value: Pick<Metadata, "snapshot" | "source" | "authority" | "coverage">): string => JSON.stringify([
  value.snapshot.session_id, value.snapshot.snapshot_id, value.snapshot.fingerprint,
  value.source.uri, value.source.sha256, value.source.kind, value.source.version,
  value.authority.policy, value.authority.evidence_level, value.authority.policy_satisfied ?? true,
  value.coverage.internal_topology, value.coverage.runtime,
]);
