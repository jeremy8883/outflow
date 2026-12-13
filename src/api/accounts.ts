import { invoke } from "./bridge";
import { useQuery } from "@tanstack/react-query";

import { useApiMutation } from "../hooks/useApiMutation";
import type { Account, AccountFields } from "../types";

const ACCOUNTS_QUERY_KEY = ["accounts"] as const;

export const useAccounts = () =>
  useQuery({
    queryKey: ACCOUNTS_QUERY_KEY,
    queryFn: () => invoke<Account[]>("list_accounts"),
    meta: { errorMessage: "Couldn't get the latest accounts" },
  });

export const useCreateAccount = () =>
  useApiMutation((fields: AccountFields) =>
    invoke<Account>("create_account", { fields }),
  );

export const useUpdateAccount = () =>
  useApiMutation(({ id, fields }: { id: number; fields: AccountFields }) =>
    invoke<Account>("update_account", { id, fields }),
  );

export const useDeleteAccount = () =>
  useApiMutation((id: number) => invoke<void>("delete_account", { id }));
