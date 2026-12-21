export {
  mergeIntent, IntentInputError,
  type IntentInputErrorCode, type MergeIntentInput, type MergedIntent, type DeepReadonly,
} from "./bindings/merge.js";
export {
  parseManifest, loadManifest, selectProfile, resolveProfileMachine, resolveBindingSource, matchSourceBindings,
  verifyManifest, ConfigurationError,
  type ConfigurationErrorCode, type ManifestPathBase, type CapturedManifest, type WorkspaceManifest,
  type ProfileSelection, type ResolvedBindingSource, type MatchedSourceBindings, type LoadManifestOptions,
} from "./config/manifest.js";
export {
  normalizeBindings, BindingNormalizationError,
  type SourceExtraction, type SourceScope, type NormalizeBindingsInput,
  type NormalizedBindings, type BindingNormalizationErrorCode,
} from "./bindings/normalize.js";
export {
  resolveScopeRoles, RoleResolutionError,
  type ResolvedMachine, type NativeRoleQueries, type ResolveScopeRolesInput,
  type ResolvedScopeRoles, type RoleResolutionErrorCode,
} from "./bindings/roles.js";
export { ObservationError, type ObservationErrorCode } from "./observations/common.js";
export {
  collectMachineDependencies, recheckMachineDependencies, DependencyError,
  type NativeDependencyQueries, type CollectDependenciesInput, type DependencyWalkLimits, type MachineDependencies,
} from "./config/dependencies.js";
export {
  ObservationStore, type ObservationStoreLimits, type StoredObservation, type ObservationRun,
  type ObservationBinding, type ObservationStaleReason, type ObservationView,
  type SelectObservationsInput, type ObservationSelection,
} from "./observations/store.js";
export { ObservationJsonlReader, type ObservationReaderLimits, type ObservationReaderStatus } from "./observations/jsonl.js";
export {
  ObservationFile, importObservationFile,
  type OpenObservationFileOptions, type ObservationFileStatus, type ObservationFilePoll,
} from "./observations/file.js";
