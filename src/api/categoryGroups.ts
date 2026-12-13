import { invoke } from "./bridge";
import { useQuery } from "@tanstack/react-query";

import { useApiMutation } from "../hooks/useApiMutation";
import type { CategoryGroup, CategoryGroupFields } from "../types";

const CATEGORY_GROUPS_QUERY_KEY = ["category_groups"] as const;

export const useCategoryGroups = () =>
  useQuery({
    queryKey: CATEGORY_GROUPS_QUERY_KEY,
    queryFn: () => invoke<CategoryGroup[]>("list_category_groups"),
    meta: { errorMessage: "Couldn't get the latest category groups" },
  });

export const useCreateCategoryGroup = () =>
  useApiMutation((fields: CategoryGroupFields) =>
    invoke<CategoryGroup>("create_category_group", { fields }),
  );

export const useUpdateCategoryGroup = () =>
  useApiMutation(
    ({ id, fields }: { id: number; fields: CategoryGroupFields }) =>
      invoke<CategoryGroup>("update_category_group", { id, fields }),
  );

export const useDeleteCategoryGroup = () =>
  useApiMutation((id: number) =>
    invoke<void>("delete_category_group", { id }),
  );
