import { useState } from "react";
import { Button, Group, Popover, Stack, Text, TextInput } from "@mantine/core";
import { CalculatorIcon } from "@heroicons/react/24/outline";

import { IconButton } from "../../components/IconButton";
import {
  amountToMinor,
  decimalsFor,
  formatMoney,
  minorToAmount,
} from "../../utils/money";
import { showErrorNotification } from "../../utils/notifications";

import { solveOpeningAmount } from "./runningBalance";

/** Keep the field numeric: an optional leading minus (debt), digits, and a
 *  single decimal point. A plain text field, like the grid's amount cells —
 *  no masked NumberInput reformatting as you type. */
const sanitize = (s: string): string => {
  let v = s.replace(/[^\d.-]/g, "");
  v = v[0] === "-" ? "-" + v.slice(1).replace(/-/g, "") : v.replace(/-/g, "");
  const dot = v.indexOf(".");
  if (dot !== -1) {
    v = v.slice(0, dot + 1) + v.slice(dot + 1).replace(/\./g, "");
  }
  return v;
};

type Props = {
  /** Current amount on the opening-balance row (signed cents). */
  openingAmount: number;
  /** The account's current ledger balance — the SUM of all its transactions
   *  (signed cents). */
  currentBalance: number;
  currency: string;
  /** Persist the recomputed opening-balance amount (signed cents). */
  onApply: (newOpeningAmount: number) => Promise<void>;
};

/**
 * Action on the opening-balance row: type the balance the bank shows *now* and
 * we solve for the opening balance that lands the ledger on that figure —
 * `opening += desiredNow − ledgerNow`. Built for accounts whose statements carry
 * no per-row balance to ground against (e.g. a credit-card export), where you
 * can read today's balance off the bank but not the historical opening figure.
 */
export const SetCurrentBalanceAction = ({
  openingAmount,
  currentBalance,
  currency,
  onApply,
}: Props) => {
  const [opened, setOpened] = useState(false);
  const [value, setValue] = useState("");
  const [submitting, setSubmitting] = useState(false);

  const open = () => {
    // Seed with the current ledger balance so the field starts at today's figure
    // (the preview then shows the opening unchanged until they edit it).
    setValue(minorToAmount(currentBalance, currency).toFixed(decimalsFor(currency)));
    setOpened(true);
  };

  const parsed = Number(value);
  const valid = value.trim() !== "" && value.trim() !== "-" && Number.isFinite(parsed);
  const newOpeningAmount = valid
    ? solveOpeningAmount(
        openingAmount,
        currentBalance,
        amountToMinor(parsed, currency),
      )
    : null;

  const apply = async () => {
    if (newOpeningAmount == null) return;
    setSubmitting(true);
    try {
      await onApply(newOpeningAmount);
      setOpened(false);
    } catch (e) {
      showErrorNotification(String(e), "Couldn't set the current balance");
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <Popover
      opened={opened}
      onChange={setOpened}
      position="bottom-end"
      withArrow
      trapFocus
      width={260}
    >
      <Popover.Target>
        <IconButton
          size="sm"
          label="Calculate using current balance"
          onClick={() => (opened ? setOpened(false) : open())}
        >
          <CalculatorIcon style={{ width: 16, height: 16 }} />
        </IconButton>
      </Popover.Target>
      <Popover.Dropdown>
        <Stack gap="xs">
          <Text size="sm" c="dimmed">
            Enter the balance your bank shows now ({currency}) — we'll set the
            opening balance so the ledger matches.
          </Text>
          <TextInput
            aria-label="Current balance"
            data-autofocus
            inputMode="decimal"
            value={value}
            onChange={(e) => setValue(sanitize(e.currentTarget.value))}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                e.preventDefault();
                void apply();
              }
            }}
          />
          {newOpeningAmount != null && (
            <Text size="xs" c="dimmed">
              Opening balance → {formatMoney(newOpeningAmount, currency)}
            </Text>
          )}
          <Group justify="flex-end" gap="xs">
            <Button size="xs" variant="subtle" onClick={() => setOpened(false)}>
              Cancel
            </Button>
            <Button
              size="xs"
              onClick={apply}
              disabled={newOpeningAmount == null}
              loading={submitting}
            >
              Apply
            </Button>
          </Group>
        </Stack>
      </Popover.Dropdown>
    </Popover>
  );
};
