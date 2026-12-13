import { useCallback, useState } from "react";

export type ColumnWidths = Record<string, number>;

/**
 * Tracks per-column pixel widths for a table rendered with `table-layout:
 * fixed`. Widths live in component state only — they reset on reload (no
 * persistence by design). Pair with `ResizeHandle`, whose drag calls
 * `setWidth(key, px)`.
 */
export const useColumnResize = (initial: ColumnWidths) => {
  const [widths, setWidths] = useState<ColumnWidths>(initial);

  const setWidth = useCallback((key: string, width: number) => {
    setWidths((prev) => ({ ...prev, [key]: width }));
  }, []);

  return { widths, setWidth };
};
