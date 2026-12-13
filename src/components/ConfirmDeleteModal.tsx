import { Button, Group, Stack, Text } from "@mantine/core";
import { useState } from "react";

import { Modal } from "./Modal";

type Props = {
  opened: boolean;
  onClose: () => void;
  onConfirm: () => Promise<void>;
  title: string;
  message: string;
  detail?: string;
};

export const ConfirmDeleteModal = ({
  opened,
  onClose,
  onConfirm,
  title,
  message,
  detail,
}: Props) => {
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);

  // The component stays mounted across open/close, so clear any leftover error
  // (and the submitting flag) whenever it toggles — a fresh open shouldn't show
  // a previous attempt's failure.
  const [wasOpen, setWasOpen] = useState(opened);
  if (wasOpen !== opened) {
    setWasOpen(opened);
    setError(null);
    setSubmitting(false);
  }

  const handleConfirm = async () => {
    setSubmitting(true);
    setError(null);
    try {
      await onConfirm();
      onClose();
    } catch (e) {
      setError(String(e));
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <Modal opened={opened} onClose={onClose} title={title}>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          void handleConfirm();
        }}
      >
        <Stack>
          <Text>{message}</Text>
          {detail && (
            <Text size="sm" c="dimmed">
              {detail}
            </Text>
          )}
          {error && (
            <Text size="sm" c="red">
              {error}
            </Text>
          )}
          <Group justify="flex-end">
            <Button variant="default" onClick={onClose} type="button">
              Cancel
            </Button>
            {/* No editable field in a confirm dialog, so focus the primary
                button itself — Enter then confirms without tabbing to it. */}
            <Button
              color="red"
              type="submit"
              loading={submitting}
              data-autofocus
            >
              Delete
            </Button>
          </Group>
        </Stack>
      </form>
    </Modal>
  );
};
