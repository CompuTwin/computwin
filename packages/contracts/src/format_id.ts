/**
 * The one message every reader gives for a format or version it does not accept
 * (RT-ARCH-810). It matches `fabric_model::format_id::unsupported_format` in the Rust crates.
 *
 * Every format identifier is `v1` with exactly one accepted version; nothing here, or anywhere,
 * selects between versions or reads an older one.
 *
 * `what` names the kind of thing read (`validation report`, `observation`, ...); `found` and
 * `accepted` are the identifiers or version numbers as written.
 */
export function unsupportedFormat(what: string, found: unknown, accepted: unknown): string {
  return `unsupported ${what} format: found ${String(found)}, accepted ${String(accepted)}`;
}
