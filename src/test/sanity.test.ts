import { describe, expect, it } from "vitest";

describe("vitest", () => {
  it("runs in happy-dom", () => {
    expect(document).toBeDefined();
    expect(1 + 1).toBe(2);
  });
});
