import type { ReactNode } from "react";
import { useEffect, useRef, useState } from "react";
import { TextInput } from "@mantine/core";
import { useDebouncedValue } from "@mantine/hooks";

import { useSearchParamString, useSetSearchParam } from "../../utils/routing";

/** A debounced text input bound to a query-string key. Typing updates local
 *  state instantly but only writes the param (and so refetches / pushes to the
 *  URL) after `debounceMs` of quiet — a search box shouldn't spam history or the
 *  backend on every keystroke. Stays in sync when the param changes from outside
 *  (Reset button, deep link, back/forward). Returns `[committedValue, node]`. */
export const useTextFilter = ({
  label,
  qsKey,
  placeholder = "",
  debounceMs = 300,
  w = 220,
  leftSection,
}: {
  label: string;
  qsKey: string;
  placeholder?: string;
  debounceMs?: number;
  w?: number;
  leftSection?: ReactNode;
}): [string, ReactNode] => {
  const committed = useSearchParamString(qsKey);
  const setParam = useSetSearchParam();
  const [local, setLocal] = useState(committed);
  const [debounced] = useDebouncedValue(local, debounceMs);
  // What we last pushed to the URL — guards against a redundant write on mount
  // and lets external changes (below) win without bouncing back.
  const lastWritten = useRef(committed);

  // External changes win over stale local input. Tracking `lastWritten` too so
  // the write-effect doesn't immediately re-push the old value.
  useEffect(() => {
    if (committed !== lastWritten.current) {
      lastWritten.current = committed;
      setLocal(committed);
    }
  }, [committed]);

  // Push the settled value once typing pauses.
  useEffect(() => {
    if (debounced === lastWritten.current) return;
    lastWritten.current = debounced;
    setParam(qsKey, debounced);
  }, [debounced, qsKey, setParam]);

  const node = (
    <TextInput
      label={label}
      placeholder={placeholder}
      value={local}
      onChange={(e) => setLocal(e.currentTarget.value)}
      leftSection={leftSection}
      w={w}
    />
  );

  return [committed, node];
};
