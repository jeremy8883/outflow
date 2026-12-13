import { invoke } from "./bridge";
import { useQuery } from "@tanstack/react-query";

import { useApiMutation } from "../hooks/useApiMutation";
import type { ImportBatch, ImportPreview, ImportResult } from "../types";

const IMPORT_BATCHES_QUERY_KEY = ["importBatches"] as const;

// Every import batch, keyed by id for O(1) lookup from a transaction's
// import_batch_id. Any mutation invalidates the cache (see useApiMutation), so
// this refetches after a new import or an undo/redo.
export const useImportBatches = () =>
  useQuery({
    queryKey: IMPORT_BATCHES_QUERY_KEY,
    queryFn: async () => {
      const batches = await invoke<ImportBatch[]>("list_import_batches");
      return new Map(batches.map((b) => [b.id, b]));
    },
    meta: { errorMessage: "Couldn't get the latest imports" },
  });

// Read-only classification of a dropped file. Not a mutation, so it is called
// directly (no cache invalidation). `dateFormat` omitted ⇒ backend auto-detects.
export const previewImport = (args: {
  accountId: number;
  filename: string;
  content: string;
  dateFormat?: string | null;
  /** null/undefined ⇒ backend auto-detects the balance convention. */
  liabilityBalance?: boolean | null;
  /** Import as pending: replaces all of the account's existing pending rows. */
  isPending?: boolean;
  /** Named layout; omitted/"bank" ⇒ CSV/QIF by extension (see IMPORT_FORMATS). */
  formatType?: string | null;
}) =>
  invoke<ImportPreview>("preview_import", {
    accountId: args.accountId,
    filename: args.filename,
    content: args.content,
    dateFormat: args.dateFormat ?? null,
    liabilityBalance: args.liabilityBalance ?? null,
    isPending: args.isPending ?? false,
    formatType: args.formatType ?? null,
  });

// The actual import. Flows through useApiMutation so a successful import
// invalidates the query cache (transactions list + undo status refresh).
export const useCommitImport = () =>
  useApiMutation(
    (args: {
      accountId: number;
      filename: string;
      content: string;
      dateFormat: string;
      approvedLineNos?: number[] | null;
      /** The convention the user confirmed in the preview; locked in at commit. */
      liabilityBalance?: boolean | null;
      /** Import as pending: replaces all of the account's existing pending rows. */
      isPending?: boolean;
      /** Named layout; omitted/"bank" ⇒ CSV/QIF by extension (see IMPORT_FORMATS). */
      formatType?: string | null;
    }) =>
      invoke<ImportResult>("commit_import", {
        accountId: args.accountId,
        filename: args.filename,
        content: args.content,
        dateFormat: args.dateFormat,
        approvedLineNos: args.approvedLineNos ?? null,
        liabilityBalance: args.liabilityBalance ?? null,
        isPending: args.isPending ?? false,
        formatType: args.formatType ?? null,
      }),
  );
