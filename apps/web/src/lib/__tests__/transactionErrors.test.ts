import { describeTransactionError } from "../transactionErrors";

describe("describeTransactionError", () => {
  it("gives a next step for known errors", () => {
    const view = describeTransactionError(new Error("User declined access"));
    expect(view.known).toBe(true);
    expect(view.nextStep).toBeDefined();
  });

  it("keeps unknown errors visible", () => {
    expect(describeTransactionError(new Error("op_weird_thing"))).toEqual({
      known: false,
      message: "op_weird_thing",
    });
    expect(describeTransactionError(undefined).message).toMatch(/unknown/i);
  });
});
