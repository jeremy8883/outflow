import { invoke } from "./bridge";

import { useApiMutation } from "../hooks/useApiMutation";

export type WalletSyncResult = {
  imported_count: number;
  skipped_existing: number;
  /** The wallet has more history than one sync fetches (1,000+ transactions). */
  truncated: boolean;
};

// Fetches the account's confirmed on-chain history from the block explorer and
// inserts what's new as one undoable command (BTC accounts with a wallet
// address only). Idempotent: already-synced transactions are skipped by txid.
export const useSyncWalletTransactions = () =>
  useApiMutation((accountId: number) =>
    invoke<WalletSyncResult>("sync_wallet_transactions", { accountId }),
  );
