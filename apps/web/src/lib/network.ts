export type StellarNetwork = "testnet" | "mainnet";

export const EXPECTED_NETWORK: StellarNetwork =
  process.env.NEXT_PUBLIC_STELLAR_NETWORK === "mainnet" ? "mainnet" : "testnet";

/** Freighter reports `TESTNET` or `PUBLIC`. An unknown network is a mismatch. */
export function isNetworkMismatch(
  walletNetwork: string | null,
  expected: StellarNetwork = EXPECTED_NETWORK,
): boolean {
  const name = walletNetwork?.trim().toLowerCase();
  const normalized = name === "public" || name === "mainnet" ? "mainnet" : name;
  return normalized !== expected;
}
