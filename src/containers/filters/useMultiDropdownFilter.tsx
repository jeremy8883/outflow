import type { ReactNode } from "react";
import { MultiSelect } from "@mantine/core";

import { useSearchParamString, useSetSearchParam } from "../../utils/routing";
import type { DropdownItem } from "./useDropdownFilter";

/** A multi-select dropdown whose value is a comma-separated list stored in a
 *  query-string key — so the selection is route-derived, deep-linkable, and
 *  restored on reload (the sibling of {@link useDropdownFilter}). Returns
 *  `[values, node]`: `values` is the parsed list, `node` drops into a
 *  {@link FilterSection}. Clearing to empty removes the param (empty = "all"). */
export const useMultiDropdownFilter = ({
  label,
  qsKey,
  items,
  placeholder = "All",
  searchable = true,
  disabled = false,
  w = 260,
}: {
  label: string;
  qsKey: string;
  items: DropdownItem[];
  placeholder?: string;
  searchable?: boolean;
  /** Gate the control when its `items` come from an unresolved/failed query —
   *  pair with a "Loading…"/"Couldn't load…" placeholder so an empty list never
   *  reads as "no options". */
  disabled?: boolean;
  w?: number;
}): [string[], ReactNode] => {
  const raw = useSearchParamString(qsKey);
  const setParam = useSetSearchParam();
  // Split on comma, drop blanks so a trailing/empty segment never yields "".
  const values = raw ? raw.split(",").filter(Boolean) : [];

  const node = (
    <MultiSelect
      label={label}
      placeholder={values.length === 0 ? placeholder : undefined}
      data={items}
      value={values}
      onChange={(v) => setParam(qsKey, v.join(","))}
      searchable={searchable}
      disabled={disabled}
      clearable
      w={w}
    />
  );

  return [values, node];
};
