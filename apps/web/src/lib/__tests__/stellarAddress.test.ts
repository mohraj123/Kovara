import { isValidStellarAddress } from "../validation/stellarAddress";

const VALID = "GA5ZSEJYB37JRC5AVCIA5MOP4RHTM335X2KGX3IHOJAPP5RE34K4KZVN";

describe("isValidStellarAddress", () => {
  it("accepts a real account address", () => {
    expect(isValidStellarAddress(VALID)).toBe(true);
  });

  it("rejects a bad checksum and wrong shapes", () => {
    expect(isValidStellarAddress(VALID.slice(0, -1) + "A")).toBe(false);
    expect(isValidStellarAddress(VALID.slice(0, -1))).toBe(false);
    expect(isValidStellarAddress("G" + "A".repeat(55))).toBe(false);
  });
});
