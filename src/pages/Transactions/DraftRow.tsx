import { useCallback, useRef, useState } from "react";
import { Table } from "@mantine/core";
import { PlusIcon } from "@heroicons/react/24/outline";

import { IconButton } from "../../components/IconButton";

import { DateCell, TextCell } from "../../containers/DataTable";
import { showErrorNotification } from "../../utils/notifications";
import type { User } from "../../api/users";
import type {
  Category,
  CategoryGroup,
  TransactionFields,
} from "../../types";

import { decimalsFor } from "../../utils/money";

import { AmountCells } from "./AmountCells";
import { CategoryCell } from "./CategoryCell";
import { OwnerCell } from "./OwnerCell";
import { emptyValues, valuesToFields } from "./schema";
import { useTxRowForm } from "./useTxRowForm";

type Props = {
  accountId: number;
  /** Currency of the selected account (the draft row only renders in
   *  single-account view), for amount decimals. */
  currency?: string;
  onCreate: (fields: TransactionFields) => Promise<void>;
  categories: Category[];
  groups: CategoryGroup[];
  /** The household's users, for the Owner column's picker. */
  users: User[];
  onCreateCategory: (name: string) => Promise<Category>;
  /** Whether the grid is showing the Balance column, so the draft row lines up
   *  its (empty) balance cell with the header. Off when the view is filtered. */
  showBalance: boolean;
};

export const DraftRow = ({
  accountId,
  currency,
  onCreate,
  categories,
  groups,
  users,
  onCreateCategory,
  showBalance,
}: Props) => {
  const { values, errors, setField, reset, validate } =
    useTxRowForm(emptyValues());
  const hasError = Object.values(errors).some(Boolean);
  const [submitting, setSubmitting] = useState(false);
  const dateInputRef = useRef<HTMLInputElement>(null);

  const submit = useCallback(async () => {
    const valid = validate();
    if (!valid) return;
    setSubmitting(true);
    try {
      await onCreate(valuesToFields(valid, accountId, currency));
      reset(emptyValues());
      dateInputRef.current?.focus();
    } catch (e) {
      showErrorNotification(String(e), "Couldn't add transaction");
    } finally {
      setSubmitting(false);
    }
  }, [accountId, currency, onCreate, reset, validate]);

  // No <form> element wraps the row (we can't put one inside <tbody>), so we
  // bind Enter manually. Mantine popovers (combobox, date picker) stop Enter
  // propagation when open, so picking an option doesn't fall through to submit.
  const handleKeyDown = useCallback(
    (e: React.KeyboardEvent<HTMLTableRowElement>) => {
      if (e.key === "Enter" && !e.shiftKey) {
        e.preventDefault();
        void submit();
      }
    },
    [submit],
  );

  const setDate = useCallback((v: string) => setField("date", v), [setField]);
  const setDescription = useCallback(
    (v: string) => setField("description", v),
    [setField],
  );
  const setCategory = useCallback(
    (v: string | null) => setField("category_id", v),
    [setField],
  );
  const setNotes = useCallback((v: string) => setField("notes", v), [setField]);
  const setOwner = useCallback(
    (v: string | null) => setField("owner_id", v),
    [setField],
  );
  const setAmount = useCallback(
    (field: "outflow" | "inflow", v: string) => setField(field, v),
    [setField],
  );

  return (
    <Table.Tr
      bg={hasError ? "var(--mantine-color-red-light)" : undefined}
      style={
        hasError ? undefined : { background: "var(--mantine-color-gray-light)" }
      }
      onKeyDown={handleKeyDown}
    >
      {/* Spacer under the selection checkbox column. */}
      <Table.Td />
      <DateCell
        name="date"
        value={values.date}
        error={errors.date}
        onChange={setDate}
        inputRef={dateInputRef}
      />
      <TextCell
        name="description"
        value={values.description}
        onChange={setDescription}
        placeholder="Description"
      />
      <CategoryCell
        name="category_id"
        value={values.category_id}
        placeholder="Uncategorized"
        onChange={setCategory}
        categories={categories}
        groups={groups}
        onCreateCategory={onCreateCategory}
      />
      <AmountCells
        outflow={values.outflow}
        inflow={values.inflow}
        outflowError={errors.outflow}
        inflowError={errors.inflow}
        decimals={decimalsFor(currency)}
        onChange={setAmount}
      />
      {/* Empty cell under the Balance column, only when that column is shown
          (single account, unfiltered) — otherwise the notes cell would land a
          column too far right. The uncommitted row has no balance yet. */}
      {showBalance && <Table.Td />}
      <TextCell
        name="notes"
        value={values.notes}
        onChange={setNotes}
        placeholder="Notes"
      />
      <OwnerCell
        name="owner_id"
        value={values.owner_id}
        onChange={setOwner}
        users={users}
        placeholder="Owner"
      />
      <Table.Td>
        <IconButton
          size="sm"
          variant="filled"
          label="Add transaction"
          aria-label="Save new transaction"
          onClick={() => void submit()}
          loading={submitting}
        >
          <PlusIcon style={{ width: 16, height: 16 }} />
        </IconButton>
      </Table.Td>
    </Table.Tr>
  );
};
