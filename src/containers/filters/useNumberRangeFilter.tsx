import type { ReactNode } from "react";
import { useEffect, useRef, useState } from "react";
import { Group, NumberInput, Stack, Text } from "@mantine/core";
import { useDebouncedValue } from "@mantine/hooks";

import { useSearchParamString, useSetSearchParam } from "../../utils/routing";

/** An inclusive `[min, max]` numeric window. `null` on a bound means open-ended
 *  (−∞ / +∞). Plain numbers in whatever unit the caller works in. */
export type NumberRangeValue = [number | null, number | null];

// The pair collapses to one query param: "min_max" (either side may be blank).
const DELIM = "_";

export const serializeNumberRange = (r: NumberRangeValue): string =>
  r.map((v) => (v == null ? "" : String(v))).join(DELIM);

export const deserializeNumberRange = (s: string): NumberRangeValue => {
  const [min, max] = s.split(DELIM);
  const num = (v: string | undefined): number | null => {
    if (v == null || v.trim() === "") return null;
    const n = Number(v);
    return Number.isFinite(n) ? n : null;
  };
  return [num(min), num(max)];
};

// The inputs hold the raw editing value (a string mid-typing, e.g. "12."), so a
// controlled NumberInput doesn't fight the user by eating a trailing dot.
type LocalRange = [number | string, number | string];

const localToSerialized = (r: LocalRange): string =>
  r
    .map((v) => {
      if (v === "" || v == null) return "";
      const n = Number(v);
      return Number.isFinite(n) ? String(n) : "";
    })
    .join(DELIM);

/** A two-field numeric range bound to a single query-string key (serialized as
 *  one `min_max` param). Typing updates local state instantly but only writes the
 *  param after `debounceMs` of quiet, so it doesn't spam history / the backend on
 *  every keystroke (mirrors {@link useTextFilter}). Empty side = open-ended.
 *  Returns `[committedValue, node]`. */
export const useNumberRangeFilter = ({
  label,
  qsKey,
  debounceMs = 300,
  minPlaceholder = "Min",
  maxPlaceholder = "Max",
  prefix,
  w = 120,
}: {
  label: string;
  qsKey: string;
  debounceMs?: number;
  minPlaceholder?: string;
  maxPlaceholder?: string;
  prefix?: string;
  w?: number;
}): [NumberRangeValue, ReactNode] => {
  const def = serializeNumberRange([null, null]);
  const committedStr = useSearchParamString(qsKey, def);
  const committed = deserializeNumberRange(committedStr);
  const setParam = useSetSearchParam();

  const [local, setLocal] = useState<LocalRange>([
    committed[0] ?? "",
    committed[1] ?? "",
  ]);
  const [debounced] = useDebouncedValue(localToSerialized(local), debounceMs);
  // What we last pushed to the URL — guards a redundant write on mount and lets
  // external changes (Reset, deep link, back/forward) win without bouncing back.
  const lastWritten = useRef(committedStr);

  useEffect(() => {
    if (committedStr !== lastWritten.current) {
      lastWritten.current = committedStr;
      const next = deserializeNumberRange(committedStr);
      setLocal([next[0] ?? "", next[1] ?? ""]);
    }
  }, [committedStr]);

  useEffect(() => {
    if (debounced === lastWritten.current) return;
    lastWritten.current = debounced;
    setParam(qsKey, debounced, def);
  }, [debounced, qsKey, setParam, def]);

  const node = (
    <Stack gap={4}>
      <Text size="sm" fw={500}>
        {label}
      </Text>
      <Group gap="xs" align="center" wrap="nowrap">
        <NumberInput
          aria-label={`${label} minimum`}
          placeholder={minPlaceholder}
          prefix={prefix}
          value={local[0]}
          onChange={(v) => setLocal([v, local[1]])}
          hideControls
          decimalScale={2}
          w={w}
        />
        <Text c="dimmed">–</Text>
        <NumberInput
          aria-label={`${label} maximum`}
          placeholder={maxPlaceholder}
          prefix={prefix}
          value={local[1]}
          onChange={(v) => setLocal([local[0], v])}
          hideControls
          decimalScale={2}
          w={w}
        />
      </Group>
    </Stack>
  );

  return [committed, node];
};
