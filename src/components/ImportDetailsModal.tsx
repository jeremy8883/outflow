import { Alert, Group, Loader, Stack, Text } from "@mantine/core";
import { ExclamationTriangleIcon } from "@heroicons/react/24/outline";

import { useTransactionCalculatedBalance } from "../api/balance";
import {
  useDateFormatString,
  useFormatDate,
} from "../contexts/SettingsProvider";
import { formatTimestamp } from "../utils/dateTime";
import { formatMoney } from "../utils/money";
import type { ImportBatch, Transaction } from "../types";
import { Modal } from "./Modal";

type Props = {
  opened: boolean;
  onClose: () => void;
  transaction: Transaction;
  /** The batch this row was imported in. May be missing if the batches query
   *  hasn't resolved yet — the modal degrades to "Unknown import". */
  batch: ImportBatch | undefined;
  currency?: string;
};

const Field = ({ label, value }: { label: string; value: string }) => (
  <Group justify="space-between" wrap="nowrap" gap="xl">
    <Text size="sm" c="dimmed">
      {label}
    </Text>
    <Text size="sm" ta="right">
      {value}
    </Text>
  </Group>
);

/**
 * Details of where a transaction came from. For an imported row: its source
 * file, the import run, and the statement (grounded) balance the bank reported
 * on that row — cross-checked against the ledger's calculated balance at the
 * same point, with a warning when they disagree (the ledger has drifted from
 * the statement). For a Google Wallet capture: the exact tap timestamp — shown
 * on its own for a still-pending capture, or alongside the file details once a
 * bank import has matched and absorbed it.
 */
export const ImportDetailsModal = ({
  opened,
  onClose,
  transaction,
  batch,
  currency,
}: Props) => {
  const formatDate = useFormatDate();
  const dateFormat = useDateFormatString();
  const isImported = transaction.import_batch_id != null;
  // Only hit the backend while the modal is open — and not at all for a
  // capture-only row, which has no statement balance to cross-check.
  const calc = useTransactionCalculatedBalance(
    opened && isImported ? transaction.id : null,
  );

  const grounded = transaction.balance;
  const calculated = calc.data;
  const hasGrounded = grounded != null;
  // A drift exists only once both numbers are known and they differ.
  const difference =
    hasGrounded && calculated != null ? grounded - calculated : null;
  const drifted = difference != null && difference !== 0;

  return (
    <Modal
      opened={opened}
      onClose={onClose}
      title={isImported ? "Imported transaction" : "Captured payment"}
      size="md"
    >
      <Stack>
        <Stack gap={6}>
          {isImported && (
            <>
              <Field label="File" value={batch?.filename ?? "Unknown import"} />
              {batch && (
                <>
                  <Field
                    label="Imported"
                    value={formatDate(batch.created_at.slice(0, 10))}
                  />
                  <Field label="Format" value={batch.format.toUpperCase()} />
                  <Field
                    label="Rows imported"
                    value={`${batch.imported_count} of ${batch.row_count}`}
                  />
                </>
              )}
            </>
          )}
          {transaction.statement_date && (
            <Field
              label="Date on statement"
              value={
                transaction.statement_date === transaction.date
                  ? formatDate(transaction.statement_date)
                  : `${formatDate(transaction.statement_date)} (cleared; shown as ${formatDate(transaction.date)})`
              }
            />
          )}
          {transaction.captured_at && (
            <Field
              label="Captured (Google Wallet)"
              value={formatTimestamp(transaction.captured_at, dateFormat)}
            />
          )}
        </Stack>

        {isImported && (
          <>
            <Stack gap={6}>
              <Field
                label="Statement balance (from import)"
                value={hasGrounded ? formatMoney(grounded, currency) : "—"}
              />
              <Group justify="space-between" wrap="nowrap" gap="xl">
                <Text size="sm" c="dimmed">
                  Calculated balance
                </Text>
                {calc.isLoadingError ? (
                  // A failed read must not masquerade as "—" (which reads as "no
                  // drift"): say so, and let the row's context speak for itself.
                  <Text size="sm" ta="right" c="red">
                    Couldn't load
                  </Text>
                ) : calc.isPending ? (
                  <Loader size="xs" />
                ) : (
                  <Text size="sm" ta="right">
                    {calc.data != null ? formatMoney(calc.data, currency) : "—"}
                  </Text>
                )}
              </Group>
            </Stack>

            {!hasGrounded && (
              <Text size="sm" c="dimmed">
                This import didn&rsquo;t include a running balance, so
                there&rsquo;s nothing to cross-check.
              </Text>
            )}

            {drifted && (
              <Alert
                color="yellow"
                icon={
                  <ExclamationTriangleIcon style={{ width: 20, height: 20 }} />
                }
              >
                The ledger balance here differs from the imported statement
                balance by <strong>{formatMoney(difference, currency)}</strong>
                . A transaction may be missing, duplicated, or edited between
                this row and the previous statement anchor.
              </Alert>
            )}
          </>
        )}
      </Stack>
    </Modal>
  );
};
