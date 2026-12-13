/** Shared look for the hover-highlight band (a ReferenceArea) across the three
 *  reports charts: a solid, month-wide band drawn *behind* the data — matching
 *  the bar chart's built-in cursor. A ReferenceArea (zIndex `area`) renders below
 *  lines and bars, unlike recharts' tooltip cursor which sits above line charts.
 *  `ifOverflow: "hidden"` clips a month band that runs past the axis (e.g. the
 *  balance chart's end-of-month edge) instead of dropping it. */
export const HOVER_BAND = {
  fill: "var(--mantine-color-default-hover)",
  fillOpacity: 1,
  stroke: "none",
  ifOverflow: "hidden",
} as const;
