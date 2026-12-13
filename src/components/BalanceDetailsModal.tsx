import { Alert, Button, Group, Stack, Table, Text } from "@mantine/core";
import {
  ExclamationTriangleIcon,
  WrenchScrewdriverIcon,
} from "@heroicons/react/24/outline";

import { useFormatDate } from "../contexts/SettingsProvider";
import { formatMoney } from "../utils/money";
import type { Account, BalanceCheck } from "../types";
import { Modal } from "./Modal";

type Props = {
  account: Account | null;
  check: BalanceCheck | undefined;
  onClose: () => void;
  onReconcile: (account: Account) => void;
  reconciling: boolean;
};

// Lists the points where an account's ledger disagrees with its imported
// statement balances, so drift isn't just an opaque warning — especially when
// auto-reconcile can't resolve it and the user has to investigate by hand.
export const BalanceDetailsModal = ({
  account,
  check,
  onClose,
  onReconcile,
  reconciling,
}: Props) => {
  const discrepancies = check?.discrepancies ?? [];
  const currency = account?.currency;
  const formatDate = useFormatDate();

  return (
    <Modal
      opened={!!account && !!check && !check.ok}
      onClose={onClose}
      title={account ? `${account.name} — balance check` : "Balance check"}
      onAccept={() => {
        if (account && !reconciling) onReconcile(account);
      }}
    >
      {account && check && (
        <Stack>
          <Alert
            color="yellow"
            icon={<ExclamationTriangleIcon style={{ width: 20, height: 20 }} />}
          >
            The ledger doesn&rsquo;t match this account&rsquo;s imported statement
            balances at the point(s) below. Each row is where the running balance
            first diverges — usually a missing or duplicated transaction in that
            window.
          </Alert>

          <Table>
            <Table.Thead>
              <Table.Tr>
                <Table.Th>As of</Table.Th>
                <Table.Th ta="right">Ledger</Table.Th>
                <Table.Th ta="right">Statement</Table.Th>
                <Table.Th ta="right">Difference</Table.Th>
              </Table.Tr>
            </Table.Thead>
            <Table.Tbody>
              {discrepancies.map((d) => (
                <Table.Tr key={d.to_transaction_id}>
                  <Table.Td>{formatDate(d.to_date)}</Table.Td>
                  <Table.Td ta="right">
                    {formatMoney(d.expected_balance, currency)}
                  </Table.Td>
                  <Table.Td ta="right">
                    {formatMoney(d.reported_balance, currency)}
                  </Table.Td>
                  <Table.Td ta="right" c={d.difference < 0 ? "red" : "teal"}>
                    {formatMoney(d.difference, currency)}
                  </Table.Td>
                </Table.Tr>
              ))}
            </Table.Tbody>
          </Table>

          <Group justify="space-between">
            <Text size="sm" c="dimmed">
              Reconciling inserts a Correction adjustment for each row above. You
              can undo it.
            </Text>
            <Button
              leftSection={
                <WrenchScrewdriverIcon style={{ width: 16, height: 16 }} />
              }
              loading={reconciling}
              onClick={() => onReconcile(account)}
            >
              Reconcile
            </Button>
          </Group>
        </Stack>
      )}
    </Modal>
  );
};
