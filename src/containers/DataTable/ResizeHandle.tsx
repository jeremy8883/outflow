import { useRef } from "react";

import styles from "./DataTable.module.css";

type Props = {
  /** Called with the new pixel width as the user drags the divider. */
  onResize: (width: number) => void;
  /** Smallest width the column can be dragged/fitted to. */
  min?: number;
  /** Largest width a double-click auto-fit will produce. */
  maxAutoFit?: number;
};

// Reused offscreen canvas for text measurement.
let measureCanvas: HTMLCanvasElement | null = null;

const fontOf = (el: Element): string => {
  const cs = window.getComputedStyle(el);
  return `${cs.fontStyle} ${cs.fontWeight} ${cs.fontSize} ${cs.fontFamily}`;
};

// Extra width to reserve for an icon that sits beside the text but can't be
// measured as text — a sort chevron in a header, a combobox/select chevron, or
// a clear button in a cell.
const ICON_BUFFER = 32;

/** Rendered text width of a header/body cell's content (input value, its
 *  placeholder, or plain text), in CSS pixels, plus an allowance for any icon. */
const measureCell = (cell: Element, ctx: CanvasRenderingContext2D): number => {
  const field = cell.querySelector("input, textarea") as
    | HTMLInputElement
    | HTMLTextAreaElement
    | null;
  const el = field ?? cell;
  const text = field
    ? field.value || field.placeholder || ""
    : (el.textContent ?? "");
  ctx.font = fontOf(el);
  let width = ctx.measureText(text).width;
  if (cell.querySelector("svg")) width += ICON_BUFFER;
  return width;
};

/**
 * A draggable divider for the right edge of a `<Table.Th>` (which must be
 * `position: relative`). Drag to resize; double-click to auto-fit the column to
 * its widest cell (clamped to [min, maxAutoFit]). It measures the header's
 * current rendered width on pointer-down — so it works regardless of where
 * state thinks the width is. stopPropagation keeps a drag or double-click from
 * triggering a sortable header's click-to-sort.
 */
export const ResizeHandle = ({
  onResize,
  min = 48,
  maxAutoFit = 500,
}: Props) => {
  const ref = useRef<HTMLDivElement>(null);

  const onPointerDown = (e: React.PointerEvent<HTMLDivElement>) => {
    e.preventDefault();
    e.stopPropagation();
    const th = ref.current?.closest("th");
    if (!th) return;
    const startX = e.clientX;
    const startWidth = th.getBoundingClientRect().width;

    const move = (ev: PointerEvent) => {
      onResize(Math.max(min, startWidth + (ev.clientX - startX)));
    };
    const up = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
      document.body.style.cursor = "";
      document.body.style.userSelect = "";
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
    document.body.style.cursor = "col-resize";
    document.body.style.userSelect = "none";
  };

  const onDoubleClick = (e: React.MouseEvent<HTMLDivElement>) => {
    e.preventDefault();
    e.stopPropagation();
    const th = ref.current?.closest("th");
    const table = th?.closest("table");
    const headRow = th?.parentElement;
    if (!th || !table || !headRow) return;
    const colIndex = Array.prototype.indexOf.call(headRow.children, th);
    if (colIndex < 0) return;

    measureCanvas ??= document.createElement("canvas");
    const ctx = measureCanvas.getContext("2d");
    if (!ctx) return;

    let max = measureCell(th, ctx);
    table.querySelectorAll("tbody tr").forEach((row) => {
      const cell = row.children[colIndex];
      if (cell) max = Math.max(max, measureCell(cell, ctx));
    });

    // Cell horizontal padding + a little breathing room (and room for a sort
    // chevron in sortable headers).
    const PADDING = 32;
    onResize(Math.min(maxAutoFit, Math.max(min, Math.ceil(max) + PADDING)));
  };

  return (
    <div
      ref={ref}
      className={styles.resizeHandle}
      onPointerDown={onPointerDown}
      onClick={(e) => e.stopPropagation()}
      onDoubleClick={onDoubleClick}
      role="separator"
      aria-orientation="vertical"
      aria-hidden
    />
  );
};
