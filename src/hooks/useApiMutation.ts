import {
  useMutation,
  useQueryClient,
  type QueryClient,
} from "@tanstack/react-query";

// Most backend mutations flow through apply_in_tx, which can shift undo state
// and FK-cascade across entities — so by default a successful mutation
// invalidates the whole query cache. Cheaper to refetch than to track precise
// dependencies.
//
// Hot-path mutations (e.g. editing a transaction cell, which the user does
// constantly over a long ledger) can opt out by passing an `onSuccess` that
// surgically updates just the affected queries instead of refetching
// everything. When provided, it runs *instead of* the blanket invalidate, so
// it owns deciding what to update/invalidate.
type ApiMutationOptions<TArgs, TResult> = {
  onSuccess?: (
    result: TResult,
    args: TArgs,
    queryClient: QueryClient,
  ) => void | Promise<void>;
};

export const useApiMutation = <TArgs, TResult>(
  mutationFn: (args: TArgs) => Promise<TResult>,
  options?: ApiMutationOptions<TArgs, TResult>,
) => {
  const qc = useQueryClient();
  const custom = options?.onSuccess;
  return useMutation<TResult, unknown, TArgs>({
    mutationFn,
    onSuccess: custom
      ? (result, args) => custom(result, args, qc)
      : () => qc.invalidateQueries(),
  });
};
