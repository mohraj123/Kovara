import { parseStroops } from "../amount";

describe("parseStroops", () => {
  it("keeps full precision", () => {
    expect(parseStroops("0.0000001")).toBe(BigInt(1));
    expect(parseStroops("0.29")).toBe(BigInt(2_900_000));
    expect(parseStroops("10000")).toBe(BigInt("100000000000"));
    expect(parseStroops("10000.0000001")).toBe(BigInt("100000000001"));
    expect(parseStroops(".5")).toBe(BigInt(5_000_000));
  });

  it("rejects extra precision and non-decimals", () => {
    for (const bad of ["0.00000001", "1e3", "-1", "1,5", "abc", ".", ""]) {
      expect(parseStroops(bad)).toBeNull();
    }
  });
});
