/* eslint-disable react-refresh/only-export-components */
import { createContext, useContext, useMemo, type ReactNode } from "react";

import { useDateFormat } from "../api/settings";
import { DEFAULT_DATE_FORMAT, formatDate } from "../utils/dateTime";

/** App-wide user settings made available to every component. Currently just the
 *  date-display format; add fields here (and source them in the provider) as
 *  more preferences are introduced. */
type Settings = {
  dateFormat: string;
};

const SettingsContext = createContext<Settings>({
  dateFormat: DEFAULT_DATE_FORMAT,
});

/**
 * Sources user settings once (TanStack Query, cached and auto-invalidated on
 * change) and provides them app-wide. Each setting falls back to a default while
 * it loads or when unset, so consumers never flash an empty value. Components
 * outside the provider (e.g. isolated tests) get the context's default value.
 */
export const SettingsProvider = ({ children }: { children: ReactNode }) => {
  const { data: dateFormat } = useDateFormat();
  const value = useMemo<Settings>(
    () => ({ dateFormat: dateFormat ?? DEFAULT_DATE_FORMAT }),
    [dateFormat],
  );
  return (
    <SettingsContext.Provider value={value}>
      {children}
    </SettingsContext.Provider>
  );
};

/** The full settings object. */
export const useSettings = (): Settings => useContext(SettingsContext);

/** The active date-display format token (e.g. "DD-MM-YYYY"). */
export const useDateFormatString = (): string => useSettings().dateFormat;

/** A formatter bound to the active format: `(iso) => "14-06-2026"`. */
export const useFormatDate = (): ((
  iso: string | null | undefined,
) => string) => {
  const format = useDateFormatString();
  return useMemo(
    () => (iso: string | null | undefined) => formatDate(iso, format),
    [format],
  );
};
