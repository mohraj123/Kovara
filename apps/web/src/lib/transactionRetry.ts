/**
 * "definitive": the transaction certainly did not go through, so retrying is
 * safe. "unknown": it may have been submitted, so a retry could pay twice.
 */
export type FailureKind = "definitive" | "unknown";

export function classifyFailure(error: unknown): FailureKind {
  if (!(error instanceof Error)) return "unknown";
  if (error.name === "SorobanContractError") return "definitive";
  return /reject|declin|denied/i.test(error.message) ? "definitive" : "unknown";
}
