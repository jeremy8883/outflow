import { Paper, SimpleGrid, Text } from "@mantine/core";

import { formatMoney } from "../../utils/money";

type Props = {
  currency: string;
  income: number;
  expense: number;
};

/** Headline figures for one currency block: income, expenses, and the net.
 *  All values are signed net cents — refunds shrink `expense`, reversals
 *  shrink `income` — and `net = income − expense` always adds up. */
export const SummaryCards = ({ currency, income, expense }: Props) => {
  const net = income - expense;
  return (
    <SimpleGrid cols={{ base: 1, sm: 3 }} spacing="md">
      <Card label="Income" value={formatMoney(income, currency)} color="teal" />
      <Card label="Expenses" value={formatMoney(expense, currency)} color="red" />
      <Card
        label="Net"
        value={formatMoney(net, currency)}
        color={net >= 0 ? "teal" : "red"}
      />
    </SimpleGrid>
  );
};

const Card = ({
  label,
  value,
  color,
}: {
  label: string;
  value: string;
  color: string;
}) => (
  <Paper withBorder p="md" radius="md">
    <Text size="xs" c="dimmed" tt="uppercase" fw={600}>
      {label}
    </Text>
    <Text size="xl" fw={700} c={color} mt={4}>
      {value}
    </Text>
  </Paper>
);
