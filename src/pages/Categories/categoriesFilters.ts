import { useSearchParamString } from "../../utils/routing";

/** Query-string keys the categories filters read/write. Shared by the page and
 *  {@link CategoriesFilters}, so the filtering is route-derived, deep-linkable,
 *  survives reloads, and (via the app shell's per-section memory) is remembered
 *  when you navigate away and back. */
export const SEARCH_KEY = "q";
export const GROUP_KEY = "group";
export const KIND_KEY = "kind";

export const CATEGORY_FILTER_KEYS = [SEARCH_KEY, GROUP_KEY, KIND_KEY];

/** Sentinel `group` value selecting the ungrouped categories (those with no
 *  group), distinct from "" which means "any group". */
export const UNGROUPED = "none";

export type CategoriesFilter = {
  /** Case-insensitive substring matched against the category name. */
  search: string;
  /** "" = any group, {@link UNGROUPED} = ungrouped only, else a group id string. */
  group: string;
  /** "" = any kind, else a category kind ("income" / "expense"). */
  kind: string;
};

export const useCategoriesFilter = (): CategoriesFilter => ({
  search: useSearchParamString(SEARCH_KEY),
  group: useSearchParamString(GROUP_KEY),
  kind: useSearchParamString(KIND_KEY),
});

/** Whether any filter is narrowing the list — drives "no matches" messaging and
 *  whether empty groups are worth showing. */
export const isCategoriesFilterActive = (f: CategoriesFilter): boolean =>
  f.search.trim() !== "" || f.group !== "" || f.kind !== "";
