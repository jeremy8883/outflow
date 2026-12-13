import { invoke } from "./bridge";
import { useQuery } from "@tanstack/react-query";

import type {
  ClaudeStatus,
  FlatSuggestion,
  GenerationPreview,
} from "../types";

/** Args shared by the preview and generate commands (camelCase on the wire; the
 *  server's args structs map them to the snake_case Rust params). */
export type GenerateArgs = {
  accountId: number | null;
  from: string | null;
  to: string | null;
  search: string | null;
  uncategorizedOnly: boolean;
};

const CLAUDE_STATUS_KEY = ["claude-status"] as const;

/** Whether AI features are usable — i.e. an Anthropic API key is configured.
 *  (The `installed` field of the result now means "key present".) Cheap;
 *  re-checked on demand. */
export const useClaudeStatus = () =>
  useQuery({
    queryKey: CLAUDE_STATUS_KEY,
    queryFn: () => invoke<ClaudeStatus>("check_claude_status"),
  });

/** How many transactions a run would process, plus a small sample. Read-only. */
export const previewRuleGeneration = (args: GenerateArgs) =>
  invoke<GenerationPreview>("preview_rule_generation", args);

/** Ask the AI for categorisation rules over a filtered set of transactions.
 *  Read-only on the backend — accepting suggestions creates the rules.
 *  `minMatches` drops one-off suggestions: a rule is kept only when it matches
 *  at least that many of the analysed transactions. */
export const generateRuleSuggestions = (
  args: GenerateArgs & { minMatches: number },
) => invoke<FlatSuggestion[]>("generate_rule_suggestions", args);

// Generic settings (non-undoable config) ------------------------------------

export const getSetting = (key: string) =>
  invoke<string | null>("get_setting", { key });

export const setSetting = (key: string, value: string | null) =>
  invoke<void>("set_setting", { key, value });
