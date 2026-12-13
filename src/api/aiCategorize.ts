import { invoke } from "./bridge";

import { useApiMutation } from "../hooks/useApiMutation";
import type { CategorySuggestion } from "../types";

/** Claude model aliases the CLI accepts, fastest → most accurate. */
export type ClaudeModel = "haiku" | "sonnet" | "opus";

/** Options for the model selector in the categorise modal. */
export const CLAUDE_MODELS = [
  { value: "haiku", label: "Haiku (fastest)" },
  { value: "sonnet", label: "Sonnet (balanced)" },
  { value: "opus", label: "Opus (most accurate)" },
] satisfies { value: ClaudeModel; label: string }[];

export const DEFAULT_CLAUDE_MODEL: ClaudeModel = "haiku";

/** Args for the AI categorisation run (camelCase → mapped to snake_case Rust
 *  params). Operates on an explicit set of transaction ids — the rows the user
 *  checked in the grid — so there's no filter or uncategorised-only flag; every
 *  selected row is categorised. `context` is optional reference text (e.g. a
 *  pasted statement) the model uses to decode cryptic descriptions. */
export type SuggestArgs = {
  transactionIds: number[];
  context: string | null;
  model: ClaudeModel;
  /** When true, send each transaction to the model individually (full
   *  description + date + amount) instead of collapsing by merchant — needed
   *  when one merchant string (e.g. PayPal) hides many real merchants. */
  matchIndividually: boolean;
  /** When true, also ask the model to suggest a note for each line (opt-in;
   *  rarely needed). */
  updateNotes: boolean;
  /** Free-text instructions telling the model how to fill the notes field (e.g.
   *  "match each row to my expense report and use its file name"). Only used when
   *  `updateNotes` is true. */
  notesInstructions: string | null;
};

/** Ask the AI to categorise a specific set of transactions (the checked rows).
 *  Read-only on the backend — applying the accepted suggestions is a separate
 *  command. */
export const suggestCategories = (args: SuggestArgs) =>
  invoke<CategorySuggestion[]>("suggest_categories", args);

/** One transaction → category assignment, mirroring the Rust `CategoryAssignment`. */
export type CategoryAssignment = {
  transaction_id: number;
  category_id: number;
  /** Optional note to set alongside the category. Omit (or null) to leave the
   *  existing note untouched. Sent only when the run had notes enabled. */
  notes?: string | null;
};

/** Apply accepted assignments as one undoable command. Returns the count changed. */
export const useCategorizeTransactions = () =>
  useApiMutation((assignments: CategoryAssignment[]) =>
    invoke<number>("categorize_transactions", { assignments }),
  );
