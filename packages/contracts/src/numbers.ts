/** Decimal comparison without converting a JSON token through binary64. */
interface ExactNumber { sign: number; digits: string; exponent: bigint }

function exact(token: string): ExactNumber {
  const match = /^(-?)(\d+)(?:\.(\d+))?(?:[eE]([+-]?\d+))?$/.exec(token);
  if (!match) throw new Error("invalid numeric token after strict JSON parsing");
  const fraction = match[3] ?? "";
  let digits = (match[2]! + fraction).replace(/^0+/, "");
  if (!digits) return { sign: 0, digits: "0", exponent: 0n };
  let exponent = BigInt(match[4] ?? "0") - BigInt(fraction.length);
  const trailing = /0+$/.exec(digits)?.[0].length ?? 0;
  if (trailing) { digits = digits.slice(0, -trailing); exponent += BigInt(trailing); }
  return { sign: match[1] === "-" ? -1 : 1, digits, exponent };
}

/** Equal decimal values share one key, including alternate exponent spellings. */
export function numberKey(token: string): string {
  const value = exact(token);
  return `${value.sign}:${value.digits}:${value.exponent}`;
}

function compare(a: ExactNumber, b: ExactNumber): number {
  if (a.sign !== b.sign) return Math.sign(a.sign - b.sign);
  if (a.sign === 0) return 0;
  const magnitudeA = BigInt(a.digits.length) + a.exponent;
  const magnitudeB = BigInt(b.digits.length) + b.exponent;
  if (magnitudeA !== magnitudeB) return (magnitudeA < magnitudeB ? -1 : 1) * a.sign;
  const length = Math.max(a.digits.length, b.digits.length);
  const left = a.digits.padEnd(length, "0"), right = b.digits.padEnd(length, "0");
  return (left < right ? -1 : left > right ? 1 : 0) * a.sign;
}

export interface NumericRules {
  integer?: boolean;
  minimum?: number; maximum?: number;
  exclusiveMinimum?: number; exclusiveMaximum?: number;
  constant?: number; enumeration?: readonly unknown[];
}

export function matchesNumber(token: string, rules: NumericRules): boolean {
  const value = exact(token);
  const cmp = (other: number): number => compare(value, exact(String(other)));
  if (rules.integer && value.sign !== 0 && value.exponent < 0n) return false;
  if (rules.minimum !== undefined && cmp(rules.minimum) < 0) return false;
  if (rules.maximum !== undefined && cmp(rules.maximum) > 0) return false;
  if (rules.exclusiveMinimum !== undefined && cmp(rules.exclusiveMinimum) <= 0) return false;
  if (rules.exclusiveMaximum !== undefined && cmp(rules.exclusiveMaximum) >= 0) return false;
  if (rules.constant !== undefined && cmp(rules.constant) !== 0) return false;
  if (rules.enumeration && !rules.enumeration.some(item => typeof item === "number" && cmp(item) === 0)) return false;
  return true;
}
