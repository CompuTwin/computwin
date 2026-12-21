import { mergeIntent, type MergeIntentInput, type MergedIntent } from "../src/index.js";
import { selectProfile, type CapturedManifest } from "../src/index.js";
import { normalizeBindings, type NormalizeBindingsInput } from "../src/index.js";
import { resolveScopeRoles, type ResolveScopeRolesInput } from "../src/index.js";

// Compiled only. Core requires Node types and generated contracts, never vscode.
function checkedBoundary(input: MergeIntentInput): MergedIntent {
  const merged = mergeIntent(input);
  // @ts-expect-error A consumer cannot overwrite effective intent.
  merged.effective.target_role = "other";
  // @ts-expect-error Native role resolution has not happened at this stage.
  merged.role_bindings;
  // @ts-expect-error Winning declaration provenance is immutable.
  merged.field_sources.target_role?.push("invented");
  // Re-merging a complete one-scope result accepts its readonly declarations.
  mergeIntent(merged);
  return merged;
}
void checkedBoundary;

function checkedProfile(manifest: CapturedManifest): void {
  const profile = selectProfile("file:///workspace", manifest, "local");
  // @ts-expect-error Authored native identities remain immutable.
  profile.roles.worker = { kind: "device", path: "another" };
  // @ts-expect-error Selecting a profile does not resolve a native snapshot.
  profile.snapshot;
}
void checkedProfile;

async function checkedNormalization(input: NormalizeBindingsInput): Promise<void> {
  const normalized = await normalizeBindings(input);
  mergeIntent({ ...normalized, scope: { kind: "file" } });
  // @ts-expect-error A normalized declaration is immutable.
  normalized.declarations[0]!.intent.target_role = "changed";
  // @ts-expect-error Normalization does not resolve a native role binding.
  normalized.role_bindings;
}
void checkedNormalization;

async function checkedRoles(input: ResolveScopeRolesInput): Promise<void> {
  const resolved = await resolveScopeRoles(input);
  // @ts-expect-error Role results cannot be silently rebound to another profile.
  resolved.profile = "other";
  // @ts-expect-error Native provenance is immutable.
  resolved.machine.snapshot.fingerprint = "changed";
}
void checkedRoles;
