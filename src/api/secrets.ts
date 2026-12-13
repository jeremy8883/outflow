import { useQuery } from "@tanstack/react-query";

import { useApiMutation } from "../hooks/useApiMutation";
import { invoke } from "./bridge";

/** Masked secrets status (mirrors `secrets::SecretsStatus`). Never carries the
 *  secret values themselves — they live in a file beside the DB, not the DB. */
export type SecretsStatus = {
  anthropic_set: boolean;
  coingecko_set: boolean;
  dropbox_configured: boolean;
  dropbox_folder: string | null;
};

const SECRETS_STATUS_KEY = ["secrets-status"] as const;

export const useSecretsStatus = () =>
  useQuery({
    queryKey: SECRETS_STATUS_KEY,
    queryFn: () => invoke<SecretsStatus>("secrets_status"),
    meta: { errorMessage: "Couldn't load secrets status" },
  });

export const useSetAnthropicKey = () =>
  useApiMutation((key: string) => invoke<void>("set_anthropic_key", { key }));

export const useClearAnthropicKey = () =>
  useApiMutation<void, void>(() => invoke<void>("clear_anthropic_key"));

export const useSetCoingeckoKey = () =>
  useApiMutation((key: string) => invoke<void>("set_coingecko_key", { key }));

export const useClearCoingeckoKey = () =>
  useApiMutation<void, void>(() => invoke<void>("clear_coingecko_key"));

export type DropboxCreds = {
  appKey: string;
  appSecret: string;
  refreshToken: string;
  folder: string | null;
};

export const useSetDropbox = () =>
  useApiMutation((creds: DropboxCreds) => invoke<void>("set_dropbox", creds));

export const useClearDropbox = () =>
  useApiMutation<void, void>(() => invoke<void>("clear_dropbox"));
