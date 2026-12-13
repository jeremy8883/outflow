import { useCallback, useState } from "react";

/**
 * Index-based multi-select with shift-click range support, for plain (non-
 * virtualized) tables like the AI categorisation preview. Mirrors the
 * transactions grid's behaviour: a shift-click from the last-clicked anchor
 * selects the whole range (it adds, never deselects), a plain click toggles one.
 *
 * The transactions grid keeps its own bespoke version (keyed by transaction id,
 * tied to its virtualization/refs); this is the lightweight variant for tables
 * whose rows are stable and addressed by position.
 */
export const useRangeSelection = () => {
  const [selected, setSelected] = useState<Set<number>>(new Set());
  const [anchor, setAnchor] = useState<number | null>(null);

  const toggle = useCallback(
    (index: number, shiftKey: boolean) => {
      setSelected((prev) => {
        const next = new Set(prev);
        if (shiftKey && anchor !== null) {
          const lo = Math.min(anchor, index);
          const hi = Math.max(anchor, index);
          for (let i = lo; i <= hi; i++) next.add(i);
        } else if (next.has(index)) {
          next.delete(index);
        } else {
          next.add(index);
        }
        return next;
      });
      setAnchor(index);
    },
    [anchor],
  );

  /** Replace the whole selection with the given indices (e.g. "select all"). */
  const selectAll = useCallback(
    (indices: number[]) => setSelected(new Set(indices)),
    [],
  );

  const clear = useCallback(() => setSelected(new Set()), []);

  return { selected, setSelected, toggle, selectAll, clear };
};
