export interface TransactionErrorView {
  /** False when the error was not recognised; `message` is then shown as received. */
  known: boolean;
  message: string;
  nextStep?: string;
}

const KNOWN: { pattern: RegExp; message: string; nextStep: string }[] = [
  {
    pattern: /reject|declin|denied/i,
    message: "The transaction was rejected in your wallet.",
    nextStep: "Submit again and approve the request in your wallet.",
  },
  {
    pattern: /insufficient/i,
    message: "There are not enough funds for this transaction.",
    nextStep: "Add funds or lower the amount, then submit again.",
  },
  {
    pattern: /network mismatch|wrong network/i,
    message: "Your wallet is on a different network.",
    nextStep: "Switch networks in your wallet and reconnect.",
  },
  {
    pattern: /timeout|timed out/i,
    message: "The network did not answer in time.",
    nextStep: "Check your transaction history before submitting again.",
  },
];

export function describeTransactionError(error: unknown): TransactionErrorView {
  const raw =
    error instanceof Error ? error.message : typeof error === "string" ? error : "";
  const match = KNOWN.find(({ pattern }) => pattern.test(raw));
  if (match) {
    return { known: true, message: match.message, nextStep: match.nextStep };
  }
  return { known: false, message: raw || "The transaction failed for an unknown reason." };
}
