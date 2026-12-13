import { invoke } from "./bridge";
import { useQuery } from "@tanstack/react-query";

import { useApiMutation } from "../hooks/useApiMutation";
import type { Category, CategoryFields } from "../types";

const CATEGORIES_QUERY_KEY = ["categories"] as const;

export const useCategories = () =>
  useQuery({
    queryKey: CATEGORIES_QUERY_KEY,
    queryFn: () => invoke<Category[]>("list_categories"),
    meta: { errorMessage: "Couldn't get the latest categories" },
  });

export const useCreateCategory = () =>
  useApiMutation(
    (fields: CategoryFields) => invoke<Category>("create_category", { fields }),
    {
      // Creating a category only adds a category row (and shifts undo state) — it
      // never touches transactions/accounts/balances. The blanket invalidate
      // would refetch the whole transactions list, and creating a category
      // inline from the grid (the "+ Create" option in a category cell) would
      // then yank the page out from under any in-progress row edits. Invalidate
      // just the categories list and the undo status instead.
      onSuccess: (_result, _fields, queryClient) => {
        void queryClient.invalidateQueries({ queryKey: CATEGORIES_QUERY_KEY });
        void queryClient.invalidateQueries({ queryKey: ["undo-status"] });
      },
    },
  );

export const useUpdateCategory = () =>
  useApiMutation(({ id, fields }: { id: number; fields: CategoryFields }) =>
    invoke<Category>("update_category", { id, fields }),
  );

export const useDeleteCategory = () =>
  useApiMutation((id: number) => invoke<void>("delete_category", { id }));
