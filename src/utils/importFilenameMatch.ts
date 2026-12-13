import type { ImportBatch } from "../types";

/**
 * Filename-based account guessing for multi-file imports.
 *
 * Bank exports are named with a stable stem plus a volatile date range, e.g.
 * `"Acme Platinum - 2025-10-10 to 2025-12-31.qif"`. The stem
 * (`"acme platinum"`) is what stays constant across monthly downloads, so
 * we normalise a filename down to that stem and then ask: which account did a
 * file with this stem go to last time? The training data is just the
 * `import_batches` history (`filename` + `account_id`) — every committed import
 * teaches the matcher for free, so the first import of a file is a manual pick
 * and every one after is pre-filled.
 */

/** Range connector words that sit between two dates; pure noise in a stem. */
const RANGE_WORDS = new Set(["to", "through", "thru", "till", "until"]);

const DATE_PATTERNS: RegExp[] = [
  // ISO-ish: 2025-10-10, 2025/10/10, 2025.10.10, 2025_10_10
  /\b\d{4}[-/._]\d{1,2}[-/._]\d{1,2}\b/g,
  // DMY / MDY: 10-10-2025, 1/2/25, 31.12.2025
  /\b\d{1,2}[-/._]\d{1,2}[-/._]\d{2,4}\b/g,
  // Compact: 20251010, 251010
  /\b\d{6,8}\b/g,
  // Month name + year: oct 2025, october2025, jan-2025
  /\b(?:jan|feb|mar|apr|may|jun|jul|aug|sep|oct|nov|dec)[a-z]*[-_ ]?\d{2,4}\b/g,
];

/**
 * Reduce a bank-export filename to a stable, comparable stem: strip the
 * extension and any date-shaped tokens, drop range connector words and bare
 * numbers (statement sequence ids etc.), then lower-case and collapse runs of
 * non-alphanumerics to single spaces.
 */
export const normalizeImportFilename = (filename: string): string => {
  let s = filename.toLowerCase();
  // Drop a trailing .csv / .qif extension (only those we import).
  s = s.replace(/\.(csv|qif)$/i, "");
  for (const re of DATE_PATTERNS) s = s.replace(re, " ");
  // Split on any non-alphanumeric run, then drop noise tokens.
  const tokens = s
    .split(/[^a-z0-9]+/i)
    .filter(Boolean)
    .filter((t) => !RANGE_WORDS.has(t))
    // Bare numeric tokens are statement/date leftovers, never part of the name.
    .filter((t) => !/^\d+$/.test(t));
  return tokens.join(" ");
};

export type AccountGuess = {
  accountId: number;
  /** "high" = an exact stem match; "low" = a fuzzy token-overlap match. */
  confidence: "high" | "low";
};

const tokenSet = (stem: string): Set<string> =>
  new Set(stem.split(" ").filter(Boolean));

/** Jaccard overlap of two token sets, in [0, 1]. */
const jaccard = (a: Set<string>, b: Set<string>): number => {
  if (a.size === 0 || b.size === 0) return 0;
  let inter = 0;
  for (const t of a) if (b.has(t)) inter += 1;
  return inter / (a.size + b.size - inter);
};

/** Minimum token overlap for a non-exact match to count as a guess. */
const FUZZY_THRESHOLD = 0.5;

/**
 * Guess which account a freshly-dropped file belongs to from past import
 * history. Prefers an exact stem match (most-recent batch wins, so a later
 * account rename supersedes an earlier one); falls back to the best fuzzy
 * token-overlap match above {@link FUZZY_THRESHOLD}. Returns null when nothing
 * is close enough — the caller then leaves the file unmapped for a manual pick.
 *
 * `validAccountIds`, when given, restricts guesses to currently-existing
 * accounts so a deleted account is never suggested.
 */
export const guessAccountForFilename = (
  filename: string,
  batches: ImportBatch[],
  validAccountIds?: Set<number>,
): AccountGuess | null => {
  const stem = normalizeImportFilename(filename);
  if (!stem) return null;
  const stemTokens = tokenSet(stem);

  const usable = validAccountIds
    ? batches.filter((b) => validAccountIds.has(b.account_id))
    : batches;

  let exact: ImportBatch | null = null;
  let fuzzyBatch: ImportBatch | null = null;
  let fuzzyScore = 0;

  for (const b of usable) {
    const bStem = normalizeImportFilename(b.filename);
    if (!bStem) continue;
    if (bStem === stem) {
      // Keep the most recent exact match (created_at is ISO, so string compare).
      if (!exact || b.created_at > exact.created_at) exact = b;
      continue;
    }
    const score = jaccard(stemTokens, tokenSet(bStem));
    if (
      score > fuzzyScore ||
      (score === fuzzyScore &&
        fuzzyBatch &&
        b.created_at > fuzzyBatch.created_at)
    ) {
      fuzzyScore = score;
      fuzzyBatch = b;
    }
  }

  if (exact) return { accountId: exact.account_id, confidence: "high" };
  if (fuzzyBatch && fuzzyScore >= FUZZY_THRESHOLD) {
    return { accountId: fuzzyBatch.account_id, confidence: "low" };
  }
  return null;
};
