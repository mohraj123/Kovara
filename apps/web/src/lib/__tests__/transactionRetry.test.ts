import { classifyFailure } from "../transactionRetry";

describe("classifyFailure", () => {
  it("allows retry for contract and wallet refusals", () => {
    const contract = new Error("paused");
    contract.name = "SorobanContractError";
    expect(classifyFailure(contract)).toBe("definitive");
    expect(classifyFailure(new Error("User declined access"))).toBe("definitive");
  });

  it("does not for timeouts, network errors or junk", () => {
    expect(classifyFailure(new Error("Request timed out"))).toBe("unknown");
    expect(classifyFailure(new Error("Failed to fetch"))).toBe("unknown");
    expect(classifyFailure("boom")).toBe("unknown");
  });
});
