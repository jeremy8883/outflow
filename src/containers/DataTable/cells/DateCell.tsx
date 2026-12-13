import { useRef, useState } from "react";
import type { FocusEventHandler, Ref } from "react";

import { Table } from "@mantine/core";
import mergeRefs from "merge-refs";

import { DateInput } from "../../../components/DateInput";
import { useFormatDate } from "../../../contexts/SettingsProvider";
import { CellError } from "../CellError";
import styles from "../DataTable.module.css";

type Props = {
  name?: string;
  /** ISO YYYY-MM-DD, or "" when empty. */
  value: string;
  onChange: (value: string) => void;
  /** Validation message, shown as a red outline + hover icon (not inline). */
  error?: string;
  inputRef?: Ref<HTMLInputElement>;
  onBlur?: FocusEventHandler<HTMLInputElement>;
};

// At rest the cell is a plain native input showing the formatted date — no
// Mantine DateInput, parser hook, or popover. The heavy editor only mounts once
// the cell is focused, keeping virtualized rows cheap to render.
const RestingDateCell = ({
  name,
  value,
  error,
  inputRef,
  onActivate,
}: {
  name?: string;
  value: string;
  error?: string;
  inputRef?: Ref<HTMLInputElement>;
  onActivate: () => void;
}) => {
  const formatDate = useFormatDate();
  return (
    <Table.Td className={error ? styles.cellTdInvalid : undefined}>
      <input
        ref={inputRef}
        name={name}
        className={styles.cellInputNative}
        value={value ? formatDate(value) : ""}
        readOnly
        onFocus={onActivate}
      />
      {error && (
        <span className={styles.cellErrorFloat}>
          <CellError message={error} />
        </span>
      )}
    </Table.Td>
  );
};

// The full DateInput editor (tolerant parsing + the user's display format),
// mounted only while the cell is focused.
const DateEditor = ({
  name,
  value,
  onChange,
  error,
  inputRef,
  onBlur,
  onDone,
}: Props & { onDone: () => void }) => {
  const internalRef = useRef<HTMLInputElement>(null);
  return (
    <Table.Td className={error ? styles.cellTdInvalid : undefined}>
      <DateInput
        ref={mergeRefs(inputRef, internalRef)}
        name={name}
        value={value}
        autoFocus
        onChange={(next) => {
          onChange(next ?? "");
          // Clearing via the cross: re-focus so the picker reopens for
          // immediate re-entry (focus opens the calendar).
          if (next == null) {
            requestAnimationFrame(() => internalRef.current?.focus());
          }
        }}
        onBlur={(e) => {
          onBlur?.(e);
          // Drop back to the cheap resting cell once focus leaves.
          onDone();
        }}
        variant="unstyled"
        classNames={{ input: styles.cellInput }}
        popoverProps={{ withinPortal: true }}
        rightSection={error ? <CellError message={error} /> : undefined}
        rightSectionPointerEvents="auto"
      />
    </Table.Td>
  );
};

/** Controlled date cell that renders a cheap display at rest and upgrades to the
 *  full DateInput on focus. Mantine emits "" / null; we keep the value a string
 *  so it stays in sync with the schema. */
export const DateCell = (props: Props) => {
  const [editing, setEditing] = useState(false);

  if (!editing) {
    return (
      <RestingDateCell
        name={props.name}
        value={props.value}
        error={props.error}
        inputRef={props.inputRef}
        onActivate={() => setEditing(true)}
      />
    );
  }
  return <DateEditor {...props} onDone={() => setEditing(false)} />;
};
