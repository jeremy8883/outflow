import {
  type ReactNode,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { useSearchParams } from "react-router";

import { ACCOUNT_KEY } from "../pages/Transactions/transactionsFilters";
import type { Account } from "../types";
import { ImportBatchModal, type BatchFile } from "./ImportBatchModal";
import { ImportContext, type ImportContextValue } from "./importContext";

type PendingBatch = { files: BatchFile[]; fallbackAccountId: number | null };

const hasImportExtension = (name: string) => {
  const lower = name.toLowerCase();
  return lower.endsWith(".csv") || lower.endsWith(".qif");
};

// Read picked/dropped File objects into the modal's BatchFile shape. The import
// backend takes file *content*, so the browser never needs filesystem paths.
const readBatchFiles = (files: File[]): Promise<BatchFile[]> =>
  Promise.all(
    files.map(
      async (f): Promise<BatchFile> => ({
        id: f.name,
        filename: f.name,
        content: await f.text(),
      }),
    ),
  );

export const ImportProvider = ({ children }: { children: ReactNode }) => {
  const [pendingBatch, setPendingBatch] = useState<PendingBatch | null>(null);
  const [hoveredZone, setHoveredZone] = useState<HTMLElement | null>(null);
  const [dragging, setDragging] = useState(false);
  const [recentImportBatchId, setRecentImportBatchId] = useState<number | null>(
    null,
  );

  // Flag the freshly-imported batch so the ledger can flash its rows green,
  // then clear it once the fade has run. The guard keeps a later import from
  // having its highlight cancelled by an earlier timer.
  const notifyImported = useCallback((batchId: number | null) => {
    if (batchId == null) return;
    setRecentImportBatchId(batchId);
    window.setTimeout(() => {
      setRecentImportBatchId((cur) => (cur === batchId ? null : cur));
    }, 2000);
  }, []);

  const zonesRef = useRef(new Set<HTMLElement>());

  // Browser drag-drop fallback account: the account currently being viewed
  // (?account=), read at drop time so navigation doesn't re-bind listeners.
  const [searchParams] = useSearchParams();
  const accountRaw = searchParams.get(ACCOUNT_KEY);
  const fallbackAccountId =
    accountRaw && Number.isFinite(Number(accountRaw)) ? Number(accountRaw) : null;
  const fallbackRef = useRef(fallbackAccountId);
  useEffect(() => {
    fallbackRef.current = fallbackAccountId;
  });

  const registerDropZone = useCallback(
    (el: HTMLElement) => {
      zonesRef.current.add(el);
      return () => {
        zonesRef.current.delete(el);
      };
    },
    [],
  );

  // Topmost registered drop zone under a point (CSS pixels).
  const zoneAt = useCallback(
    (cssX: number, cssY: number): HTMLElement | null => {
      let node: Element | null = document.elementFromPoint(cssX, cssY);
      while (node) {
        if (node instanceof HTMLElement && zonesRef.current.has(node)) {
          return node;
        }
        node = node.parentElement;
      }
      return null;
    },
    [],
  );

  // Browser file picker: no OS dialog / filesystem paths, so read the chosen
  // File objects directly and feed their text to the batch modal (the import
  // backend takes file *content*, so nothing downstream changes).
  const openBrowserFilePicker = useCallback(
    (fallbackAccountId: number | null) => {
      const input = document.createElement("input");
      input.type = "file";
      input.accept = ".csv,.qif";
      input.multiple = true;
      input.onchange = () => {
        const picked = Array.from(input.files ?? []).filter((f) =>
          hasImportExtension(f.name),
        );
        if (picked.length === 0) return;
        void readBatchFiles(picked).then((files) =>
          setPendingBatch({ files, fallbackAccountId }),
        );
      };
      input.click();
    },
    [],
  );

  const openImportDialog = useCallback(
    (fallbackAccount: Account | null) => {
      openBrowserFilePicker(fallbackAccount?.id ?? null);
    },
    [openBrowserFilePicker],
  );

  // Browser drag-drop: window-level listeners drive the dragging / hovered
  // state, then read the dropped File objects directly (a tab has no file paths).
  useEffect(() => {
    const isFileDrag = (e: DragEvent) =>
      !!e.dataTransfer && Array.from(e.dataTransfer.types).includes("Files");

    const onDragOver = (e: DragEvent) => {
      if (!isFileDrag(e)) return;
      e.preventDefault(); // required for `drop` to fire
      setDragging(true);
      setHoveredZone(zoneAt(e.clientX, e.clientY));
    };
    const onDragLeave = (e: DragEvent) => {
      // relatedTarget is null only when the cursor leaves the window entirely.
      if (e.relatedTarget === null) {
        setDragging(false);
        setHoveredZone(null);
      }
    };
    const onDrop = (e: DragEvent) => {
      if (!e.dataTransfer) return;
      e.preventDefault();
      setDragging(false);
      setHoveredZone(null);
      if (!zoneAt(e.clientX, e.clientY)) return;
      const picked = Array.from(e.dataTransfer.files).filter((f) =>
        hasImportExtension(f.name),
      );
      if (picked.length === 0) return;
      void readBatchFiles(picked).then((files) => {
        if (files.length) {
          setPendingBatch({ files, fallbackAccountId: fallbackRef.current });
        }
      });
    };

    window.addEventListener("dragover", onDragOver);
    window.addEventListener("dragleave", onDragLeave);
    window.addEventListener("drop", onDrop);
    return () => {
      window.removeEventListener("dragover", onDragOver);
      window.removeEventListener("dragleave", onDragLeave);
      window.removeEventListener("drop", onDrop);
    };
  }, [zoneAt]);

  const value = useMemo<ImportContextValue>(
    () => ({
      openImportDialog,
      registerDropZone,
      hoveredZone,
      dragging,
      recentImportBatchId,
      notifyImported,
    }),
    [
      openImportDialog,
      registerDropZone,
      hoveredZone,
      dragging,
      recentImportBatchId,
      notifyImported,
    ],
  );

  return (
    <ImportContext.Provider value={value}>
      {children}
      {pendingBatch && (
        <ImportBatchModal
          opened
          onClose={() => setPendingBatch(null)}
          onImported={notifyImported}
          files={pendingBatch.files}
          fallbackAccountId={pendingBatch.fallbackAccountId}
        />
      )}
    </ImportContext.Provider>
  );
};
