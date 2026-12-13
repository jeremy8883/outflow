import { Group, Table } from "@mantine/core";
import {
  ChevronDownIcon,
  ChevronUpIcon,
} from "@heroicons/react/24/outline";

import styles from "./DataTable.module.css";
import { ResizeHandle } from "./ResizeHandle";

export type SortDirection = "asc" | "desc";

export type SortState<TCol extends string> = {
  col: TCol;
  direction: SortDirection;
};

type Props<TCol extends string> = {
  label: string;
  col: TCol;
  sort: SortState<TCol>;
  onClick: (col: TCol) => void;
  width?: number;
  align?: "left" | "right";
  /** When set, renders a drag-to-resize divider that reports new widths. */
  onResize?: (width: number) => void;
};

export const SortHeader = <TCol extends string>({
  label,
  col,
  sort,
  onClick,
  width,
  align,
  onResize,
}: Props<TCol>) => {
  const active = sort.col === col;
  const Indicator = !active
    ? null
    : sort.direction === "asc"
      ? ChevronUpIcon
      : ChevronDownIcon;
  return (
    <Table.Th
      onClick={() => onClick(col)}
      className={styles.sortHeader}
      style={{ width, textAlign: align ?? "left" }}
    >
      <Group
        gap={4}
        wrap="nowrap"
        justify={align === "right" ? "flex-end" : "flex-start"}
      >
        {label}
        {Indicator && (
          <Indicator style={{ width: 12, height: 12 }} aria-hidden />
        )}
      </Group>
      {onResize && <ResizeHandle onResize={onResize} />}
    </Table.Th>
  );
};
