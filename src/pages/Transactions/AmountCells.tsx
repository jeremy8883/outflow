import type { FocusEventHandler } from "react";
import { Table, TextInput } from "@mantine/core";

import { CellError } from "../../containers/DataTable/CellError";
import dtStyles from "../../containers/DataTable/DataTable.module.css";

/** Strip everything but digits and a single decimal point. */
const sanitize = (s: string): string => {
  let v = s.replace(/[^\d.]/g, "");
  const dot = v.indexOf(".");
  if (dot !== -1) {
    v = v.slice(0, dot + 1) + v.slice(dot + 1).replace(/\./g, "");
  }
  return v;
};

/** Pad to the currency's decimals on blur (5 → 5.00, or 5.00000000 for a
 *  crypto account); leave blank as blank. */
const padAmount = (s: string, decimals: number): string => {
  if (s.trim() === "") return "";
  const n = Number(s);
  return Number.isNaN(n) ? s : n.toFixed(decimals);
};

type Field = "outflow" | "inflow";

type CellProps = {
  field: Field;
  value: string;
  error?: string;
  readOnly?: boolean;
  decimals: number;
  onChange: (field: Field, value: string) => void;
  onBlur?: FocusEventHandler<HTMLInputElement>;
};

const MoneyCell = ({
  field,
  value,
  error,
  readOnly,
  decimals,
  onChange,
  onBlur,
}: CellProps) => (
  <Table.Td className={error ? dtStyles.cellTdInvalid : undefined}>
    <TextInput
      name={field}
      value={value}
      // A plain text field, not a masked NumberInput — it just keeps the input
      // numeric. inputMode hints a numeric keypad on touch devices.
      inputMode="decimal"
      variant="unstyled"
      // Imported/pending amounts are locked: there's no reason to edit them and
      // an accidental change would silently drift the ledger from the bank.
      readOnly={readOnly}
      tabIndex={readOnly ? -1 : undefined}
      classNames={{ input: dtStyles.cellInput }}
      styles={{
        input: {
          textAlign: "right",
          ...(readOnly ? { color: "var(--mantine-color-dimmed)" } : {}),
        },
      }}
      rightSection={error ? <CellError message={error} /> : undefined}
      rightSectionPointerEvents="auto"
      onChange={
        readOnly
          ? undefined
          : (e) => onChange(field, sanitize(e.currentTarget.value))
      }
      onBlur={
        readOnly
          ? undefined
          : (e) => {
              const padded = padAmount(value, decimals);
              if (padded !== value) onChange(field, padded);
              onBlur?.(e);
            }
      }
    />
  </Table.Td>
);

type Props = {
  outflow: string;
  inflow: string;
  outflowError?: string;
  inflowError?: string;
  /** Locks both amounts (imported/pending rows). See MoneyCell. */
  readOnly?: boolean;
  /** Minor-unit decimals of the account's currency (2 fiat, 8 crypto). */
  decimals?: number;
  /** Sets a field's value. Outflow/inflow exclusivity is enforced upstream in
   *  useTxRowForm, so this just forwards the change. */
  onChange: (field: Field, value: string) => void;
  onBlur?: FocusEventHandler<HTMLInputElement>;
};

export const AmountCells = ({
  outflow,
  inflow,
  outflowError,
  inflowError,
  readOnly,
  decimals = 2,
  onChange,
  onBlur,
}: Props) => (
  <>
    <MoneyCell
      field="outflow"
      value={outflow}
      error={outflowError}
      readOnly={readOnly}
      decimals={decimals}
      onChange={onChange}
      onBlur={onBlur}
    />
    <MoneyCell
      field="inflow"
      value={inflow}
      error={inflowError}
      readOnly={readOnly}
      decimals={decimals}
      onChange={onChange}
      onBlur={onBlur}
    />
  </>
);
