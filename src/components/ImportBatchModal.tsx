import {
  Alert,
  Badge,
  Box,
  Button,
  Center,
  Group,
  Loader,
  NavLink,
  ScrollArea,
  Stack,
  Text,
} from "@mantine/core";
import { notifications } from "@mantine/notifications";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";

import { useAccounts } from "../api/accounts";
import { useCommitImport, useImportBatches } from "../api/import";
import { ErrorScreen } from "./ErrorScreen";
import { FilePreviewPanel, type FileImportState } from "./FilePreviewPanel";
import { Modal } from "./Modal";
import {
  type AccountGuess,
  guessAccountForFilename,
} from "../utils/importFilenameMatch";

export type BatchFile = { id: string; filename: string; content: string };

type Props = {
  opened: boolean;
  onClose: () => void;
  onImported?: (batchId: number | null) => void;
  files: BatchFile[];
  /** Account to default unguessable files to (e.g. the drop zone that was hit). */
  fallbackAccountId?: number | null;
};

/** Is this file ready to commit (account chosen, parsed clean, rows selected)?
 *  A pending import is ready even with no rows selected: it's a 100% replace, so
 *  an empty file still does the job of clearing the account's existing pending
 *  rows. */
const isReady = (
  accountId: number | null,
  st: FileImportState | undefined,
): boolean =>
  accountId != null &&
  !!st &&
  !st.loading &&
  !st.hasErrors &&
  !st.loadError &&
  !!st.dateFormat &&
  (st.isPending || st.approvedLineNos.length > 0);

/**
 * Multi-file import. Drop a pile of statements and the modal maps each to an
 * account by matching its filename stem against past imports
 * ({@link guessAccountForFilename}), then lets you confirm/correct in a
 * master-detail view: a file list on the left, the selected file's full
 * preview on the right. "Import all" commits every ready file in one go.
 */
