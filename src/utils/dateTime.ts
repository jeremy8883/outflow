import dayjs from "dayjs";
import customParseFormat from "dayjs/plugin/customParseFormat";
import utc from "dayjs/plugin/utc";

let initialized = false;

export const initDayJs = () => {
  if (initialized) return;
  dayjs.extend(customParseFormat);
  dayjs.extend(utc);
  initialized = true;
};

// Extend dayjs eagerly so the strict-parse helpers below work no matter which
// module imports them first (not just once a DateInput has mounted).
initDayJs();

// How dates are shown to the user. Default DD-MM-YYYY (dashes); the user can
// override it via the "date_display_format" setting (see src/api/settings.ts),
// surfaced app-wide through src/contexts/SettingsProvider. Wire dates are
// always stored as ISO YYYY-MM-DD — this only governs display and entry.
export const DEFAULT_DATE_FORMAT = "DD-MM-YYYY";

/** The display formats the Settings dropdown offers. Dash-separated only — date
 *  *entry* still accepts "/" (and ".") and normalises it, so there's no need to
 *  also offer slash variants. Each entry is both the label shown to the user and
 *  the dayjs token used to format/parse, so one list drives the <Select> and the
 *  formatter alike. (Distinct from `DATE_FORMATS` in `types.ts`, which are the
 *  formats the import parser understands.) */
export const DATE_DISPLAY_FORMATS = [
  "DD-MM-YYYY",
  "MM-DD-YYYY",
  "YYYY-MM-DD",
] as const;

export type DateDisplayFormat = (typeof DATE_DISPLAY_FORMATS)[number];

/** True when `s` is a real YYYY-MM-DD calendar date (strict). */
export const isIsoDate = (s: string): boolean =>
  dayjs(s, "YYYY-MM-DD", true).isValid();

/** Format an ISO (YYYY-MM-DD) date for display in `format` (defaults to
 *  {@link DEFAULT_DATE_FORMAT}). Blank/invalid → "". */
export const formatDate = (
  iso: string | null | undefined,
  format: string = DEFAULT_DATE_FORMAT,
): string => {
  if (!iso) return "";
  const d = dayjs(iso, "YYYY-MM-DD", true);
  return d.isValid() ? d.format(format) : "";
};

/** Format a stored *instant* for display in local time. DB instant columns
 *  (created_at/updated_at, command_log.ts, backup_last_at) are written with
 *  SQLite `datetime('now')` — a UTC value in a zone-less `YYYY-MM-DD HH:mm:ss`
 *  string. Parsing it naively treats it as local and mislabels it by the UTC
 *  offset, so we parse as UTC and convert. Blank/invalid → "". */
export const formatInstant = (
  utcInstant: string | null | undefined,
  format: string,
): string => {
  if (!utcInstant) return "";
  const d = dayjs.utc(utcInstant);
  return d.isValid() ? d.local().format(format) : "";
};

/** Format a full ISO-8601 timestamp (offset-carrying, e.g.
 *  `2026-07-09T14:32:05+10:00` — `transactions.captured_at`) as a local-time
 *  date + time in the user's date format. Unlike {@link formatInstant}, the
 *  value names its own zone, so a plain parse converts it correctly.
 *  Blank/invalid → "". */
export const formatTimestamp = (
  iso: string | null | undefined,
  dateFormat: string = DEFAULT_DATE_FORMAT,
): string => {
  if (!iso) return "";
  const d = dayjs(iso);
  return d.isValid() ? d.format(`${dateFormat} h:mm a`) : "";
};

/** Format a bank-sync run's filename timestamp ("YYYYMMDD-HHMMSS") for
 *  display. It's already server-local wall time (SQLite
 *  `strftime(…,'localtime')` baked into the log filename), so deliberately
 *  NOT {@link formatInstant} — that shifts UTC→local and would mislabel it.
 *  Unparseable → returned as-is. */
export const formatRunTimestamp = (ts: string): string => {
  const d = dayjs(ts, "YYYYMMDD-HHmmss", true);
  return d.isValid() ? d.format("D MMM YYYY, h:mm A") : ts;
};

/** The day/month/year ordering of a display format — drives lenient date
 *  *entry* parsing so what the user types matches what they see. */
export type DateOrder = "dmy" | "mdy" | "ymd";

export const orderFromFormat = (format: string): DateOrder => {
  const f = format.toUpperCase();
  const order = (["D", "M", "Y"] as const)
    .map((k) => ({ k, i: f.indexOf(k) }))
    .filter((p) => p.i >= 0)
    .sort((a, b) => a.i - b.i)
    .map((p) => p.k.toLowerCase())
    .join("");
  // Anything unrecognised falls back to day-first (the app default).
  return order === "mdy" || order === "ymd" ? order : "dmy";
};
