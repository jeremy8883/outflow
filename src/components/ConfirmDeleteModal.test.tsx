import { render, waitFor } from "@testing-library/react";
import { MantineProvider } from "@mantine/core";
import type { ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";

import { ConfirmDeleteModal } from "./ConfirmDeleteModal";

const wrapper = ({ children }: { children: ReactNode }) => (
  <MantineProvider>{children}</MantineProvider>
);

const renderModal = (overrides?: {
  onClose?: () => void;
  onConfirm?: () => Promise<void>;
}) =>
  render(
    <ConfirmDeleteModal
      opened
      onClose={overrides?.onClose ?? (() => {})}
      onConfirm={overrides?.onConfirm ?? (async () => {})}
      title="Delete?"
      message="Really delete?"
    />,
    { wrapper },
  );

describe("ConfirmDeleteModal keyboard", () => {
  it("closes on Escape", () => {
    const onClose = vi.fn();
    const { getByText } = renderModal({ onClose });
    // Mantine listens for Escape at the window with capture; dispatch from an
    // element inside the modal so the event bubbles up with a real target.
    getByText("Really delete?").dispatchEvent(
      new KeyboardEvent("keydown", { key: "Escape", bubbles: true }),
    );
    expect(onClose).toHaveBeenCalled();
  });

  it("confirms on Ctrl+Enter", () => {
    const onConfirm = vi.fn(async () => {});
    const { getByText } = renderModal({ onConfirm });
    // The shared Modal listens on the document, so Ctrl+Enter works regardless
    // of where focus sits; it submits the body's <form>.
    const body = getByText("Really delete?");
    body.dispatchEvent(
      new KeyboardEvent("keydown", {
        key: "Enter",
        ctrlKey: true,
        bubbles: true,
      }),
    );
    expect(onConfirm).toHaveBeenCalled();
  });

  it("confirms on Cmd+Enter", () => {
    const onConfirm = vi.fn(async () => {});
    const { getByText } = renderModal({ onConfirm });
    const body = getByText("Really delete?");
    body.dispatchEvent(
      new KeyboardEvent("keydown", {
        key: "Enter",
        metaKey: true,
        bubbles: true,
      }),
    );
    expect(onConfirm).toHaveBeenCalled();
  });

  it("does not confirm on plain Enter", () => {
    const onConfirm = vi.fn(async () => {});
    const { getByText } = renderModal({ onConfirm });
    const body = getByText("Really delete?");
    body.dispatchEvent(
      new KeyboardEvent("keydown", { key: "Enter", bubbles: true }),
    );
    expect(onConfirm).not.toHaveBeenCalled();
  });

  it("auto-focuses the Delete button so Enter confirms", () => {
    // No editable field in a confirm dialog, so the shared Modal tags the
    // primary submit button with data-autofocus for Mantine's focus trap.
    const { getByRole } = renderModal();
    const deleteButton = getByRole("button", { name: "Delete" });
    expect(deleteButton.getAttribute("data-autofocus")).toBe("true");
  });

  it("clears a previous error when reopened", async () => {
    const onConfirm = vi.fn(async () => {
      throw new Error("boom");
    });
    const { getByText, queryByText, rerender } = render(
      <ConfirmDeleteModal
        opened
        onClose={() => {}}
        onConfirm={onConfirm}
        title="Delete?"
        message="Really delete?"
      />,
      { wrapper },
    );
    getByText("Really delete?").dispatchEvent(
      new KeyboardEvent("keydown", {
        key: "Enter",
        ctrlKey: true,
        bubbles: true,
      }),
    );
    await waitFor(() => expect(getByText(/boom/)).toBeTruthy());

    // Close, then reopen — the stale error must be gone.
    rerender(
      <ConfirmDeleteModal
        opened={false}
        onClose={() => {}}
        onConfirm={onConfirm}
        title="Delete?"
        message="Really delete?"
      />,
    );
    rerender(
      <ConfirmDeleteModal
        opened
        onClose={() => {}}
        onConfirm={onConfirm}
        title="Delete?"
        message="Really delete?"
      />,
    );
    expect(queryByText(/boom/)).toBeNull();
  });
});
