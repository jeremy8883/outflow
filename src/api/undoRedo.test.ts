import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, renderHook, waitFor } from "@testing-library/react";
import { createElement, type ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("./bridge", async (orig) => ({ ...(await orig()), invoke: vi.fn() }));
vi.mock("@mantine/notifications", () => ({
  notifications: { show: vi.fn() },
}));

import { invoke } from "./bridge";
import { notifications } from "@mantine/notifications";
import {
  useRedo,
  useUndo,
  useUndoRedoKeyboardShortcuts,
  useUndoStatus,
} from "./undoRedo";

const mockedInvoke = vi.mocked(invoke);
const mockedShow = vi.mocked(notifications.show);

const setupInvokeResponses = (opts: {
  canUndo: boolean;
  canRedo: boolean;
  undoLabel?: string;
  redoLabel?: string;
  undoError?: string;
  redoError?: string;
}) => {
  mockedInvoke.mockImplementation((cmd: string) => {
    switch (cmd) {
      case "undo_status_cmd":
        return Promise.resolve({
          can_undo: opts.canUndo,
          undo_label: opts.undoLabel ?? null,
          can_redo: opts.canRedo,
          redo_label: opts.redoLabel ?? null,
        });
      case "undo_cmd":
        return opts.undoError
          ? Promise.reject(opts.undoError)
          : Promise.resolve(opts.undoLabel ?? "label");
      case "redo_cmd":
        return opts.redoError
          ? Promise.reject(opts.redoError)
          : Promise.resolve(opts.redoLabel ?? "label");
      default:
        return Promise.resolve();
    }
  });
};

const withQueryClient = () => {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  const wrapper = ({ children }: { children: ReactNode }) =>
    createElement(QueryClientProvider, { client }, children);
  return { client, wrapper };
};

beforeEach(() => {
  mockedInvoke.mockReset();
  mockedShow.mockReset();
});

describe("useUndoStatus", () => {
  it("returns the undo/redo status and labels from the API", async () => {
    setupInvokeResponses({
      canUndo: true,
      canRedo: false,
      undoLabel: "transaction.update",
    });
    const { wrapper } = withQueryClient();
    const { result } = renderHook(() => useUndoStatus(), { wrapper });

    await waitFor(() => {
      expect(result.current.data).toEqual({
        can_undo: true,
        undo_label: "transaction.update",
        can_redo: false,
        redo_label: null,
      });
    });
  });
});

describe("useUndo", () => {
  it("calls undo_cmd, invalidates queries, shows a notification", async () => {
    setupInvokeResponses({
      canUndo: true,
      canRedo: false,
      undoLabel: "account.create",
    });
    const { client, wrapper } = withQueryClient();
    const invalidateSpy = vi.spyOn(client, "invalidateQueries");
    const { result } = renderHook(() => useUndo(), { wrapper });

    await act(async () => {
      await result.current.mutateAsync();
    });

    expect(mockedInvoke).toHaveBeenCalledWith("undo_cmd");
    expect(invalidateSpy).toHaveBeenCalled();
    expect(mockedShow).toHaveBeenCalledWith(
      expect.objectContaining({
        title: "Undone",
        message: "Create account",
      }),
    );
  });

  it("error surfaces a red notification and does not invalidate", async () => {
    setupInvokeResponses({
      canUndo: true,
      canRedo: false,
      undoError: "nothing to undo",
    });
    const { client, wrapper } = withQueryClient();
    const invalidateSpy = vi.spyOn(client, "invalidateQueries");
    const { result } = renderHook(() => useUndo(), { wrapper });

    await act(async () => {
      try {
        await result.current.mutateAsync();
      } catch {
        // expected
      }
    });

    expect(invalidateSpy).not.toHaveBeenCalled();
    expect(mockedShow).toHaveBeenCalledWith(
      expect.objectContaining({
        title: "Nothing to undo",
        color: "red",
      }),
    );
  });
});

describe("useRedo", () => {
  it("calls redo_cmd, invalidates queries, shows a notification", async () => {
    setupInvokeResponses({
      canUndo: false,
      canRedo: true,
      redoLabel: "account.delete",
    });
    const { client, wrapper } = withQueryClient();
    const invalidateSpy = vi.spyOn(client, "invalidateQueries");
    const { result } = renderHook(() => useRedo(), { wrapper });

    await act(async () => {
      await result.current.mutateAsync();
    });

    expect(mockedInvoke).toHaveBeenCalledWith("redo_cmd");
    expect(invalidateSpy).toHaveBeenCalled();
    expect(mockedShow).toHaveBeenCalledWith(
      expect.objectContaining({
        title: "Redone",
        message: "Delete account",
      }),
    );
  });
});

describe("useUndoRedoKeyboardShortcuts", () => {
  it("Cmd+Z fires undo, Cmd+Shift+Z fires redo", async () => {
    setupInvokeResponses({
      canUndo: true,
      canRedo: true,
      undoLabel: "u",
      redoLabel: "r",
    });
    const { wrapper } = withQueryClient();
    renderHook(() => useUndoRedoKeyboardShortcuts(), { wrapper });

    await act(async () => {
      document.dispatchEvent(
        new KeyboardEvent("keydown", { key: "z", metaKey: true }),
      );
    });
    await waitFor(() =>
      expect(mockedInvoke).toHaveBeenCalledWith("undo_cmd"),
    );

    await act(async () => {
      document.dispatchEvent(
        new KeyboardEvent("keydown", {
          key: "z",
          metaKey: true,
          shiftKey: true,
        }),
      );
    });
    await waitFor(() =>
      expect(mockedInvoke).toHaveBeenCalledWith("redo_cmd"),
    );
  });

  it("Cmd+Z is ignored when focus is in an INPUT", async () => {
    setupInvokeResponses({ canUndo: true, canRedo: false, undoLabel: "u" });
    const { wrapper } = withQueryClient();
    renderHook(() => useUndoRedoKeyboardShortcuts(), { wrapper });

    const input = document.createElement("input");
    document.body.appendChild(input);
    await act(async () => {
      input.dispatchEvent(
        new KeyboardEvent("keydown", {
          key: "z",
          metaKey: true,
          bubbles: true,
        }),
      );
    });
    expect(mockedInvoke).not.toHaveBeenCalledWith("undo_cmd");
    input.remove();
  });
});
