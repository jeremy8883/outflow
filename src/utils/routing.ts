import { useCallback } from "react";
import { useSearchParams } from "react-router";

/** Read one query-string value, falling back to `defaultValue` when absent.
 *  The single seam every routable filter reads through, so "state lives in the
 *  URL" stays a one-liner at each call site. */
export const useSearchParamString = (key: string, defaultValue = ""): string => {
  const [params] = useSearchParams();
  return params.get(key) ?? defaultValue;
};

/** A setter that updates one query-string key while preserving the rest. The key
 *  is *removed* when the value is empty/null or equals `defaultValue`, so default
 *  state never shows up in the URL (clean links, and "is this the default?" is
 *  just "is the param absent?"). */
export const useSetSearchParam = (): ((
  key: string,
  value: string | null,
  defaultValue?: string,
) => void) => {
  const [, setParams] = useSearchParams();
  return useCallback(
    (key, value, defaultValue = "") => {
      setParams((prev) => {
        const next = new URLSearchParams(prev);
        if (value == null || value === "" || value === defaultValue) {
          next.delete(key);
        } else {
          next.set(key, value);
        }
        return next;
      });
    },
    [setParams],
  );
};
