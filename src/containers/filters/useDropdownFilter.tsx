import type { ReactNode } from "react";
import { Select } from "@mantine/core";

import { useSearchParamString, useSetSearchParam } from "../../utils/routing";

export type DropdownItem = { value: string; label: string };

/** A single-select dropdown whose value is read from / written to a query-string
 *  key — so the selection is route-derived, deep-linkable, and restored on
 *  reload. Returns `[value, node]`: bind `value` to your query, drop `node` into
 *  a {@link FilterSection}. Clearing the select removes the param (the empty
 *  string means "no filter"). */
export const useDropdownFilter = ({
  label,
  qsKey,
  items,
  defaultValue = "",
  placeholder = "All",
  clearable = true,
  searchable = true,
  disabled = false,
  w = 220,
}: {
  label: string;
  qsKey: string;
  items: DropdownItem[];
  defaultValue?: string;
  placeholder?: string;
  clearable?: boolean;
  searchable?: boolean;
  /** Gate the control when its `items` come from an unresolved/failed query —
   *  pair with a "Loading…"/"Couldn't load…" placeholder so an empty list never
   *  reads as "no options". */
  disabled?: boolean;
  w?: number;
}): [string, ReactNode] => {
  const value = useSearchParamString(qsKey, defaultValue);
  const setParam = useSetSearchParam();

  const node = (
    <Select
      label={label}
      placeholder={placeholder}
      data={items}
      value={value || null}
      onChange={(v) => setParam(qsKey, v, defaultValue)}
      clearable={clearable}
      searchable={searchable}
      disabled={disabled}
      w={w}
    />
  );

  return [value, node];
};