export const ImportBatchModal = ({
  opened,
  onClose,
  onImported,
  files,
  fallbackAccountId,
}: Props) => {
  // No `= []` default: an empty account list is indistinguishable from a read
  // that's still loading or failed, and the seeding effect below maps each file
  // to an account from this list — seed it from an empty array and *every* file
  // silently becomes "No account". So gate the modal body on both reads (below,
  // after all hooks) and read `.data` only once present.
  const accountsQuery = useAccounts();
  const batchesQuery = useImportBatches();
  const commit = useCommitImport();

  const [accountByFile, setAccountByFile] = useState<
    Record<string, number | null>
  >({});
  const [guesses, setGuesses] = useState<Record<string, AccountGuess | null>>(
    {},
  );
  const [fileStates, setFileStates] = useState<
    Record<string, FileImportState>
  >({});
  const [activeId, setActiveId] = useState<string | null>(null);
  const [importedIds, setImportedIds] = useState<Set<string>>(new Set());
  const [importing, setImporting] = useState(false);

  const filesKey = files.map((f) => f.id).join(",");
  const guessedKey = useRef<string | null>(null);

  // Seed each file's account from the filename→account guess once the accounts
  // and import history have loaded. Runs once per distinct file set so it never
  // clobbers a choice the user has since made.
  useEffect(() => {
    const accounts = accountsQuery.data;
    const batches = batchesQuery.data;
    if (!accounts || !batches) return;
    if (guessedKey.current === filesKey) return;
    guessedKey.current = filesKey;
    const validIds = new Set(accounts.map((a) => a.id));
    const history = [...batches.values()];
    const nextAccounts: Record<string, number | null> = {};
    const nextGuesses: Record<string, AccountGuess | null> = {};
    for (const f of files) {
      const g = guessAccountForFilename(f.filename, history, validIds);
      nextGuesses[f.id] = g;
      nextAccounts[f.id] = g?.accountId ?? fallbackAccountId ?? null;
    }
    setAccountByFile(nextAccounts);
    setGuesses(nextGuesses);
    setActiveId((cur) => cur ?? files[0]?.id ?? null);
  }, [
    filesKey,
    files,
    accountsQuery.data,
    batchesQuery.data,
    fallbackAccountId,
  ]);

  // Stable per-file reporter so each panel's effect doesn't re-fire every
  // render (an inline closure would change identity and loop).
  const reporters = useMemo(
    () =>
      Object.fromEntries(
        files.map((f) => [
          f.id,
          (s: FileImportState) =>
            setFileStates((prev) => ({ ...prev, [f.id]: s })),
        ]),
      ),
    [files],
  );

  const setAccount = useCallback((id: string, accountId: number) => {
    setAccountByFile((prev) => ({ ...prev, [id]: accountId }));
  }, []);

  const accountName = useCallback(
    (id: number | null) => {
      if (id == null) return null;
      return accountsQuery.data?.find((a) => a.id === id)?.name ?? null;
    },
    [accountsQuery.data],
  );

  const readyCount = files.filter(
    (f) => !importedIds.has(f.id) && isReady(accountByFile[f.id], fileStates[f.id]),
  ).length;

  // A row-level error in *any* file blocks the whole import: a parse/date error
  // means we'd otherwise drop rows silently and throw off balance grounding, so
  // the user fixes the file(s) and re-drops rather than importing a partial set.
  const erroredFiles = files.filter((f) => fileStates[f.id]?.hasErrors);
  const blocked = erroredFiles.length > 0;

  const handleImportAll = async () => {
    if (blocked) return;
    setImporting(true);
    const done = new Set(importedIds);
    let imported = 0;
    let duplicates = 0;
    let lastBatch: number | null = null;
    // Posted files first, pending files last (stable within each group). A
    // posted import matches its rows against the account's *current* pending
    // set to adopt their purchase dates; a pending import replaces that set
    // wholesale. Run the other way round, the replace would wipe the old
    // pending rows before the posted file could match them.
    const ordered = [...files].sort(
      (a, b) =>
        Number(fileStates[a.id]?.isPending ?? false) -
        Number(fileStates[b.id]?.isPending ?? false),
    );
    for (const f of ordered) {
      if (done.has(f.id)) continue;
      const accountId = accountByFile[f.id];
      const st = fileStates[f.id];
      if (!isReady(accountId, st)) continue;
      try {
        const result = await commit.mutateAsync({
          accountId: accountId as number,
          filename: f.filename,
          content: f.content,
          dateFormat: st!.dateFormat as string,
          approvedLineNos: st!.approvedLineNos,
          liabilityBalance: st!.liabilityBalance,
          isPending: st!.isPending,
          formatType: st!.formatType,
        });
        imported += result.imported_count;
        duplicates += result.duplicate_count;
        if (result.batch_id != null) lastBatch = result.batch_id;
        done.add(f.id);
      } catch (e) {
        notifications.show({
          color: "red",
          title: `Couldn't import ${f.filename}`,
          message: String(e),
        });
      }
    }
    setImportedIds(done);
    setImporting(false);
    onImported?.(lastBatch);

    const remaining = files.filter((f) => !done.has(f.id)).length;
    notifications.show({
      color: "green",
      title: "Import complete",
      message:
        `Imported ${imported} transaction(s)` +
        (duplicates ? `, skipped ${duplicates} duplicate(s)` : "") +
        (remaining ? `. ${remaining} file(s) still need attention.` : "."),
    });
    if (remaining === 0) onClose();
  };

  // The modal can't seed accounts (or render its pickers) without both reads.
  // Blocking the whole body is fine here — it's a modal. isLoadingError, not
  // isError: a failed *background* refetch keeps cached data and toasts instead
  // (see main.tsx's QueryCache.onError); only a cold failure reaches this.
  if (accountsQuery.isLoadingError || batchesQuery.isLoadingError) {
    return (
      <Modal opened={opened} onClose={onClose} title="Import">
        <ErrorScreen
          error={accountsQuery.error ?? batchesQuery.error}
          title="Couldn't load your accounts"
          onRetry={() => {
            void accountsQuery.refetch();
            void batchesQuery.refetch();
          }}
        />
      </Modal>
    );
  }
  // Don't seed from an empty list before the reads resolve — show a loader.
  if (!accountsQuery.data || !batchesQuery.data) {
    return (
      <Modal opened={opened} onClose={onClose} title="Import">
        <Center py="xl">
          <Loader />
        </Center>
      </Modal>
    );
  }
  // Both reads are proven present now — read `.data` directly, no `[]` fallback.
  const accounts = accountsQuery.data;

  // A single dropped file needs no file list — just the preview + its account
  // picker. The list earns its keep only when mapping several files at once.
  const single = files.length === 1;

  return (
    <Modal
      opened={opened}
      onClose={onClose}
      title={single ? `Import ${files[0]?.filename ?? "file"}` : `Import ${files.length} files`}
      onAccept={() => {
        if (readyCount > 0 && !importing && !blocked) void handleImportAll();
      }}
    >
      <Group align="flex-start" gap="md" wrap="nowrap">
        {!single && (
          <ScrollArea.Autosize mah={460} style={{ width: 260, flexShrink: 0 }}>
            <Stack gap={4}>
              {files.map((f) => (
                <FileListItem
                  key={f.id}
                  filename={f.filename}
                  active={f.id === activeId}
                  imported={importedIds.has(f.id)}
                  accountName={accountName(accountByFile[f.id])}
                  guess={guesses[f.id]}
                  chosenAccountId={accountByFile[f.id] ?? null}
                  state={fileStates[f.id]}
                  onClick={() => setActiveId(f.id)}
                />
              ))}
            </Stack>
          </ScrollArea.Autosize>
        )}

        <Box style={{ flex: 1, minWidth: 0 }}>
          {/* Every panel stays mounted so previews load for the list badges and
              per-file selection survives switching files, but only the active
              one renders its table (the rest return null). */}
          {files.map((f) => (
            <FilePreviewPanel
              key={f.id}
              active={f.id === activeId}
              filename={f.filename}
              content={f.content}
              accountId={accountByFile[f.id] ?? null}
              accounts={accounts}
              onAccountChange={(accountId) => setAccount(f.id, accountId)}
              onStateChange={reporters[f.id]}
            />
          ))}
        </Box>
      </Group>

      {blocked && (
        <Alert color="red" title="Fix errors before importing" mt="md">
          {erroredFiles.length === 1
            ? `"${erroredFiles[0].filename}" has rows that couldn't be parsed.`
            : `${erroredFiles.length} files have rows that couldn't be parsed.`}{" "}
          Importing is blocked until every file is clean — fix or remove the bad
          rows and drop the file(s) again.
        </Alert>
      )}

      <Group justify="flex-end" mt="md">
        <Button variant="default" onClick={onClose}>
          {single ? "Cancel" : "Close"}
        </Button>
        <Button
          onClick={handleImportAll}
          loading={importing}
          disabled={readyCount === 0 || importing || blocked}
        >
          {single ? "Import" : `Import all ready${readyCount > 0 ? ` (${readyCount})` : ""}`}
        </Button>
      </Group>
    </Modal>
  );
};

