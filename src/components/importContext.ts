import { createContext, useContext } from "react";

import type { Account } from "../types";

export type ImportContextValue = {
  /** Open the browser file picker, then the import modal. `fallbackAccount` seeds unguessable files; null on the all-accounts
   *  view, where the account must be chosen in the modal. */
  openImportDialog: (fallbackAccount: Account | null) => void;
  /** Register a DOM element as a drop target; returns an unregister function.
   *  Drops are read as browser File objects by the provider's window listeners. */
  registerDropZone: (el: HTMLElement) => () => void;
  /** The drop target currently under a dragged file, for highlighting. */
  hoveredZone: HTMLElement | null;
  /** True while a file is being dragged anywhere over the window. */
  dragging: boolean;
  /** Batch id of the most recent import, briefly set so the ledger can flash
   *  the just-added rows green; clears itself after the fade. */
  recentImportBatchId: number | null;
  /** Called by the import flow on a successful commit to trigger that flash. */
  notifyImported: (batchId: number | null) => void;
};

export const ImportContext = createContext<ImportContextValue | null>(null);

export const useImport = () => {
  const ctx = useContext(ImportContext);
  if (!ctx) throw new Error("useImport must be used within an ImportProvider");
  return ctx;
};
