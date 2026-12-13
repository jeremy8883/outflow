import { act, renderHook } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import { useRangeSelection } from "./useRangeSelection";

describe("useRangeSelection", () => {
  it("toggles a single index on and off", () => {
    const { result } = renderHook(() => useRangeSelection());
    act(() => result.current.toggle(2, false));
    expect([...result.current.selected]).toEqual([2]);
    act(() => result.current.toggle(2, false));
    expect(result.current.selected.size).toBe(0);
  });

  it("shift-click selects the range from the last anchor (adds, never deselects)", () => {
    const { result } = renderHook(() => useRangeSelection());
    act(() => result.current.toggle(1, false)); // anchor at 1
    act(() => result.current.toggle(4, true)); // shift to 4 → 1..4
    expect([...result.current.selected].sort((a, b) => a - b)).toEqual([
      1, 2, 3, 4,
    ]);
    // A further shift-click only ever adds to the selection.
    act(() => result.current.toggle(0, true)); // anchor now 4, range 0..4
    expect([...result.current.selected].sort((a, b) => a - b)).toEqual([
      0, 1, 2, 3, 4,
    ]);
  });

  it("selectAll replaces the selection and clear empties it", () => {
    const { result } = renderHook(() => useRangeSelection());
    act(() => result.current.toggle(9, false));
    act(() => result.current.selectAll([0, 1, 2]));
    expect([...result.current.selected].sort((a, b) => a - b)).toEqual([
      0, 1, 2,
    ]);
    act(() => result.current.clear());
    expect(result.current.selected.size).toBe(0);
  });
});
