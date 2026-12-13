import { invoke } from "./bridge";
import { useQuery } from "@tanstack/react-query";

import { useApiMutation } from "../hooks/useApiMutation";
import type { Rule, RuleChange, RuleFields } from "../types";

const RULES_QUERY_KEY = ["rules"] as const;

/** When applying on save: `false` = uncategorised only, `true` = overwrite all,
 *  `null`/omitted = don't apply. */
type ApplyArg = boolean | null;

export const useRules = () =>
  useQuery({
    queryKey: RULES_QUERY_KEY,
    queryFn: () => invoke<Rule[]>("list_rules"),
    meta: { errorMessage: "Couldn't get the latest rules" },
  });

export const useCreateRule = () =>
  useApiMutation(
    ({
      fields,
      applyToExisting = null,
    }: {
      fields: RuleFields;
      applyToExisting?: ApplyArg;
    }) => invoke<Rule>("create_rule", { fields, applyToExisting }),
  );

export const useUpdateRule = () =>
  useApiMutation(
    ({
      id,
      fields,
      applyToExisting = null,
    }: {
      id: number;
      fields: RuleFields;
      applyToExisting?: ApplyArg;
    }) => invoke<Rule>("update_rule", { id, fields, applyToExisting }),
  );

export const useDeleteRule = () =>
  useApiMutation((id: number) => invoke<void>("delete_rule", { id }));

/** Persist a new evaluation order. `orderedIds` lists every rule id once. */
export const useReorderRules = () =>
  useApiMutation((orderedIds: number[]) =>
    invoke<void>("reorder_rules", { orderedIds }),
  );

/** Run all rules over existing transactions; resolves to the number changed. */
export const useApplyRules = () =>
  useApiMutation((overwriteAll: boolean) =>
    invoke<number>("apply_rules", { overwriteAll }),
  );

/** Read-only preview of what "apply all rules" would change. */
export const previewApplyRules = (overwriteAll: boolean) =>
  invoke<RuleChange[]>("preview_apply_rules", { overwriteAll });

/** Read-only preview of what a single (possibly unsaved) rule would change. */
export const previewRuleChanges = (fields: RuleFields, overwriteAll: boolean) =>
  invoke<RuleChange[]>("preview_rule_changes", { fields, overwriteAll });
