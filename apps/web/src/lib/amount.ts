/** Stellar amounts have 7 decimal places: 1 unit = 10^7 stroops. */
const DECIMALS = 7;
export const STROOPS_PER_UNIT = BigInt(10_000_000);

/**
 * Parse a decimal string into stroops without going through floating point.
 * Returns null for anything that is not a plain non-negative decimal with at
 * most 7 decimal places.
 */
export function parseStroops(value: string): bigint | null {
  const match = /^(\d*)(?:\.(\d*))?$/.exec(value.trim());
  if (!match) return null;
  const [, whole, fraction = ""] = match;
  if ((!whole && !fraction) || fraction.length > DECIMALS) return null;
  return (
    BigInt(whole || "0") * STROOPS_PER_UNIT + BigInt(fraction.padEnd(DECIMALS, "0"))
  );
}
