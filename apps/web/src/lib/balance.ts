export type FundingStatus = "funded" | "zero" | "unavailable" | "malformed";

/**
 * `null` means the balance could not be fetched. Anything that is not a Stellar
 * decimal amount is malformed, so it is never mistaken for zero or for funds.
 */
export function fundingStatus(balance: string | null): FundingStatus {
  if (balance === null) return "unavailable";
  if (!/^\d+(\.\d{1,7})?$/.test(balance)) return "malformed";
  return /[1-9]/.test(balance) ? "funded" : "zero";
}