const FileListItem = ({
  filename,
  active,
  imported,
  accountName,
  guess,
  chosenAccountId,
  state,
  onClick,
}: {
  filename: string;
  active: boolean;
  imported: boolean;
  accountName: string | null;
  guess: AccountGuess | null;
  chosenAccountId: number | null;
  state: FileImportState | undefined;
  onClick: () => void;
}) => {
  const statusBadge = () => {
    if (imported)
      return (
        <Badge size="sm" color="teal" variant="light">
          imported
        </Badge>
      );
    if (chosenAccountId == null)
      return (
        <Badge size="sm" color="yellow" variant="light">
          choose
        </Badge>
      );
    if (!state || state.loading) return <Loader size="xs" />;
    if (state.loadError || state.hasErrors)
      return (
        <Badge size="sm" color="red" variant="light">
          {state.hasErrors ? `${state.errorCount} err` : "error"}
        </Badge>
      );
    return (
      <Badge size="sm" color="green" variant="light">
        {state.newCount} new
      </Badge>
    );
  };

  // Flag a low-confidence (fuzzy) guess that the user hasn't overridden, so a
  // shaky match invites a second look rather than passing as confirmed.
  const isUnconfirmedGuess =
    !imported &&
    guess?.confidence === "low" &&
    chosenAccountId === guess.accountId;

  return (
    <NavLink
      active={active}
      onClick={onClick}
      label={
        <Text size="sm" truncate>
          {filename}
        </Text>
      }
      description={
        accountName ? (
          <Text size="xs" c={isUnconfirmedGuess ? "yellow" : "dimmed"} truncate>
            {accountName}
            {isUnconfirmedGuess ? " · guess?" : ""}
          </Text>
        ) : (
          <Text size="xs" c="dimmed">
            No account
          </Text>
        )
      }
      rightSection={statusBadge()}
    />
  );
};
