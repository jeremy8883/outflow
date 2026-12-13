import { useQuery } from "@tanstack/react-query";

import { useApiMutation } from "../hooks/useApiMutation";
import { invoke } from "./bridge";

/** Whether the ledger has changed since the last backup, and when it ran. */
export type BackupStatus = {
  changed: boolean;
  last_at: string | null;
};

/** Restore from a browser-uploaded .db (base64 in the body). Schema-validated. */
export const restoreFromUpload = (dataBase64: string) =>
  invoke<void>("restore_from_upload", { dataBase64 });

/** Snapshot file names in Dropbox, newest first ([] if Dropbox isn't set up). */
export const listDropboxBackups = () =>
  invoke<string[]>("list_dropbox_backups");

/** Download a Dropbox snapshot by name and restore it (schema-validated). */
export const restoreDropboxBackup = (name: string) =>
  invoke<void>("restore_dropbox_backup", { name });

/** Force a Dropbox backup now; resolves to the uploaded name, or null if the
 *  ledger hasn't changed since the last backup. */
export const dropboxBackupNow = () =>
  invoke<string | null>("dropbox_backup_now");

/** Pending-changes indicator for the Settings page. Refetched after every
 *  mutation (the blanket invalidate) and after a backup, so it stays live. */
export const useBackupStatus = () =>
  useQuery({
    queryKey: ["backup-status"],
    queryFn: () => invoke<BackupStatus>("backup_status"),
  });

/** Snapshots available in Dropbox. */
export const useDropboxBackups = () =>
  useQuery({
    queryKey: ["dropbox-backups"],
    queryFn: listDropboxBackups,
    meta: { errorMessage: "Couldn't list Dropbox backups" },
  });

/** Restore from an uploaded file; wipes the cache like any restore. */
export const useRestoreFromUpload = () =>
  useApiMutation((dataBase64: string) => restoreFromUpload(dataBase64), {
    onSuccess: (_r, _v, qc) => qc.clear(),
  });

/** Restore from a chosen Dropbox snapshot; wipes the cache like any restore. */
export const useRestoreDropboxBackup = () =>
  useApiMutation((name: string) => restoreDropboxBackup(name), {
    onSuccess: (_r, _v, qc) => qc.clear(),
  });

export const useDropboxBackupNow = () =>
  useApiMutation<void, string | null>(() => dropboxBackupNow());
