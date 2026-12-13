import { notifications } from "@mantine/notifications";
import { invoke } from "./bridge";
import {
  useMutation,
  useQuery,
  useQueryClient,
} from "@tanstack/react-query";
import { useEffect } from "react";

import { friendlyCommandLabel } from "../utils/commandLabels";

const UNDO_STATUS_KEY = ["undo-status"] as const;

// Mirrors the Rust `UndoStatus` (snake_case over the wire). Labels are raw
// command strings; map them with `friendlyCommandLabel` for display.
type UndoStatus = {
  can_undo: boolean;
  undo_label: string | null;
  can_redo: boolean;
  redo_label: string | null;
};

export const useUndoStatus = () =>
  useQuery({
    queryKey: UNDO_STATUS_KEY,
    queryFn: () => invoke<UndoStatus>("undo_status_cmd"),
  });

export const useUndo = () => {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: () => invoke<string>("undo_cmd"),
    onSuccess: (label) => {
      qc.invalidateQueries();
      notifications.show({
        title: "Undone",
        message: friendlyCommandLabel(label),
        color: "gray",
      });
    },
    onError: (e) => {
      notifications.show({
        title: "Nothing to undo",
        message: String(e),
        color: "red",
      });
    },
  });
};

export const useRedo = () => {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: () => invoke<string>("redo_cmd"),
    onSuccess: (label) => {
      qc.invalidateQueries();
      notifications.show({
        title: "Redone",
        message: friendlyCommandLabel(label),
        color: "green",
      });
    },
    onError: (e) => {
      notifications.show({
        title: "Nothing to redo",
        message: String(e),
        color: "red",
      });
    },
  });
};

export const useUndoRedoKeyboardShortcuts = () => {
  const undoMutation = useUndo();
  const redoMutation = useRedo();
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const mod = e.metaKey || e.ctrlKey;
      if (!mod) return;
      const key = e.key.toLowerCase();
      if (key !== "z") return;
      // Don't hijack keystrokes the user is typing into an input.
      const target = e.target as HTMLElement | null;
      const tag = target?.tagName;
      const editable = target?.isContentEditable;
      if (tag === "INPUT" || tag === "TEXTAREA" || editable) return;
      e.preventDefault();
      if (e.shiftKey) {
        redoMutation.mutate();
      } else {
        undoMutation.mutate();
      }
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [undoMutation, redoMutation]);
};
