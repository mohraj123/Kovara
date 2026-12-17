import { isNetworkMismatch } from "../network";

describe("isNetworkMismatch", () => {
  it("understands Freighter's names", () => {
    expect(isNetworkMismatch("TESTNET", "testnet")).toBe(false);
    expect(isNetworkMismatch("PUBLIC", "mainnet")).toBe(false);
    expect(isNetworkMismatch("PUBLIC", "testnet")).toBe(true);
    expect(isNetworkMismatch("FUTURENET", "testnet")).toBe(true);
    expect(isNetworkMismatch(null, "testnet")).toBe(true);
  });
});
