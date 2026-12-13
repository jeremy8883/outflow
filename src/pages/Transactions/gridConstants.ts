// Every body row is locked to this height (see DataTable.module.css). Kept in a
// plain module (not the component file) so both the CSS-var wiring and the row
// virtualizer can import one source of truth and position rows arithmetically
// without measuring them.
export const GRID_ROW_HEIGHT = 40;
