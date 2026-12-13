import type { ReactNode } from "react";
import { DatePickerInput } from "@mantine/dates";

import { useDateFormatString } from "../../contexts/SettingsProvider";
import { useSearchParamString, useSetSearchParam } from "../../utils/routing";

/** An inclusive `[from, to]` window as ISO `YYYY-MM-DD` strings (the wire format
 *  the backend filters on). `null` on a bound means "open-ended". */
export type RangeValue = [string | null, string | null];

// A whole range collapses to one query param: "from_to" (either side may be
// blank). The underscore can't appear in an ISO date, so splitting is safe.
const DELIM = "_";

export const serializeRange = (r: RangeValue): string =>
  r.map((v) => v ?? "").join(DELIM);

export const deserializeRange = (s: string): RangeValue => {
  const [from, to] = s.split(DELIM);
  return [from || null, to || null];
};

/** A date-range picker bound to a single query-string key (serialized as one
 *  `from_to` param). Returns `[value, node, setRange]`: `setRange` lets presets
 *  drive the same param programmatically. `defaultValue` is elided from the URL
 *  when matched, so the default window keeps links clean. */
export const useDateRangeFilter = ({
  label,
  qsKey,
  defaultValue = [null, null],
  placeholder = "Any dates",
  w = 240,
}: {
  label: string;
  qsKey: string;
  defaultValue?: RangeValue;
  placeholder?: string;
  w?: number;
}): [RangeValue, ReactNode, (r: RangeValue) => void] => {
  const def = serializeRange(defaultValue);
  const value = deserializeRange(useSearchParamString(qsKey, def));
  const setParam = useSetSearchParam();
  const setRange = (r: RangeValue) => setParam(qsKey, serializeRange(r), def);
  const dateFormat = useDateFormatString();

  const node = (
    <DatePickerInput
      type="range"
      label={label}
      placeholder={placeholder}
      valueFormat={dateFormat}
      clearable
      allowSingleDateInRange
      value={value}
      onChange={(r) => setRange(r as RangeValue)}
      w={w}
    />
  );

  return [value, node, setRange];
};
