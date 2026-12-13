import { useQuery } from "@tanstack/react-query";

import { useApiMutation } from "../hooks/useApiMutation";
import { DEFAULT_DATE_FORMAT } from "../utils/dateTime";
import { DEFAULT_CURRENCY } from "../utils/money";
import { getSetting, setSetting } from "./aiRules";

/** Settings key holding the user's preferred date-display format (a dayjs token
 *  from {@link DATE_FORMATS}). Absent → {@link DEFAULT_DATE_FORMAT}. */
export const DATE_FORMAT_KEY = "date_display_format";

/** The chosen date-display format, defaulted while loading / when unset. */
export const useDateFormat = () =>
  useQuery({
    queryKey: ["setting", DATE_FORMAT_KEY],
    queryFn: () => getSetting(DATE_FORMAT_KEY),
    select: (v) => v ?? DEFAULT_DATE_FORMAT,
  });

export const useSetDateFormat = () =>
  useApiMutation((value: string) => setSetting(DATE_FORMAT_KEY, value));

/** Settings key holding the app's default currency: pre-selected when creating
 *  an account, and the quote currency crypto holdings are valued in (the
 *  sidebar's Investments total; `sync_exchange_rates` reads the same key).
 *  Absent → {@link DEFAULT_CURRENCY}. */
export const DEFAULT_CURRENCY_KEY = "default_currency";

/** The chosen default currency, defaulted while loading / when unset. */
export const useDefaultCurrency = () =>
  useQuery({
    queryKey: ["setting", DEFAULT_CURRENCY_KEY],
    queryFn: () => getSetting(DEFAULT_CURRENCY_KEY),
    select: (v) => v ?? DEFAULT_CURRENCY,
  });

export const useSetDefaultCurrency = () =>
  useApiMutation((value: string) => setSetting(DEFAULT_CURRENCY_KEY, value));

