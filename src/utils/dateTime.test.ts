import dayjs from "dayjs";
import { describe, expect, it } from "vitest";

import {
  DEFAULT_DATE_FORMAT,
  formatDate,
  formatTimestamp,
  isIsoDate,
  orderFromFormat,
} from "./dateTime";

describe("formatDate", () => {
  it("defaults to DD-MM-YYYY", () => {
    expect(DEFAULT_DATE_FORMAT).toBe("DD-MM-YYYY");
    expect(formatDate("2026-06-14")).toBe("14-06-2026");
  });

  it.each([
    ["DD-MM-YYYY", "14-06-2026"],
    ["MM-DD-YYYY", "06-14-2026"],
    ["YYYY-MM-DD", "2026-06-14"],
  ])("formats 2026-06-14 as %s", (format, expected) => {
    expect(formatDate("2026-06-14", format)).toBe(expected);
  });

  it("returns '' for blank/invalid input", () => {
    expect(formatDate(null)).toBe("");
    expect(formatDate(undefined)).toBe("");
    expect(formatDate("")).toBe("");
    expect(formatDate("not-a-date")).toBe("");
  });
});

describe("orderFromFormat", () => {
  it.each([
    ["DD-MM-YYYY", "dmy"],
    ["DD/MM/YYYY", "dmy"],
    ["MM-DD-YYYY", "mdy"],
    ["MM/DD/YYYY", "mdy"],
    ["YYYY-MM-DD", "ymd"],
  ])("reads field order of %s as %s", (format, order) => {
    expect(orderFromFormat(format)).toBe(order);
  });

  it("falls back to day-first for unrecognised formats", () => {
    expect(orderFromFormat("garbage")).toBe("dmy");
  });
});

describe("formatTimestamp", () => {
  it("formats a local-offset timestamp as date + time in the given format", () => {
    // Built with the runner's own offset, so the local conversion is the
    // identity and the expectation holds in any timezone.
    const iso = dayjs("2026-07-09 14:32:05", "YYYY-MM-DD HH:mm:ss").format();
    expect(formatTimestamp(iso, "DD-MM-YYYY")).toBe("09-07-2026 2:32 pm");
    expect(formatTimestamp(iso)).toBe("09-07-2026 2:32 pm");
    expect(formatTimestamp(iso, "YYYY-MM-DD")).toBe("2026-07-09 2:32 pm");
  });

  it("renders the same instant identically regardless of its written offset", () => {
    // The value names its own zone, so these two spellings of one instant must
    // agree after conversion to local time.
    expect(formatTimestamp("2026-07-09T04:32:05Z")).toBe(
      formatTimestamp("2026-07-09T14:32:05+10:00"),
    );
  });

  it("returns '' for blank/invalid input", () => {
    expect(formatTimestamp(null)).toBe("");
    expect(formatTimestamp(undefined)).toBe("");
    expect(formatTimestamp("")).toBe("");
    expect(formatTimestamp("not-a-timestamp")).toBe("");
  });
});

describe("isIsoDate", () => {
  it("accepts real ISO dates and rejects others", () => {
    expect(isIsoDate("2026-06-14")).toBe(true);
    expect(isIsoDate("2026-02-30")).toBe(false);
    expect(isIsoDate("14-06-2026")).toBe(false);
  });
});
