import { useQuery } from "@tanstack/react-query";

import { invoke } from "./bridge";

/** One stored daily rate (mirrors `exchange_rates::ExchangeRate`). */
export type ExchangeRate = {
  base_currency: string;
  quote_currency: string;
  date: string;
  rate: number;
};

export type SyncRatesResult = {
  quote_currency: string;
  /** The most recent stored rate per held crypto currency. */
  latest: ExchangeRate[];
  /** False when everything was already fresh (no HTTP performed). */
  synced: boolean;
};

/**
 * Trigger a CoinGecko rate sync and read back the latest stored rates. The
 * backend skips HTTP entirely when today's rates are already stored, so a
 * refetch (including the blanket post-mutation invalidation) is just a few
 * SELECTs. NEVER on the accounts/transactions path — callers gate `enabled`
 * on accounts having loaded with at least one crypto account, so the ledger
 * renders whether or not this ever resolves.
 */
export const useExchangeRates = (enabled: boolean) =>
  useQuery({
    queryKey: ["exchangeRates"],
    queryFn: () => invoke<SyncRatesResult>("sync_exchange_rates"),
    enabled,
    meta: { errorMessage: "Couldn't update crypto exchange rates" },
  });
