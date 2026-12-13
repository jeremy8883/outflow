import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { DAY_PRESETS } from "./dateRangePresets";

describe("DAY_PRESETS", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    // Just after midnight on Jan 1st: yesterday is in the previous year.
    vi.setSystemTime(new Date(2026, 0, 1, 0, 5));
  });
  afterEach(() => vi.useRealTimers());

  const range = (key: string) => DAY_PRESETS.find((p) => p.key === key)!.range();

  it("today is a single-day range on the local date", () => {
    expect(range("today")).toEqual(["2026-01-01", "2026-01-01"]);
  });

  it("yesterday crosses month/year boundaries", () => {
    expect(range("yesterday")).toEqual(["2025-12-31", "2025-12-31"]);
  });
});
