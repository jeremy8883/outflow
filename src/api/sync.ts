import { useQuery } from "@tanstack/react-query";

import { useApiMutation } from "../hooks/useApiMutation";
import {
  showErrorNotification,
  showSuccessNotification,
} from "../utils/notifications";
import { invoke } from "./bridge";

/** Whether a sync script/schedule is configured (env vars on the server) and
 *  whether a run is in flight right now. */
export type SyncStatus = {
  configured: boolean;
  script: string | null;
  schedule: string | null;
  running: boolean;
};

export type SyncRunStatus = "running" | "ok" | "failed";

/** One sync run, derived from its log file (mirrors `sync_runs::SyncRun`). */
export type SyncRun = {
  /** The log filename — the key `get_sync_log` takes. */
  name: string;
  /** "YYYYMMDD-HHMMSS", server-local time. See {@link formatRunTimestamp}. */
  timestamp: string;
  status: SyncRunStatus;
};

/** Start a sync now. Rejects when none is configured or one is running. */
export const runSync = () => invoke<void>("run_sync");

/** The plain-text log of one run. */
export const getSyncLog = (name: string) =>
  invoke<string>("get_sync_log", { name });

/** While a run is in flight the status/list/log queries poll at this rate, so
 *  the section (and an open log modal) live-updates until it finishes. */
const RUNNING_POLL_MS = 2000;

export const useSyncStatus = () =>
  useQuery({
    queryKey: ["sync-status"],
    queryFn: () => invoke<SyncStatus>("sync_status"),
    refetchInterval: (query) =>
      query.state.data?.running ? RUNNING_POLL_MS : false,
    meta: { errorMessage: "Couldn't get the bank-sync status" },
  });

export const useSyncRuns = (enabled: boolean) =>
  useQuery({
    queryKey: ["sync-runs"],
    queryFn: () => invoke<SyncRun[]>("list_sync_runs"),
    enabled,
    refetchInterval: (query) =>
      query.state.data?.some((r) => r.status === "running")
        ? RUNNING_POLL_MS
        : false,
    meta: { errorMessage: "Couldn't list sync runs" },
  });

/** The log text for `name` (null = nothing open, query off). `live` keeps it
 *  polling — pass true while the run is still running. */
export const useSyncLog = (name: string | null, live: boolean) =>
  useQuery({
    queryKey: ["sync-log", name],
    queryFn: () => getSyncLog(name as string),
    enabled: name !== null,
    refetchInterval: live ? RUNNING_POLL_MS : false,
    meta: { errorMessage: "Couldn't load the sync log" },
  });

/** Fire-and-forget start; the blanket invalidate refetches sync-status, whose
 *  `running: true` then kicks off the polling above. */
export const useRunSync = () => useApiMutation<void, void>(() => runSync());

/** `useRunSync` plus the standard toasts — the one manual-trigger behaviour,
 *  shared by the Settings section and the nav overflow-menu shortcut. */
export const useStartSync = () => {
  const runSyncMutation = useRunSync();
  const startSync = async () => {
    try {
      await runSyncMutation.mutateAsync();
      showSuccessNotification("Sync started", "Bank sync");
    } catch (e) {
      showErrorNotification(String(e), "Couldn't start the sync");
    }
  };
  return { startSync, isPending: runSyncMutation.isPending };
};
