import { Table, type TableProps } from "@mantine/core";

import styles from "./DataTable.module.css";

export const DataTable = ({
  className,
  withTableBorder = true,
  withColumnBorders = true,
  highlightOnHover = true,
  ...props
}: TableProps) => (
  <Table
    className={[styles.gridTable, className].filter(Boolean).join(" ")}
    withTableBorder={withTableBorder}
    withColumnBorders={withColumnBorders}
    highlightOnHover={highlightOnHover}
    {...props}
  />
);

export { SortHeader } from "./SortHeader";
export { ResizeHandle } from "./ResizeHandle";
export { TextCell } from "./cells/TextCell";
export { DateCell } from "./cells/DateCell";
