import { Modal as MantineModal, type ModalProps } from "@mantine/core";
import { useMediaQuery } from "@mantine/hooks";
import { useEffect, useLayoutEffect, useRef } from "react";

type Props = ModalProps & {
  /** Invoked on Ctrl/Cmd+Enter when the modal body has no `<form>` to submit. */
  onAccept?: () => void;
};

const FIELD_SELECTOR =
  'input:not([type="hidden"]):not([disabled]),select:not([disabled]),textarea:not([disabled])';

/**
 * Mantine `Modal` with behaviours every modal in the app wants, applied once
 * here instead of per modal:
 *
 *  - **Ctrl/Cmd+Enter accepts.** Listening on the document means it fires no
 *    matter where focus sits (Mantine often parks focus on the close button,
 *    which lives outside the body). If the body has a `<form>` it's submitted;
 *    otherwise `onAccept` runs.
 *  - **Focus lands on the first field — desktop only.** Mantine's focus trap
 *    focuses `[data-autofocus]` or the first tabbable element — which is the
 *    close button in the header. Tag the first body field with
 *    `data-autofocus` before the trap reads it (in a layout effect, ahead of
 *    its `setTimeout`) so it wins. Field-less confirm dialogs instead put
 *    `data-autofocus` straight on their primary button (see
 *    {@link ConfirmDeleteModal}). This is the ONLY focus mechanism modals get:
 *    body fields must NOT also carry React's `autoFocus` — racing focus calls
 *    against the open transition desynced the Android IME (typing repeated the
 *    first character).
 *  - **No focus trap on phones.** Programmatic focus can't open the soft
 *    keyboard there (so it buys nothing), there's no Tab key to trap, and it
 *    was the prime suspect for the IME desync above — `trapFocus`/`data-autofocus`
 *    are disabled below 768px; the first tap is what starts the input session.
 *  - **Wide by default**, so forms and tables aren't cramped.
 *  - **Full-screen on phones.** Below 768px a floating 85%-wide panel wastes
 *    the little width there is, and Mantine's floating-panel layout has proven
 *    unreliable in the Android WebView (panels rendering collapsed in a
 *    corner); `fullScreen` swaps to a plain 100%-flex layout that avoids that
 *    path entirely.
 *
 * Escape-to-close and focus-return stay Mantine defaults.
 */
export const Modal = ({
  children,
  opened,
  onAccept,
  size = "85%",
  ...props
}: Props) => {
  const bodyRef = useRef<HTMLDivElement>(null);
  const isMobile = useMediaQuery("(max-width: 767px)", false, {
    getInitialValueInEffect: false,
  });

  useLayoutEffect(() => {
    if (!opened || isMobile) return;
    const root = bodyRef.current;
    if (!root || root.querySelector("[data-autofocus]")) return;
    root.querySelector(FIELD_SELECTOR)?.setAttribute("data-autofocus", "true");
  }, [opened, isMobile]);

  useEffect(() => {
    if (!opened) return;
    const handler = (e: KeyboardEvent) => {
      if (!(e.metaKey || e.ctrlKey) || e.key !== "Enter" || e.isComposing) {
        return;
      }
      const root = bodyRef.current;
      if (!root) return;
      const form = root.querySelector("form");
      if (form) {
        e.preventDefault();
        form.requestSubmit();
      } else if (onAccept) {
        e.preventDefault();
        onAccept();
      }
    };
    document.addEventListener("keydown", handler);
    return () => document.removeEventListener("keydown", handler);
  }, [opened, onAccept]);

  return (
    <MantineModal
      opened={opened}
      size={size}
      fullScreen={isMobile}
      trapFocus={!isMobile}
      {...props}
    >
      <div ref={bodyRef}>{children}</div>
    </MantineModal>
  );
};
