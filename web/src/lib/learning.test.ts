import { describe, expect, it } from "vitest";
import { addressedRate, categoryState, isSuppressible, suppressionReason } from "./learning";

const stat = (made: number, addressed: number, upvotes: number, downvotes: number) => ({ category: "style", made, addressed, upvotes, downvotes });

describe("feedback learning helpers", () => {
  it("explains suppression with the server's two conditions", () => {
    expect(suppressionReason(stat(9, 1, 0, 4))).toBe("net downvoted (4 👎 vs 0 👍) · ignored 8 of 9 times");
    expect(suppressionReason(stat(6, 1, 1, 1))).toBe("ignored 5 of 6 times");
    expect(suppressionReason(stat(1, 0, 0, 2))).toBe("net downvoted (2 👎 vs 0 👍)");
  });

  it("does not suppress addressed, upvoted or barely used categories", () => {
    expect(suppressionReason(stat(8, 6, 3, 0))).toBeNull();
    expect(suppressionReason(stat(2, 0, 0, 0))).toBeNull(); // fewer than 3 made
    expect(suppressionReason(stat(5, 0, 2, 1))).toBeNull(); // net upvoted
  });

  it("treats a vote tie like the server: ignored still applies, net downvoted does not", () => {
    expect(suppressionReason(stat(3, 0, 2, 2))).toBe("ignored 3 of 3 times");
  });

  it("never treats logic or security categories as suppressible", () => {
    expect(isSuppressible("style")).toBe(true);
    expect(isSuppressible("logic_error")).toBe(false);
    expect(isSuppressible("injection")).toBe(false);
    const suppressed = new Set(["style"]);
    expect(categoryState("style", suppressed)).toBe("suppressed");
    expect(categoryState("performance", suppressed)).toBe("active");
    expect(categoryState("logic_error", suppressed)).toBe("always");
  });

  it("computes the addressed rate", () => {
    expect(addressedRate({ made: 0, addressed: 0 })).toBeNull();
    expect(addressedRate({ made: 4, addressed: 1 })).toBe(0.25);
  });
});
