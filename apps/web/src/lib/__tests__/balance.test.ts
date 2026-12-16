import { fundingStatus } from "../balance";

describe("fundingStatus", () => {
  it("separates zero, unavailable, malformed and funded", () => {
    expect(fundingStatus("0.0000000")).toBe("zero");
    expect(fundingStatus("0.0000001")).toBe("funded");
    expect(fundingStatus(null)).toBe("unavailable");
    expect(fundingStatus("")).toBe("malformed");
    expect(fundingStatus("12abc")).toBe("malformed");
    expect(fundingStatus("NaN")).toBe("malformed");
  });
});
