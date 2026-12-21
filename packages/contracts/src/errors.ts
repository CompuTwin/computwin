/** A failed external-data boundary; no partially trusted value is returned. */
export class ContractError extends Error {
  constructor(
    public readonly stage: "decode" | "schema" | "semantic" | "context",
    public readonly issues: readonly string[],
  ) {
    super(`${stage}: ${issues.join("; ")}`);
    this.name = "ContractError";
  }
}
