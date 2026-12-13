import dayjs from "dayjs";
import { z } from "zod";

import { amountToMinor, decimalsFor } from "../../utils/money";
import { isIsoDate } from "../../utils/dateTime";
import type { Transaction, TransactionFields } from "../../types";

export type FormValues = {
  // ISO YYYY-MM-DD, matching both the wire format and Mantine v9's DateInput
  // value — no Date objects, so there's no string↔Date round-trip to mismatch.
  date: string;
  description: string;
  category_id: string | null;
  // Plain decimal strings (e.g. "5.00"), not masked numbers — see AmountCells.
  outflow: string;
  inflow: string;
  notes: string;
  // Owner (users.id) as a string, or null for unattributed — same shape as
  // category_id.
  owner_id: string | null;
};

/** Parse a money string to a number; blank/garbage reads as 0. */
const parseAmount = (s: string): number => {
  const n = Number(s);
  return s.trim() === "" || Number.isNaN(n) ? 0 : n;
};

export const formSchema = z
  .object({
    date: z.string().refine(isIsoDate, "Enter a valid date"),
    description: z.string(),
    category_id: z.string().nullable(),
    outflow: z.string(),
    inflow: z.string(),
    notes: z.string(),
    owner_id: z.string().nullable(),
  })
  .superRefine((data, ctx) => {
    if (parseAmount(data.outflow) === 0 && parseAmount(data.inflow) === 0) {
      ctx.addIssue({
        code: "custom",
        message: "Enter an amount to save the transaction",
        path: ["outflow"],
      });
    }
  });

export const txToValues = (tx: Transaction, currency?: string): FormValues => {
  const decimals = decimalsFor(currency);
  const toAmount = (minor: number) => (minor / 10 ** decimals).toFixed(decimals);
  return {
    date: tx.date,
    description: tx.description ?? "",
    category_id: tx.category_id != null ? String(tx.category_id) : null,
    outflow: tx.amount < 0 ? toAmount(Math.abs(tx.amount)) : "",
    inflow: tx.amount > 0 ? toAmount(tx.amount) : "",
    notes: tx.notes ?? "",
    owner_id: tx.owner_id != null ? String(tx.owner_id) : null,
  };
};

export const emptyValues = (): FormValues => ({
  date: dayjs().format("YYYY-MM-DD"),
  description: "",
  category_id: null,
  outflow: "",
  inflow: "",
  notes: "",
  owner_id: null,
});

export const valuesToFields = (
  values: FormValues,
  accountId: number,
  currency?: string,
): TransactionFields => {
  const out = parseAmount(values.outflow);
  const inf = parseAmount(values.inflow);
  const amount =
    out > 0 ? -amountToMinor(out, currency) : amountToMinor(inf, currency);
  return {
    date: values.date,
    description: values.description.trim() || null,
    category_id: values.category_id ? Number(values.category_id) : null,
    amount,
    account_id: accountId,
    notes: values.notes.trim() || null,
    owner_id: values.owner_id ? Number(values.owner_id) : null,
  };
};
