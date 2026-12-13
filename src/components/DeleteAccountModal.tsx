import { Button, Center, Group, Loader, Stack, Text, TextInput } from "@mantine/core";
import { useState } from "react";

import { useTransactions } from "../api/transactions";
import { showErrorNotification } from "../utils/notifications";
import type { Account } from "../types";
import { ErrorScreen } from "./ErrorScreen";
import { Modal } from "./Modal";

type Props = {
  account: Account | null;
  onClose: () => void;
  onConfirm: () => Promise<void>;
};

export const DeleteAccountModal = ({ account, onClose, onConfirm }: Props) => (
  <Modal opened={!!account} onClose={onClose} title="Delete account?">
    {account && (
      <DeleteAccountBody
        account={account}
        onClose={onClose}
        onConfirm={onConfirm}
      />
    )}
  </Modal>
);

const DeleteAccountBody = ({
  account,
  onClose,
  onConfirm,
}: {
  account: Account;
  onClose: () => void;
  onConfirm: () => Promise<void>;
}) => {
  // The body only mounts while a target account is set, so this query is scoped
  // and gives the count of rows the delete will cascade through. No `= []`
  // default: this count decides whether we demand name-confirmation, so a
  // loading/errored read defaulting to 0 would let you delete an account full of
  // transactions with no warning or guard. We gate below and read `.data` only
  // once present.
  const txQuery = useTransactions({ account_id: account.id });

  const [name, setName] = useState("");
  const [submitting, setSubmitting] = useState(false);

  // Can't safely describe (or guard) the delete without the impacted count.
  if (txQuery.isLoadingError) {
    return (
      <ErrorScreen
        error={txQuery.error}
        title="Couldn't check this account's transactions"
        onRetry={() => void txQuery.refetch()}
      />
    );
  }
  if (!txQuery.data) {
    return (
      <Center py="xl">
        <Loader />
      </Center>
    );
  }

  const count = txQuery.data.length;
  const requireName = count > 0;
  const canDelete = !requireName || name.trim() === account.name;

  const handleConfirm = async () => {
    if (!canDelete) return;
    setSubmitting(true);
    try {
      await onConfirm();
      onClose();
    } catch (e) {
      showErrorNotification(String(e), "Couldn't delete account");
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <form
      onSubmit={(e) => {
        e.preventDefault();
        void handleConfirm();
      }}
    >
      <Stack>
        <Text>
          Delete <strong>{account.name}</strong>?
        </Text>
        {requireName ? (
          <>
            <Text size="sm" c="red">
              {count} transaction{count === 1 ? "" : "s"} will be removed.
            </Text>
            <TextInput
              label={`Type "${account.name}" to confirm`}
              value={name}
              onChange={(e) => setName(e.currentTarget.value)}
              placeholder={account.name}
            />
            <Text size="xs" c="dimmed">
              You can undo this.
            </Text>
          </>
        ) : (
          <Text size="sm" c="dimmed">
            You can undo this.
          </Text>
        )}
        <Group justify="flex-end">
          <Button variant="default" onClick={onClose} type="button">
            Cancel
          </Button>
          <Button
            color="red"
            type="submit"
            loading={submitting}
            disabled={!canDelete}
            // With a name-confirmation field the input takes focus; without one
            // (no transactions) focus the button so Enter confirms.
            data-autofocus={!requireName ? true : undefined}
          >
            Delete
          </Button>
        </Group>
      </Stack>
    </form>
  );
};
