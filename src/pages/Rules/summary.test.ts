import { describe, expect, it } from "vitest";

import type { RuleNode } from "../../types";
import { opsForField, summarizeNode, validateTree } from "./summary";

describe("opsForField", () => {
  it("offers text operators for description", () => {
    expect(opsForField("description")).toEqual([
      "contains",
      "starts_with",
      "ends_with",
      "equals",
    ]);
  });

  it("offers numeric operators for amounts", () => {
    expect(opsForField("outflow")).toEqual(["gt", "gte", "lt", "lte", "equals"]);
    expect(opsForField("inflow")).toEqual(["gt", "gte", "lt", "lte", "equals"]);
  });
});

describe("summarizeNode", () => {
  it("formats a text comparison", () => {
    expect(
      summarizeNode({
        type: "comparison",
        field: "description",
        op: "contains",
        value: "BP",
      }),
    ).toBe('Description contains "BP"');
  });

  it("formats a numeric comparison as dollars from cents", () => {
    expect(
      summarizeNode({
        type: "comparison",
        field: "outflow",
        op: "gt",
        value: "2000",
      }),
    ).toBe("Outflow > $20.00");
  });

  it("joins an AND group", () => {
    const node: RuleNode = {
      type: "group",
      operator: "and",
      children: [
        { type: "comparison", field: "outflow", op: "gt", value: "2000" },
        { type: "comparison", field: "description", op: "contains", value: "BP" },
      ],
    };
    expect(summarizeNode(node)).toBe('Outflow > $20.00 AND Description contains "BP"');
  });

  it("parenthesises a nested group", () => {
    const node: RuleNode = {
      type: "group",
      operator: "and",
      children: [
        { type: "comparison", field: "outflow", op: "gt", value: "2000" },
        {
          type: "group",
          operator: "or",
          children: [
            { type: "comparison", field: "description", op: "contains", value: "bp" },
            { type: "comparison", field: "description", op: "contains", value: "shell" },
          ],
        },
      ],
    };
    expect(summarizeNode(node)).toBe(
      'Outflow > $20.00 AND (Description contains "bp" OR Description contains "shell")',
    );
  });

  it("describes an empty group", () => {
    expect(summarizeNode({ type: "group", operator: "and", children: [] })).toBe(
      "(no conditions)",
    );
  });
});

describe("validateTree", () => {
  it("rejects an empty group", () => {
    expect(validateTree({ type: "group", operator: "and", children: [] })).toMatch(
      /at least one condition/,
    );
  });

  it("rejects empty text", () => {
    expect(
      validateTree({
        type: "group",
        operator: "and",
        children: [
          { type: "comparison", field: "description", op: "contains", value: "  " },
        ],
      }),
    ).toMatch(/text/);
  });

  it("rejects a non-numeric amount", () => {
    expect(
      validateTree({
        type: "group",
        operator: "and",
        children: [{ type: "comparison", field: "outflow", op: "gt", value: "" }],
      }),
    ).toMatch(/amount/);
  });

  it("accepts a valid tree", () => {
    expect(
      validateTree({
        type: "group",
        operator: "and",
        children: [
          { type: "comparison", field: "outflow", op: "gt", value: "2000" },
          { type: "comparison", field: "description", op: "contains", value: "BP" },
        ],
      }),
    ).toBeNull();
  });
});
